//! The router owns every outstanding start and stop, including after
//! cancellation. Blocking signature and process work stays off its reactor.
use super::relay::Channel;
use crate::gateway::{
    Denied, Dispatch, TextClient,
    http::{
        Reply,
        scheduled::{Lease, Router, Supervisor, Target},
    },
};
use futures_util::{StreamExt, stream};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    io,
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use tokio::{sync::oneshot, time::sleep};

/// One independently reviewed launch. The owner keeps the worker's pipe
/// until cancellation and returns success only after confirmed cleanup.
pub trait Source: Send + Sync + 'static {
    fn target(&self) -> Target;
    fn binding(&self) -> &str;
    fn run(
        &self,
        live: &dyn Fn() -> bool,
        ready: impl FnOnce(UnixStream) -> io::Result<()>,
    ) -> io::Result<()>;
}

struct Process {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<io::Result<()>>>,
    channel: Option<Arc<Channel>>,
    fingerprint: [u8; 32],
}
impl Drop for Process {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}

pub struct Coordinator<S> {
    client: TextClient,
    sources: BTreeMap<String, Arc<S>>,
    running: RefCell<BTreeMap<String, Process>>,
}

impl<S: Source> Coordinator<S> {
    pub async fn bind(
        port: u16,
        client: TextClient,
        sources: Vec<Arc<S>>,
        capacity: u64,
        queue: usize,
        idle: Option<Duration>,
    ) -> io::Result<Router<Self>> {
        let mut approved = BTreeMap::new();
        let mut targets = Vec::new();
        for source in sources {
            let target = source.target();
            if target.routes.as_slice() != [client.route()]
                || target.parallelism != 1
                || target.bytes > capacity
                || !super::valid_key(source.binding().as_bytes())
                || approved.insert(target.content.clone(), source).is_some()
            {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            targets.push(target);
        }
        Router::bind(
            port,
            targets,
            capacity,
            queue,
            idle,
            Self {
                client,
                sources: approved,
                running: RefCell::default(),
            },
        )
        .await?
        .for_client(client)
    }
}

struct InFlight(Option<Lease>);
impl Drop for InFlight {
    fn drop(&mut self) {
        if let Some(lease) = &self.0 {
            lease.retire();
        }
    }
}

impl<S: Source> Supervisor for Coordinator<S> {
    async fn start(&self, target: &Target, key: &str) -> Result<(), Denied> {
        use Denied::Unavailable;
        let name = &target.content;
        let source = self.sources.get(name).ok_or(Unavailable)?.clone();
        if self.running.borrow().contains_key(name) {
            return Err(Unavailable);
        }
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let (tx, rx) = oneshot::channel();
        let binding = source.binding().to_owned();
        let worker = thread::Builder::new()
            .spawn(move || {
                // Keep the peer open until the watcher observes cancellation
                // on its owner pipe. A dropped response must not race that
                // notification with a protocol failure on the relay.
                let mut peer = None;
                source.run(&|| !cancelled.load(Ordering::Acquire), |socket| {
                    peer = Some(socket.try_clone()?);
                    tx.send(socket)
                        .map_err(|_| io::ErrorKind::BrokenPipe.into())
                })
            })
            .map_err(|_| Unavailable)?;
        self.running.borrow_mut().insert(
            name.clone(),
            Process {
                stop,
                thread: Some(worker),
                channel: None,
                fingerprint: rlq_vault::records::digest_bytes(key.as_bytes()),
            },
        );
        let socket = rx.await.map_err(|_| Unavailable)?;
        let channel = Channel::connect(socket, &binding)
            .await
            .map_err(|_| Unavailable)?;
        let mut running = self.running.borrow_mut();
        let p = running.get_mut(name).ok_or(Unavailable)?;
        if channel.client() != self.client
            || p.stop.load(Ordering::Acquire)
            || p.thread.as_ref().is_none_or(|t| t.is_finished())
        {
            return Err(Unavailable);
        }
        p.channel = Some(Arc::new(channel));
        Ok(())
    }

    async fn stop(&self, name: &str) -> Result<(), Denied> {
        loop {
            {
                let mut running = self.running.borrow_mut();
                let Some(p) = running.get_mut(name) else {
                    return Ok(());
                };
                p.stop.store(true, Ordering::Release);
                let worker = p.thread.as_ref().ok_or(Denied::Unavailable)?;
                if worker.is_finished() {
                    // A panic or failed exit is sticky. A repeated stop must
                    // never release a slot on the strength of a missing handle.
                    let worker = p.thread.take().ok_or(Denied::Unavailable)?;
                    worker
                        .join()
                        .map_err(|_| Denied::Unavailable)?
                        .map_err(|_| Denied::Unavailable)?;
                    running.remove(name);
                    return Ok(());
                }
            }
            sleep(Duration::from_millis(10)).await;
        }
    }

    async fn dispatch(
        &self,
        target: &Target,
        call: Dispatch<'_>,
        lease: Lease,
    ) -> Result<Reply, Denied> {
        let channel = {
            let running = self.running.borrow();
            let p = running.get(&target.content).ok_or(Denied::Unavailable)?;
            if p.stop.load(Ordering::Acquire)
                || p.thread.as_ref().is_none_or(|t| t.is_finished())
                || p.fingerprint != rlq_vault::records::digest_bytes(call.upstream_key.as_bytes())
            {
                return Err(Denied::Unavailable);
            }
            p.channel.clone().ok_or(Denied::Unavailable)?
        };
        let mut guard = InFlight(Some(lease));
        match channel.dispatch(call).await {
            Ok(Reply::Events(body)) => {
                let events = stream::try_unfold(
                    (body.into_data_stream(), guard),
                    |(mut frames, mut guard)| async move {
                        match frames.next().await {
                            None => {
                                guard.0.take();
                                Ok::<_, axum::Error>(None)
                            }
                            Some(frame) => Ok(Some((frame?, (frames, guard)))),
                        }
                    },
                );
                Ok(Reply::Events(axum::body::Body::from_stream(events)))
            }
            Err(Denied::Unavailable) => Err(Denied::Unavailable),
            result => {
                guard.0.take();
                result
            }
        }
    }
}
#[cfg(test)]
mod tests;
