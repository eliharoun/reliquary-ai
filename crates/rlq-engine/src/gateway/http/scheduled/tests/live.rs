//! The opt-in provider harness owns the isolated service, verifies the loaded
//! tag, and acknowledges STOP only after confirming the runner has exited.
//! The inherited socket carries neither HTTP credentials nor user text.
use super::*;
use std::{os::fd::AsFd, rc::Rc};
use tokio::{
    io::BufReader,
    net::{TcpStream, UnixStream},
    sync::{Mutex as AsyncMutex, oneshot},
};

const STEPS: [(&str, &str); 7] = [
    ("START 0", "OK"),
    ("TURN 0", "A"),
    ("QUEUED 1", "OK"),
    ("STOP 0", "OK"),
    ("START 1", "OK"),
    ("TURN 1", "B"),
    ("STOP 1", "OK"),
];

struct Bridge {
    socket: AsyncMutex<BufReader<UnixStream>>,
    next: Cell<usize>,
}

impl Bridge {
    fn inherited() -> io::Result<Self> {
        let fd = io::stdin().as_fd().try_clone_to_owned()?;
        let socket = std::os::unix::net::UnixStream::from(fd);
        if !socket.local_addr()?.is_unnamed() || !socket.peer_addr()?.is_unnamed() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket: AsyncMutex::new(BufReader::new(UnixStream::from_std(socket)?)),
            next: Cell::new(0),
        })
    }

    async fn step(&self, action: &str, index: usize) -> io::Result<String> {
        let mut socket = self
            .socket
            .try_lock()
            .map_err(|_| io::ErrorKind::InvalidData)?;
        let next = self.next.get();
        let &(command, expected) = STEPS.get(next).ok_or(io::ErrorKind::InvalidData)?;
        assert_eq!(format!("{action} {index}"), command);
        // No retries, even if the future is dropped during an exchange.
        self.next.set(usize::MAX);
        socket
            .get_mut()
            .write_all(format!("{command}\n").as_bytes())
            .await?;
        let mut bytes = vec![0; expected.len() + 1];
        socket.read_exact(&mut bytes).await?;
        if bytes != format!("{expected}\n").as_bytes() || !socket.buffer().is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        bytes.pop();
        self.next.set(next + 1);
        String::from_utf8(bytes).map_err(io::Error::other)
    }
}

struct Service {
    models: [String; 2],
    bridge: Rc<Bridge>,
    release: RefCell<Option<oneshot::Receiver<()>>>,
}

impl Service {
    fn index(&self, name: &str) -> Result<usize, Denied> {
        self.models
            .iter()
            .position(|model| model == name)
            .ok_or(Denied::Forbidden)
    }
}

fn choice(model: &str, text: &str, stream: bool) -> String {
    let finish = if stream { None } else { Some("stop") };
    serde_json::json!({"model":model,"object":"text_completion",
        "choices":[{"index":0,"text":text,"finish_reason":finish}]})
    .to_string()
}

impl Supervisor for Service {
    async fn start(&self, target: &Target, _: &str) -> Result<(), Denied> {
        self.bridge
            .step("START", self.index(&target.content)?)
            .await
            .map_err(|_| Denied::Unavailable)?;
        Ok(())
    }

    async fn stop(&self, content: &str) -> Result<(), Denied> {
        self.bridge
            .step("STOP", self.index(content)?)
            .await
            .map_err(|_| Denied::Unavailable)?;
        Ok(())
    }

    async fn dispatch(
        &self,
        target: &Target,
        call: Dispatch<'_>,
        _: Lease,
    ) -> Result<Reply, Denied> {
        let index = self.index(&target.content)?;
        let approved = if index == 0 {
            serde_json::json!({"model":target.content,"prompt":"hello","stream":true})
        } else {
            serde_json::json!({"model":target.content,"prompt":"hello"})
        };
        if call.route != PATH || call.body.as_ref() != Some(&approved) {
            return Err(Denied::Forbidden);
        }
        let text = self
            .bridge
            .step("TURN", index)
            .await
            .map_err(|_| Denied::Unavailable)?;
        let answer = choice(&target.content, &text, index == 0);
        if index != 0 {
            return Ok(Reply::Json(Body::from(answer)));
        }
        let release = self.release.take().ok_or(Denied::Unavailable)?;
        let stop = choice(&target.content, "", false);
        let events = stream::once(async move { Ok::<_, io::Error>(format!("data: {answer}\n\n")) })
            .chain(stream::once(async move {
                release.await.map_err(|_| io::ErrorKind::BrokenPipe)?;
                Ok(format!("data: {stop}\n\ndata: [DONE]\n\n"))
            }));
        Ok(Reply::Events(Body::from_stream(events)))
    }
}

async fn clients(
    address: SocketAddrV4,
    key: String,
    [first, second]: [String; 2],
    state: Shared,
    bridge: Rc<Bridge>,
    release: oneshot::Sender<()>,
) -> io::Result<()> {
    let mut a = TcpStream::connect(address).await?;
    let body = serde_json::json!({"model":first,"prompt":"hello","stream":true}).to_string();
    let request = format!(
        "POST {PATH} HTTP/1.1\r\nHost: {address}\r\nX-Api-Key: {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    a.write_all(request.as_bytes()).await?;
    let mut prefix = vec![];
    while !prefix.ends_with(b"\n\n") {
        assert!(prefix.len() < 4096);
        prefix.push(a.read_u8().await?);
    }
    let prefix = String::from_utf8(prefix).map_err(io::Error::other)?;
    assert!(prefix.starts_with("HTTP/1.1 200 ") && prefix.contains("text/event-stream"));
    assert!(prefix.ends_with(&format!("data: {}\n\n", choice(&first, "A", true))));
    assert!(!prefix.contains(&key));
    let name = second.clone();
    let secret = key.clone();
    let b = tokio::spawn(async move { client(address, secret, &name, "hello").await });
    let queued = || lock(&state).is_ok_and(|s| s.pool.front().is_some_and(|q| q.content == second));
    while !queued() {
        assert!(!b.is_finished());
        sleep(Duration::from_millis(10)).await;
    }
    bridge.step("QUEUED", 1).await?;
    assert!(queued() && !b.is_finished());
    release.send(()).map_err(|_| io::ErrorKind::BrokenPipe)?;
    let mut rest = String::new();
    a.take(4096).read_to_string(&mut rest).await?;
    assert!(rest.contains(&format!(
        "data: {}\n\ndata: [DONE]\n\n",
        choice(&first, "", false)
    )));
    assert!(!rest.contains(&key));
    let answer = b.await??;
    assert!(answer.starts_with("HTTP/1.1 200 ") && answer.contains("application/json"));
    assert!(answer.contains(&choice(&second, "B", false)));
    assert!(!answer.contains(&key));
    assert_eq!(bridge.next.get(), STEPS.len() - 1);
    Ok(())
}

async fn trial() -> io::Result<()> {
    let model = |key| {
        std::env::var(key)
            .ok()
            .filter(|s| rlq_vault::records::id(s).is_ok())
            .ok_or(io::ErrorKind::InvalidInput)
    };
    let first = model("RLQ_SWITCH_FIRST")?;
    let second = model("RLQ_SWITCH_SECOND")?;
    assert_ne!(first, second);
    let bridge = Rc::new(Bridge::inherited()?);
    let (release, receiver) = oneshot::channel();
    let supervisor = Service {
        models: [first.clone(), second.clone()],
        bridge: bridge.clone(),
        release: RefCell::new(Some(receiver)),
    };
    // One logical slot. This checks admission ordering, not actual RAM usage.
    let targets = vec![target(&first, 1), target(&second, 1)];
    let mut router = Router::bind(0, targets, 1, 1, None, supervisor).await?;
    let key = router
        .private_key()
        .ok_or(io::ErrorKind::PermissionDenied)?
        .to_owned();
    let work = clients(
        router.address(),
        key,
        [first, second],
        router.state.clone(),
        bridge.clone(),
        release,
    );
    let mut outcome = None;
    router
        .run_until(
            async {
                outcome = Some(work.await);
            },
            Duration::from_secs(30),
        )
        .await?;
    outcome.ok_or(io::ErrorKind::UnexpectedEof)??;
    assert!(router.private_key().is_none());
    assert_eq!(bridge.next.get(), STEPS.len());
    Ok(())
}

#[test]
#[ignore = "requires the isolated live Ollama harness and a private control socket"]
fn two_loaded_models() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            timeout(Duration::from_secs(180), trial())
                .await
                .map_err(|_| io::ErrorKind::TimedOut)?
        })
}
