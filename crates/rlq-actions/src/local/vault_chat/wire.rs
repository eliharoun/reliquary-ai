//! The private socket carries one conversation. Both directions use an
//! eight-byte turn number and a four-byte payload length, big endian. Only
//! the worker can commit a nonempty reply, with a final empty frame.
use super::*;
use rlq_engine::{gateway::Denied, supervision::VaultChat};
use std::{
    cell::Cell,
    io::{ErrorKind, Read, Write},
};

const SESSION: Duration = Duration::from_secs(3600);
const TURN: Duration = Duration::from_secs(330);
const REQUEST: usize = 1 << 20;
// The private engine accepts 64 KiB of visible text before display filtering.
// A control byte can expand to a three-byte Unicode replacement character.
const ANSWER: usize = 3 * 65536;

#[derive(Clone, Copy, Default)]
struct Budget {
    bytes: usize,
    frames: usize,
}
impl Budget {
    fn include(&mut self, text: &str) -> Result<()> {
        if text.is_empty()
            || text.len() > ANSWER - self.bytes
            || self.frames >= 65536
            || text.chars().any(|c| {
                (c.is_control() && c != '\n')
                    || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
        {
            return Err(Fault::Restricted);
        }
        self.bytes += text.len();
        self.frames += 1;
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum State {
    Starting,
    Idle(u64),
    Streaming(u64, Instant, Budget),
    Closed,
}

pub(super) struct Wire {
    socket: UnixStream,
    state: Cell<State>,
}

impl Drop for Wire {
    fn drop(&mut self) {
        // Idle also covers buffered replies the consumer may abandon.
        // The worker stays in Starting and shares its socket with the
        // watcher. A successful close must leave the peer free to verify it.
        if matches!(self.state.get(), State::Idle(_) | State::Streaming(..)) {
            self.abort_owner();
        }
    }
}

fn valid_proof(proof: &str) -> bool {
    proof.len() == 64
        && proof
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn append_frame(data: &mut Vec<u8>, index: u64, bytes: &[u8]) -> Result<()> {
    let len = u32::try_from(bytes.len()).map_err(|_| Fault::Invalid)?;
    data.extend(index.to_be_bytes());
    data.extend(len.to_be_bytes());
    data.extend_from_slice(bytes);
    Ok(())
}

// Try immediate delivery from a synchronous engine callback. Leave unsent
// bytes queued on backpressure. The aggregate budget bounds this entire
// buffer including all headers, even if the owner never reads a single byte.
#[derive(Default)]
struct Reply {
    data: Vec<u8>,
    sent: usize,
    budget: Budget,
}
impl Reply {
    fn emit(&mut self, wire: &Wire, index: u64, text: &str) -> Result<()> {
        self.budget.include(text)?;
        append_frame(&mut self.data, index, text.as_bytes())?;
        match (&wire.socket).write(self.data.get(self.sent..).ok_or(Fault::Restricted)?) {
            Ok(0) => return Err(Fault::Restricted),
            Ok(n) => self.sent += n,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => (),
            Err(_) => return Err(Fault::Restricted),
        }
        Ok(())
    }

    fn finish(mut self, wire: &Wire, index: u64, live: &mut dyn FnMut() -> bool) -> Result<()> {
        if self.budget.bytes == 0 {
            return Err(Fault::Restricted);
        }
        append_frame(&mut self.data, index, &[])?;
        wire.transfer(
            self.data.get_mut(self.sent..).ok_or(Fault::Restricted)?,
            true,
            Instant::now() + Duration::from_secs(10),
            live,
        )
    }
}

impl Wire {
    pub(super) fn new(socket: UnixStream) -> Result<Self> {
        socket
            .set_nonblocking(true)
            .map_err(|_| Fault::Restricted)?;
        Ok(Self {
            socket,
            state: Cell::new(State::Starting),
        })
    }

    fn transfer(
        &self,
        mut data: &mut [u8],
        send: bool,
        deadline: Instant,
        live: &mut dyn FnMut() -> bool,
    ) -> Result<()> {
        let mut socket = &self.socket;
        while !data.is_empty() {
            if !live() {
                return Err(Fault::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(Fault::Restricted);
            }
            match if send {
                socket.write(data)
            } else {
                socket.read(data)
            } {
                Ok(0) => return Err(Fault::Restricted),
                Ok(n) => data = data.get_mut(n..).ok_or(Fault::Restricted)?,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(_) => return Err(Fault::Restricted),
            }
        }
        Ok(())
    }

    pub(super) fn ready(&self, proof: &str, live: &mut dyn FnMut() -> bool) -> Result<()> {
        self.receive_proof(proof, live)
            .inspect_err(|_| self.abort_owner())
    }

    fn receive_proof(&self, proof: &str, live: &mut dyn FnMut() -> bool) -> Result<()> {
        if !matches!(self.state.replace(State::Closed), State::Starting) || !valid_proof(proof) {
            return Err(Fault::Restricted);
        }
        let mut raw = [0; 64];
        self.transfer(
            &mut raw,
            false,
            Instant::now() + Duration::from_secs(1800),
            live,
        )?;
        if raw != proof.as_bytes() || !self.quiet() {
            return Err(Fault::Restricted);
        }
        self.state.set(State::Idle(0));
        Ok(())
    }

    // No pipelining or half-open transport during a turn. Unexpected input
    // poisons the exchange, so consuming a single byte here is intentional.
    fn quiet(&self) -> bool {
        matches!((&self.socket).read(&mut [0]), Err(e) if e.kind() == ErrorKind::WouldBlock)
    }

    pub(super) fn begin(
        &self,
        index: u64,
        body: &Value,
        live: &mut dyn FnMut() -> bool,
    ) -> Result<()> {
        self.send_prompt(index, body, live)
            .inspect_err(|_| self.abort_owner())
    }

    fn send_prompt(&self, index: u64, body: &Value, live: &mut dyn FnMut() -> bool) -> Result<()> {
        if !matches!(self.state.replace(State::Closed), State::Idle(i) if i == index)
            || !self.quiet()
        {
            return Err(Fault::Restricted);
        }
        let raw = serde_json::to_vec(body).map_err(|_| Fault::Invalid)?;
        if !body.is_object() || raw.len() > REQUEST {
            return Err(Fault::Invalid);
        }
        let deadline = Instant::now() + TURN;
        let mut frame = Vec::new();
        append_frame(&mut frame, index, &raw)?;
        self.transfer(&mut frame, true, deadline, live)?;
        self.state
            .set(State::Streaming(index, deadline, Budget::default()));
        Ok(())
    }

    fn frame(
        &self,
        index: u64,
        limit: usize,
        deadline: Instant,
        live: &mut dyn FnMut() -> bool,
    ) -> Result<Vec<u8>> {
        let mut head = [0; 12];
        self.transfer(&mut head, false, deadline, live)?;
        let (number, length) = head.split_at(8);
        let size = u32::from_be_bytes(length.try_into().map_err(|_| Fault::Invalid)?) as usize;
        if number != index.to_be_bytes() || size > limit {
            return Err(Fault::Restricted);
        }
        let mut bytes = vec![0; size];
        self.transfer(&mut bytes, false, deadline, live)?;
        Ok(bytes)
    }

    fn abort_owner(&self) {
        // Closing a descriptor alone may leave a duplicate alive. Shut down
        // the connection itself so the worker observes the abandoned turn.
        self.state.set(State::Closed);
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
    }

    pub(super) fn next(
        &self,
        index: u64,
        live: &mut dyn FnMut() -> bool,
    ) -> Result<Option<String>> {
        self.read_delta(index, live)
            .inspect_err(|_| self.abort_owner())
    }

    fn read_delta(&self, index: u64, live: &mut dyn FnMut() -> bool) -> Result<Option<String>> {
        let State::Streaming(expected, deadline, mut budget) = self.state.replace(State::Closed)
        else {
            return Err(Fault::Restricted);
        };
        if expected != index {
            return Err(Fault::Restricted);
        }
        let bytes = self.frame(index, ANSWER - budget.bytes, deadline, live)?;
        if !live() {
            return Err(Fault::Cancelled);
        }
        if bytes.is_empty() {
            if budget.bytes == 0 || !self.quiet() {
                return Err(Fault::Restricted);
            }
            self.state
                .set(State::Idle(index.checked_add(1).ok_or(Fault::Restricted)?));
            return Ok(None);
        }
        let text = String::from_utf8(bytes).map_err(|_| Fault::Restricted)?;
        budget.include(&text)?;
        self.state.set(State::Streaming(index, deadline, budget));
        Ok(Some(text))
    }

    pub(super) fn close(&self, index: u64) -> Result<()> {
        self.send_close(index).inspect_err(|_| self.abort_owner())
    }

    fn send_close(&self, index: u64) -> Result<()> {
        if !matches!(self.state.replace(State::Closed), State::Idle(i) if i == index)
            || !self.quiet()
        {
            return Err(Fault::Restricted);
        }
        let mut frame = Vec::new();
        append_frame(&mut frame, index, &[])?;
        self.transfer(
            &mut frame,
            true,
            Instant::now() + Duration::from_secs(1),
            &mut || true,
        )
    }
}

fn retarget(bytes: &[u8], model_id: &str, alias: &str) -> Result<Value> {
    let mut body = rlq_vault::records::parse(bytes).map_err(|_| Fault::Invalid)?;
    let model = body.get_mut("model").ok_or(Fault::Invalid)?;
    if model.as_str() != Some(model_id) {
        return Err(Fault::Changed);
    }
    *model = Value::String(alias.to_owned());
    Ok(body)
}

pub(super) fn serve(
    wire: Wire,
    proof: &str,
    job: &mut VaultChat,
    live: &dyn Fn() -> bool,
    model_id: &str,
) -> Result<()> {
    if !valid_proof(proof) || tokio::runtime::Handle::try_current().is_ok() {
        return Err(Fault::Restricted);
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Fault::Storage)?;
    let end = Instant::now() + SESSION;
    // Reopening the profile and vault for every poll or fragment would
    // repeatedly scan the drive even while idle. Always revalidate at the
    // proof, prompt and commit boundaries. The engine independently watches
    // its owner pipe and assets, including on each emitted delta.
    let checked = Cell::new(None::<Instant>);
    let active = |force: bool| {
        if Instant::now() >= end {
            return false;
        }
        if force
            || checked
                .get()
                .is_none_or(|at| at.elapsed() >= Duration::from_millis(250))
        {
            if !live() {
                return false;
            }
            checked.set(Some(Instant::now()));
        }
        Instant::now() < end
    };
    let mut proof = proof.as_bytes().to_vec();
    wire.transfer(&mut proof, true, end, &mut || {
        job.tick().is_ok() && active(true)
    })?;
    let mut index = 0u64;
    loop {
        let raw = wire.frame(index, REQUEST, end, &mut || {
            job.tick().is_ok() && active(false)
        })?;
        if !active(true) || !wire.quiet() {
            return Err(Fault::Restricted);
        }
        if raw.is_empty() {
            return Ok(());
        }
        let body = retarget(&raw, model_id, job.model().ok_or(Fault::Restricted)?)?;
        let mut reply = Reply::default();
        let cancelled = || !wire.quiet() || !active(false);
        runtime
            .block_on(job.turn(body, &cancelled, &mut |text| {
                reply
                    .emit(&wire, index, text)
                    .map_err(|_| Denied::Unavailable)
            }))
            .map_err(|_| Fault::Restricted)?;
        reply.finish(&wire, index, &mut || {
            job.tick().is_ok() && active(true) && wire.quiet()
        })?;
        index = index.checked_add(1).ok_or(Fault::Restricted)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pair() -> Result<(Wire, Wire)> {
        let (a, b) = UnixStream::pair().map_err(|_| Fault::Storage)?;
        Ok((Wire::new(a)?, Wire::new(b)?))
    }

    fn connected() -> Result<(Wire, Wire)> {
        let (owner, worker) = pair()?;
        (&worker.socket)
            .write_all(&[b'a'; 64])
            .map_err(|_| Fault::Storage)?;
        owner.ready(&"a".repeat(64), &mut || true)?;
        Ok((owner, worker))
    }

    fn start(owner: &Wire, worker: &Wire, index: u64) -> Result<()> {
        let body =
            json!({"model":"id","messages":[{"role":"user","content":"hello"}],"stream":true});
        owner.begin(index, &body, &mut || true)?;
        let bytes = worker.frame(
            index,
            REQUEST,
            Instant::now() + Duration::from_secs(1),
            &mut || true,
        )?;
        let received = retarget(&bytes, "id", "alias")?;
        assert_eq!(received.get("model"), Some(&json!("alias")));
        assert_eq!(received.get("messages"), body.get("messages"));
        assert_eq!(retarget(&bytes, "other", "alias"), Err(Fault::Changed));
        Ok(())
    }

    #[test]
    fn ordered_live_deltas_and_explicit_close() -> Result<()> {
        let (owner, worker) = connected()?;
        for index in 0..2 {
            start(&owner, &worker, index)?;
            let mut reply = Reply::default();
            for text in ["one", "二\n"] {
                reply.emit(&worker, index, text)?;
                assert_eq!(owner.next(index, &mut || true)?.as_deref(), Some(text));
            }
            reply.finish(&worker, index, &mut || true)?;
            assert_eq!(owner.next(index, &mut || true)?, None);
        }
        owner.close(2)?;
        assert!(
            worker
                .frame(
                    2,
                    REQUEST,
                    Instant::now() + Duration::from_secs(1),
                    &mut || true
                )?
                .is_empty()
        );
        assert!(owner.close(2).is_err());
        Ok(())
    }

    #[test]
    fn malformed_truncated_or_replayed_frames_poison_the_session() -> Result<()> {
        let (owner, worker) = pair()?;
        (&worker.socket)
            .write_all(&[b'b'; 64])
            .map_err(|_| Fault::Storage)?;
        assert_eq!(
            owner.ready(&"a".repeat(64), &mut || true),
            Err(Fault::Restricted)
        );
        assert!(owner.begin(0, &json!({}), &mut || true).is_err());
        assert_eq!(
            retarget(br#"{"model":"id","model":"id"}"#, "id", "alias"),
            Err(Fault::Invalid)
        );
        for (number, data) in [(1, &b"x"[..]), (0, b""), (0, b"\xff"), (0, b"\x1b")] {
            let (owner, worker) = connected()?;
            start(&owner, &worker, 0)?;
            let mut invalid = Vec::new();
            append_frame(&mut invalid, number, data)?;
            (&worker.socket)
                .write_all(&invalid)
                .map_err(|_| Fault::Storage)?;
            assert_eq!(owner.next(0, &mut || true), Err(Fault::Restricted));
            assert!(owner.close(0).is_err());
        }
        for len in [1, u32::MAX] {
            let (owner, worker) = connected()?;
            start(&owner, &worker, 0)?;
            let mut frame = 0u64.to_be_bytes().to_vec();
            frame.extend(len.to_be_bytes());
            (&worker.socket)
                .write_all(&frame)
                .map_err(|_| Fault::Storage)?;
            drop(worker);
            assert_eq!(owner.next(0, &mut || true), Err(Fault::Restricted));
        }
        let (owner, worker) = connected()?;
        start(&owner, &worker, 0)?;
        let mut reply = Reply::default();
        reply.emit(&worker, 0, "visible")?;
        reply.finish(&worker, 0, &mut || true)?;
        (&worker.socket)
            .write_all(b"x")
            .map_err(|_| Fault::Storage)?;
        assert!(owner.next(0, &mut || true)?.is_some());
        assert_eq!(owner.next(0, &mut || true), Err(Fault::Restricted));
        Ok(())
    }

    #[test]
    fn cancelled_owner_handshake_or_begin_shuts_down_transport() -> Result<()> {
        for ready in [false, true] {
            let (owner, worker) = if ready { connected()? } else { pair()? };
            let retained = owner.socket.try_clone().map_err(|_| Fault::Storage)?;
            let result = if ready {
                owner.begin(0, &json!({}), &mut || false)
            } else {
                owner.ready(&"a".repeat(64), &mut || false)
            };
            assert_eq!(result, Err(Fault::Cancelled));
            assert!(matches!((&worker.socket).read(&mut [0]), Ok(0)));
            assert!(owner.begin(0, &json!({}), &mut || true).is_err());
            drop(retained);
        }
        Ok(())
    }

    #[test]
    fn abandoning_a_buffered_turn_signals_eof_but_graceful_close_stays_quiet() -> Result<()> {
        for graceful in [false, true] {
            let (owner, worker) = connected()?;
            start(&owner, &worker, 0)?;
            let retained = owner.socket.try_clone().map_err(|_| Fault::Storage)?;
            let mut reply = Reply::default();
            reply.emit(&worker, 0, "ok")?;
            reply.finish(&worker, 0, &mut || true)?;
            assert_eq!(owner.next(0, &mut || true)?.as_deref(), Some("ok"));
            assert_eq!(owner.next(0, &mut || true)?, None);
            if graceful {
                owner.close(1)?;
                assert!(
                    worker
                        .frame(
                            1,
                            REQUEST,
                            Instant::now() + Duration::from_secs(1),
                            &mut || true
                        )?
                        .is_empty()
                );
            }
            drop(owner);
            if graceful {
                assert!(worker.quiet());
            } else {
                assert!(matches!((&worker.socket).read(&mut [0]), Ok(0)));
            }
            drop(retained);
        }
        Ok(())
    }

    #[test]
    fn dropped_stream_notifies_worker_even_with_a_retained_descriptor() -> Result<()> {
        let (owner, worker) = connected()?;
        start(&owner, &worker, 0)?;
        let retained = owner.socket.try_clone().map_err(|_| Fault::Storage)?;
        assert!(worker.quiet());
        drop(owner);
        assert!(!worker.quiet());
        drop(retained);
        Ok(())
    }

    #[test]
    fn cancellation_interrupts_partial_delivery_and_output_is_bounded() -> Result<()> {
        let (owner, worker) = connected()?;
        start(&owner, &worker, 0)?;
        (&worker.socket)
            .write_all(&[0; 3])
            .map_err(|_| Fault::Storage)?;
        // A concurrent process launch can temporarily hold another reference
        // to this descriptor. Cancellation must be observable even then.
        let retained = owner.socket.try_clone().map_err(|_| Fault::Storage)?;
        assert!(worker.quiet());
        let mut live = true;
        assert_eq!(
            owner.next(0, &mut || std::mem::take(&mut live)),
            Err(Fault::Cancelled)
        );
        assert!(!worker.quiet());
        assert!(owner.next(0, &mut || true).is_err());
        drop(owner);
        assert!(!worker.quiet());
        drop(retained);

        let (_owner, worker) = connected()?;
        // Do not read from the other end. Even when backpressured, the
        // synchronous sink must return without an unbounded queue or sleeps.
        let mut reply = Reply::default();
        for _ in 0..3 {
            reply.emit(&worker, 0, &"x".repeat(65536))?;
        }
        assert_eq!(reply.emit(&worker, 0, "x"), Err(Fault::Restricted));
        assert_eq!(
            reply.finish(&worker, 0, &mut || false),
            Err(Fault::Cancelled)
        );
        Ok(())
    }
}
