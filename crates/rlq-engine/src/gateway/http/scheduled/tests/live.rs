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

const QUESTION: &str = "What is the capital of France? Reply with just the city name.";

const MAX_REPLY: usize = 16384;
const QUEUE_CAPACITY: usize = 1;

fn reservations(first: (&str, &str), second: (&str, &str)) -> io::Result<([Target; 2], u64)> {
    let bytes = |raw: &str| {
        if raw.starts_with('0') || !raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err(io::ErrorKind::InvalidInput);
        }
        raw.parse::<u64>().map_err(|_| io::ErrorKind::InvalidInput)
    };
    let a = bytes(first.1)?;
    let b = bytes(second.1)?;
    let budget = a.max(b);
    let combined = a.checked_add(b).ok_or(io::ErrorKind::InvalidInput)?;
    if first.0 == second.0 || combined <= budget {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(([target(first.0, a), target(second.0, b)], budget))
}

#[test]
fn live_reservations_require_positive_canonical_decimal_bytes() {
    for bad in [
        "",
        "0",
        "01",
        "+1",
        "-1",
        " 1",
        "1\n",
        "1.0",
        "1e3",
        "1_000",
        "18446744073709551616",
    ] {
        assert!(reservations(("a", bad), ("b", "1")).is_err());
        assert!(reservations(("a", "1"), ("b", bad)).is_err());
    }
    assert!(reservations(("a", "18446744073709551615"), ("b", "1")).is_err());
    assert!(reservations(("a", "1"), ("a", "2")).is_err());
}

#[test]
fn live_reservations_contend_until_confirmed_stop() -> io::Result<()> {
    for (a, b) in [(4096, 8192), (8192, 4096), (4096, 4096), (u64::MAX - 1, 1)] {
        let ([first, second], budget) = reservations(("a", &a.to_string()), ("b", &b.to_string()))?;
        assert_eq!((first.bytes, second.bytes, budget), (a, b, a.max(b)));
        let request = |id, t: &Target| Request {
            id,
            content: t.content.clone(),
            runtime: t.runtime.clone(),
            context: t.context,
            bytes: t.bytes,
            parallelism: t.parallelism,
        };
        let now = Instant::now();
        let mut pool = Pool::new(budget, QUEUE_CAPACITY);
        assert_eq!(pool.submit(request(1, &first), now), Decision::Start);
        assert!(pool.ready("a", 1));
        assert_eq!(pool.submit(request(2, &second), now), Decision::Queued);
        assert_eq!(pool.front(), Some(&request(2, &second)));
        assert_eq!(pool.submit(request(3, &first), now), Decision::Unavailable);
        pool.finish(1, now);
        assert_eq!(pool.advance(now), Decision::Stop("a".into()));
        assert_eq!(pool.advance(now), Decision::Queued);
        assert!(pool.stopped("a"));
        assert_eq!(pool.advance(now), Decision::Start);
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Trial {
    Generated,
    Public,
}

impl Trial {
    fn prompt(self) -> &'static str {
        match self {
            Self::Generated => "hello",
            Self::Public => QUESTION,
        }
    }

    fn decode(self, expected: &str, line: &str) -> io::Result<String> {
        if matches!(self, Self::Public) && matches!(expected, "A" | "B") {
            // Bind each variable-length answer to the exact requested slot.
            // Only JSON strings can cross the adapter, never control commands.
            let (slot, text): (u8, String) =
                serde_json::from_str(line).map_err(|_| io::ErrorKind::InvalidData)?;
            if slot == u8::from(expected == "B")
                && !text.trim().is_empty()
                && text.len() <= MAX_REPLY
            {
                return Ok(text);
            }
        } else if line == expected {
            return Ok(line.to_owned());
        }
        Err(io::ErrorKind::InvalidData.into())
    }
}

#[test]
fn bridge_replies_are_scoped_to_each_trial() -> io::Result<()> {
    let valid = r#"[1,"Paris.\nSecond sentence."]"#;
    assert_eq!(
        Trial::Public.decode("B", valid)?,
        "Paris.\nSecond sentence."
    );
    for bad in [
        r#"[0,"Paris"]"#,
        r#"[1,""]"#,
        r#"[1,"  "]"#,
        r#"[1,"answer","extra"]"#,
        "A",
        "B",
        "OK",
        "Paris",
        "[1,42]",
        "[1,null]",
    ] {
        assert!(Trial::Public.decode("B", bad).is_err());
    }
    let long = serde_json::json!([1, "x".repeat(MAX_REPLY + 1)]).to_string();
    assert!(Trial::Public.decode("B", &long).is_err());
    assert!(Trial::Public.decode("A", valid).is_err());
    assert!(Trial::Public.decode("OK", valid).is_err());
    assert!(Trial::Generated.decode("B", valid).is_err());
    assert!(Trial::Generated.decode("A", "B").is_err());
    assert_eq!(Trial::Generated.decode("A", "A")?, "A");
    Ok(())
}

struct Bridge {
    trial: Trial,
    answers: RefCell<Vec<String>>,
    socket: AsyncMutex<BufReader<UnixStream>>,
    next: Cell<usize>,
}

impl Bridge {
    fn inherited(trial: Trial) -> io::Result<Self> {
        let fd = io::stdin().as_fd().try_clone_to_owned()?;
        let socket = std::os::unix::net::UnixStream::from(fd);
        if !socket.local_addr()?.is_unnamed() || !socket.peer_addr()?.is_unnamed() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        socket.set_nonblocking(true)?;
        Ok(Self {
            trial,
            answers: RefCell::new(Vec::new()),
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
        let limit = if matches!(self.trial, Trial::Public) && action == "TURN" {
            MAX_REPLY
        } else {
            expected.len()
        };
        let mut bytes = Vec::new();
        loop {
            let byte = socket.read_u8().await?;
            if byte == b'\n' {
                break;
            }
            if bytes.len() == limit {
                return Err(io::ErrorKind::InvalidData.into());
            }
            bytes.push(byte);
        }
        let text = String::from_utf8(bytes).map_err(io::Error::other)?;
        let text = self.trial.decode(expected, &text)?;
        if !socket.buffer().is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if action == "TURN" {
            let mut answers = self.answers.borrow_mut();
            assert_eq!(answers.len(), index);
            answers.push(text.clone());
        }
        self.next.set(next + 1);
        Ok(text)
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
        let prompt = self.bridge.trial.prompt();
        let approved = if index == 0 {
            serde_json::json!({"model":target.content,"prompt":prompt,"stream":true})
        } else {
            serde_json::json!({"model":target.content,"prompt":prompt})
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
    let prompt = bridge.trial.prompt();
    let mut a = TcpStream::connect(address).await?;
    let body = serde_json::json!({"model":first,"prompt":prompt,"stream":true}).to_string();
    let request = format!(
        "POST {PATH} HTTP/1.1\r\nHost: {address}\r\nX-Api-Key: {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    a.write_all(request.as_bytes()).await?;
    let mut prefix = vec![];
    while !prefix.ends_with(b"\n\n") {
        assert!(prefix.len() < MAX_REPLY + 4096);
        prefix.push(a.read_u8().await?);
    }
    let prefix = String::from_utf8(prefix).map_err(io::Error::other)?;
    assert!(prefix.starts_with("HTTP/1.1 200 ") && prefix.contains("text/event-stream"));
    assert!(bridge.answers.borrow().first().is_some_and(|text| {
        prefix.ends_with(&format!("data: {}\n\n", choice(&first, text, true)))
    }));
    assert!(!prefix.contains(&key));
    let name = second.clone();
    let secret = key.clone();
    let b = tokio::spawn(async move { client(address, secret, &name, prompt).await });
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
    assert!(
        bridge
            .answers
            .borrow()
            .get(1)
            .is_some_and(|text| answer.contains(&choice(&second, text, false)))
    );
    assert!(!answer.contains(&key));
    assert_eq!(bridge.next.get(), STEPS.len() - 1);
    Ok(())
}

async fn trial(mode: Trial) -> io::Result<()> {
    let model = |key| {
        std::env::var(key)
            .ok()
            .filter(|s| rlq_vault::records::id(s).is_ok())
            .ok_or(io::ErrorKind::InvalidInput)
    };
    let first = model("RLQ_SWITCH_FIRST")?;
    let second = model("RLQ_SWITCH_SECOND")?;
    let size = |key| std::env::var(key).map_err(|_| io::ErrorKind::InvalidInput);
    let (targets, budget) = reservations(
        (&first, &size("RLQ_SWITCH_FIRST_BYTES")?),
        (&second, &size("RLQ_SWITCH_SECOND_BYTES")?),
    )?;
    let bridge = Rc::new(Bridge::inherited(mode)?);
    let (release, receiver) = oneshot::channel();
    let supervisor = Service {
        models: [first.clone(), second.clone()],
        bridge: bridge.clone(),
        release: RefCell::new(Some(receiver)),
    };
    // Router::bind takes capacity in bytes before the queue length in requests.
    // Each reservation fits alone. This tests admission, not actual RAM usage.
    let mut router =
        Router::bind(0, targets.into(), budget, QUEUE_CAPACITY, None, supervisor).await?;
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
    run_trial(Trial::Generated)
}

#[test]
#[ignore = "requires the pinned two-model trial and a private control socket"]
fn two_public_models() -> io::Result<()> {
    run_trial(Trial::Public)
}

fn run_trial(mode: Trial) -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            timeout(Duration::from_secs(180), trial(mode))
                .await
                .map_err(|_| io::ErrorKind::TimedOut)?
        })
}
