//! Bridge a single blocking model worker to the private browser listener.
//! Never send an upstream key over the channel or retain queued prompts.
use super::*;
use std::sync::mpsc::sync_channel;
use tokio::sync::{mpsc, oneshot};

type Event = Result<Value, Denied>;
struct Work {
    body: Value,
    ready: oneshot::Sender<Result<(), Denied>>,
    output: mpsc::Sender<Event>,
}

pub fn run_local<S>(
    model: &str,
    assets: Assets,
    save: Option<Save>,
    display: impl FnOnce(&str) -> io::Result<()> + Send,
    mut generate: impl FnMut(Value, &dyn Fn() -> bool) -> Result<S, Denied>,
) -> io::Result<()>
where
    S: Iterator<Item = Event>,
{
    run_local_owned(model, assets, save, display, |body, closed| {
        generate(body, closed.as_ref())
    })
}

// Retaining the cancellation probe must not keep the HTTP body open.
fn disconnected(output: &mpsc::Sender<Event>) -> Box<dyn Fn() -> bool> {
    let weak = output.downgrade();
    Box::new(move || weak.upgrade().is_none_or(|sender| sender.is_closed()))
}

/// The event iterator can poll the disconnect probe during each bounded
/// transport wait, including the wait for its first visible response.
pub fn run_local_owned<S>(
    model: &str,
    assets: Assets,
    save: Option<Save>,
    display: impl FnOnce(&str) -> io::Result<()> + Send,
    mut generate: impl FnMut(Value, Box<dyn Fn() -> bool>) -> Result<S, Denied>,
) -> io::Result<()>
where
    S: Iterator<Item = Event>,
{
    std::thread::scope(|scope| {
        let (send, recv) = sync_channel::<Work>(1);
        let server = std::thread::Builder::new().spawn_scoped(scope, move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            runtime.block_on(async move {
                let mut listener = Browser::bind_with_history(model, assets, save).await?;
                display(
                    &listener
                        .private_link()
                        .ok_or(io::ErrorKind::PermissionDenied)?,
                )?;
                let started = Instant::now();
                loop {
                    let limit = {
                        let state = listener.session.lock().map_err(|_| io::ErrorKind::Other)?;
                        if state.ticket.is_some() {
                            Duration::from_secs(60)
                        } else if state.cookie.is_some() {
                            Duration::from_secs(3600)
                        } else {
                            break;
                        }
                    };
                    let Some(left) = limit.checked_sub(started.elapsed()) else {
                        return Err(io::ErrorKind::TimedOut.into());
                    };
                    let request = listener.serve_one(async |call| {
                        if call.route != "/v1/chat/completions" {
                            return Err(Denied::Forbidden);
                        }
                        let (output, rx) = mpsc::channel(1);
                        let (ready, accepted) = oneshot::channel();
                        send.try_send(Work {
                            ready,
                            body: call.body.ok_or(Denied::BadRequest)?,
                            output,
                        })
                        .map_err(|_| Denied::Unavailable)?;
                        // Resolve provider preflight before committing HTTP success.
                        accepted.await.map_err(|_| Denied::Unavailable)??;
                        Ok(futures_util::stream::unfold(rx, |mut rx| async move {
                            rx.recv().await.map(|event| (event, rx))
                        }))
                    });
                    match timeout(left, request).await {
                        Ok(Ok(())) => (),
                        Ok(Err(e)) if e.kind() == io::ErrorKind::InvalidData => (),
                        Ok(Err(e)) => return Err(e),
                        Err(_) => return Err(io::ErrorKind::TimedOut.into()),
                    }
                }
                listener.close();
                Ok(())
            })
        })?;
        for Work {
            body,
            ready,
            output,
        } in recv
        {
            if output.is_closed() {
                continue;
            }
            match generate(body, disconnected(&output)) {
                Err(e) => {
                    let _ = ready.send(Err(e));
                }
                Ok(mut events) => {
                    if ready.send(Ok(())).is_err() {
                        continue;
                    }
                    while !output.is_closed() {
                        let Some(event) = events.next() else { break };
                        let failed = event.is_err();
                        if output.blocking_send(event).is_err() || failed {
                            break;
                        }
                    }
                }
            }
        }
        server.join().map_err(|_| io::ErrorKind::Other)?
    })
}

#[test]
fn retained_probe_tracks_both_ends_without_keeping_the_channel_open() {
    let (tx, rx) = mpsc::channel(1);
    let closed = disconnected(&tx);
    assert!(!closed());
    drop(rx);
    assert!(closed());

    let (tx, mut rx) = mpsc::channel(1);
    let closed = disconnected(&tx);
    drop(tx);
    assert!(closed());
    assert_eq!(rx.try_recv(), Err(mpsc::error::TryRecvError::Disconnected));
}
