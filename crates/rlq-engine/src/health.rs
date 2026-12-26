//! Only feed observations from the authenticated private transport.
//! Repeated loading responses are not evidence of progress.
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum State {
    Loading,
    Ready,
    Stop(Reason),
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Reason {
    Cancelled,
    Exited,
    Stalled,
    Protocol,
    Identity,
}
pub struct Monitor<E = std::net::SocketAddrV4> {
    pid: u32,
    endpoint: E,
    last: Instant,
    progress: u64,
    state: State,
}
impl Monitor {
    pub fn new(pid: u32, endpoint: std::net::SocketAddrV4, now: Instant) -> Option<Self> {
        (pid != 0 && *endpoint.ip() == std::net::Ipv4Addr::LOCALHOST && endpoint.port() != 0)
            .then_some(Self {
                pid,
                endpoint,
                last: now,
                progress: 0,
                state: State::Loading,
            })
    }
}
#[cfg(all(
    feature = "gateway-http",
    any(target_os = "macos", target_os = "linux")
))]
impl Monitor<rlq_vault::fsx::Object> {
    pub(crate) fn local(pid: u32, endpoint: rlq_vault::fsx::Object, now: Instant) -> Self {
        Self {
            pid,
            endpoint,
            last: now,
            progress: 0,
            state: State::Loading,
        }
    }
}
impl<E: Copy + Eq> Monitor<E> {
    pub fn stop(&mut self, reason: Reason) -> State {
        if !matches!(self.state, State::Stop(_)) {
            self.state = State::Stop(reason)
        }
        self.state
    }
    pub fn tick(&mut self, now: Instant) -> State {
        if self.state == State::Loading
            && now.saturating_duration_since(self.last) >= Duration::from_secs(600)
        {
            return self.stop(Reason::Stalled);
        }
        self.state
    }
    pub fn observe(
        &mut self,
        pid: u32,
        endpoint: E,
        status: u16,
        loaded: u64,
        now: Instant,
    ) -> State {
        if matches!(self.tick(now), State::Stop(_)) {
            return self.state;
        }
        if (pid, endpoint) != (self.pid, self.endpoint) {
            return self.stop(Reason::Identity);
        }
        match status {
            200 => self.state = State::Ready,
            503 if self.state == State::Loading => {
                if loaded > self.progress {
                    self.progress = loaded;
                    self.last = now;
                }
            }
            _ => return self.stop(Reason::Protocol),
        }
        self.state
    }
}
#[test]
fn f25_loading_timeout_and_terminal_states() {
    use State::*;
    let start = Instant::now();
    let ep = std::net::SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, 9012);
    let Some(mut m) = Monitor::new(11, ep, start) else {
        panic!()
    };
    let at = |s| start + Duration::from_secs(s);
    assert_eq!(m.observe(11, ep, 503, 100, at(500)), Loading);
    assert_eq!(m.observe(11, ep, 503, 100, at(1099)), Loading);
    assert_eq!(m.tick(at(1100)), Stop(Reason::Stalled));
    assert_eq!(m.observe(11, ep, 200, 100, at(1101)), Stop(Reason::Stalled));
    let Some(mut m) = Monitor::new(11, ep, start) else {
        panic!()
    };
    assert_eq!(m.observe(12, ep, 200, 100, start), Stop(Reason::Identity));
    let Some(mut m) = Monitor::new(11, ep, start) else {
        panic!()
    };
    assert_eq!(m.observe(11, ep, 200, 100, start), Ready);
    assert_eq!(m.stop(Reason::Cancelled), Stop(Reason::Cancelled));
    assert_eq!(m.stop(Reason::Exited), Stop(Reason::Cancelled));
}
