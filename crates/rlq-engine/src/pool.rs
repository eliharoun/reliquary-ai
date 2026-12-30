//! Scheduling policy. The supervisor must confirm every stop before a retry
//! can reserve the released memory. Only supply independently authorised IDs.
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    time::{Duration, Instant},
};
pub const MAX_PARALLELISM: usize = 16;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    pub content: String,
    pub runtime: String,
    pub context: u64,
    /// Total reserved memory at the authorised parallelism.
    pub bytes: u64,
    pub parallelism: usize,
}
struct Slot {
    config: Request,
    active: BTreeSet<u64>,
    last: Instant,
    stopping: bool,
    ready: bool,
    retired: bool,
}
impl Slot {
    fn compatible(&self, r: &Request) -> bool {
        self.ready
            && !self.stopping
            && self.config.runtime == r.runtime
            && self.config.context >= r.context
            && self.config.bytes >= r.bytes
            && self.config.parallelism == r.parallelism
    }
    fn idle(&self, now: Instant, age: Duration) -> bool {
        !self.stopping
            && self.active.is_empty()
            && (!self.ready || now.saturating_duration_since(self.last) >= age)
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Start,
    Serve,
    Stop(String),
    Queued,
    Unavailable,
    Invalid,
}
pub struct Pool {
    capacity: u64,
    limit: usize,
    timeout: Duration,
    slots: BTreeMap<String, Slot>,
    pending: VecDeque<Request>,
}
impl Pool {
    pub fn new(capacity: u64, queue_limit: usize) -> Self {
        Self {
            capacity,
            limit: queue_limit.min(256),
            timeout: Duration::from_secs(600),
            slots: BTreeMap::new(),
            pending: VecDeque::new(),
        }
    }
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout
    }
    pub fn submit(&mut self, r: Request, now: Instant) -> Decision {
        if r.content.is_empty()
            || r.runtime.is_empty()
            || r.context == 0
            || !(1..=MAX_PARALLELISM).contains(&r.parallelism)
            || r.bytes == 0
            || self.slots.values().any(|s| s.active.contains(&r.id))
            || self.pending.iter().any(|p| p.id == r.id)
        {
            return Decision::Invalid;
        }
        if r.bytes > self.capacity || self.pending.len() >= self.limit {
            return Decision::Unavailable;
        }
        let id = r.id;
        self.pending.push_back(r);
        self.advance_ticket(id, now)
    }
    pub fn front(&self) -> Option<&Request> {
        self.pending.front()
    }
    /// Only the head can start or evict a runtime. Other tickets can use
    /// already reserved capacity if every earlier ticket is also waiting
    /// for a compatible resident model and none needs this target.
    pub(crate) fn advance_ticket(&mut self, id: u64, now: Instant) -> Decision {
        let Some((index, r)) = self.pending.iter().enumerate().find(|(_, r)| r.id == id) else {
            return Decision::Invalid;
        };
        if index == 0 {
            return self.advance(now);
        }
        if self.pending.iter().take(index).any(|older| {
            older.content == r.content
                || !self
                    .slots
                    .get(&older.content)
                    .is_some_and(|s| s.compatible(older))
        }) {
            return Decision::Queued;
        }
        let Some(slot) = self.slots.get_mut(&r.content) else {
            return Decision::Queued;
        };
        if !slot.compatible(r) || slot.active.len() >= slot.config.parallelism {
            return Decision::Queued;
        }
        slot.active.insert(id);
        self.pending.remove(index);
        Decision::Serve
    }
    pub fn advance(&mut self, now: Instant) -> Decision {
        let Some(r) = self.front().cloned() else {
            return Decision::Invalid;
        };
        if let Some(slot) = self.slots.get_mut(&r.content) {
            if !slot.ready && !slot.stopping && slot.active.is_empty() {
                slot.stopping = true;
                return Decision::Stop(r.content);
            }
            if slot.stopping || !slot.ready {
                return Decision::Queued;
            }
            if slot.compatible(&r) {
                if slot.active.len() >= slot.config.parallelism {
                    return Decision::Queued;
                }
                slot.active.insert(r.id);
                self.pending.pop_front();
                return Decision::Serve;
            }
            if !slot.active.is_empty() {
                return Decision::Queued;
            }
            slot.stopping = true;
            return Decision::Stop(r.content);
        }
        let free = self
            .slots
            .values()
            .fold(self.capacity, |n, s| n.saturating_sub(s.config.bytes));
        if free >= r.bytes {
            self.pending.pop_front();
            self.slots.insert(
                r.content.clone(),
                Slot {
                    active: BTreeSet::from([r.id]),
                    config: r,
                    last: now,
                    stopping: false,
                    ready: false,
                    retired: false,
                },
            );
            return Decision::Start;
        }
        if self.slots.values().any(|s| s.stopping) {
            return Decision::Queued;
        }
        self.evict(now, Duration::ZERO)
    }
    fn evict(&mut self, now: Instant, age: Duration) -> Decision {
        let Some((name, s)) = self
            .slots
            .iter_mut()
            .filter(|(_, s)| s.idle(now, age))
            .min_by_key(|(_, s)| (s.ready, s.last))
        else {
            return Decision::Queued;
        };
        s.stopping = true;
        Decision::Stop(name.clone())
    }
    pub fn expire(&mut self, now: Instant) -> Decision {
        self.evict(now, self.timeout)
    }
    #[cfg(feature = "gateway-http")]
    pub(crate) fn expire_target(&mut self, name: &str, now: Instant) -> bool {
        if let Some(slot) = self.slots.get_mut(name)
            && slot.idle(now, self.timeout)
        {
            slot.stopping = true;
            return true;
        }
        false
    }
    /// An interrupted stop may have partially executed. Until the supervisor
    /// confirms exit this slot consumes memory and cannot service a request.
    #[cfg(feature = "gateway-http")]
    pub(crate) fn uncertain(&mut self, name: &str) {
        if let Some(s) = self.slots.get_mut(name)
            && s.stopping
        {
            s.stopping = false;
            s.ready = false;
        }
    }
    /// During shutdown no further tickets may enter. None means no instance
    /// remains. A retained lease still prevents a shutdown request.
    #[cfg(feature = "gateway-http")]
    pub(crate) fn begin_shutdown(&mut self, name: &str) -> Option<bool> {
        let slot = self.slots.get_mut(name)?;
        if slot.stopping || !slot.active.is_empty() {
            return Some(false);
        }
        slot.stopping = true;
        Some(true)
    }
    #[cfg(feature = "gateway-http")]
    pub(crate) fn drained(&self) -> bool {
        self.slots.is_empty() && self.pending.is_empty()
    }
    pub fn stopped(&mut self, name: &str) -> bool {
        if self
            .slots
            .get(name)
            .is_some_and(|s| s.stopping && s.active.is_empty())
        {
            self.slots.remove(name);
            true
        } else {
            false
        }
    }
    pub fn ready(&mut self, name: &str, id: u64) -> bool {
        if let Some(s) = self.slots.get_mut(name)
            && s.config.id == id
            && s.active.contains(&id)
            && !s.ready
            && !s.retired
            && !s.stopping
        {
            s.ready = true;
            true
        } else {
            false
        }
    }
    /// Prevent new work on the instance holding this lease. Preserve every
    /// active ticket and the full reservation until a confirmed stop. Even a
    /// late readiness signal from the starter must not reopen the instance.
    #[cfg(feature = "gateway-http")]
    pub(crate) fn retire(&mut self, id: u64) -> bool {
        let Some(slot) = self.slots.values_mut().find(|s| s.active.contains(&id)) else {
            return false;
        };
        slot.ready = false;
        slot.retired = true;
        true
    }
    /// Release active leases only after completion or acknowledged cancellation.
    pub fn finish(&mut self, id: u64, now: Instant) {
        self.pending.retain(|r| r.id != id);
        for slot in self.slots.values_mut() {
            if slot.active.remove(&id) {
                slot.last = now
            }
        }
    }
}

#[cfg(feature = "gateway-http")]
#[test]
fn f27_retirement_drains_concurrent_leases_before_replacement() {
    use Decision::*;
    let mut pool = Pool::new(10, 2);
    let now = Instant::now();
    let request = |id| Request {
        id,
        content: "a".into(),
        runtime: "cpu".into(),
        context: 512,
        bytes: 10,
        parallelism: 3,
    };
    assert_eq!(pool.submit(request(1), now), Start);
    assert!(pool.ready("a", 1));
    assert_eq!(pool.submit(request(2), now), Serve);
    assert!(pool.retire(2));
    assert!(!pool.ready("a", 1));
    // A third request would fit if the slot were still reusable.
    assert_eq!(pool.submit(request(3), now), Queued);
    assert!(!pool.retire(3));
    assert_eq!(pool.begin_shutdown("a"), Some(false));
    pool.finish(2, now);
    assert!(!pool.retire(2));
    assert_eq!(pool.advance(now), Queued);
    assert!(!pool.expire_target("a", now));
    assert!(!pool.stopped("a"));
    pool.finish(1, now);
    assert_eq!(pool.advance(now), Stop("a".into()));
    assert_eq!(pool.advance(now), Queued);
    pool.uncertain("a");
    assert_eq!(pool.advance(now), Stop("a".into()));
    assert!(pool.stopped("a"));
    assert_eq!(pool.advance(now), Start);
    assert!(pool.ready("a", 3));
    assert!(!pool.retire(1));
    assert!(!pool.retire(2));
    assert_eq!(pool.submit(request(4), now), Serve);
    assert!(pool.retire(3));
    pool.finish(4, now);
    assert!(!pool.expire_target("a", now));
    pool.finish(3, now);
    assert!(pool.expire_target("a", now));
    assert!(pool.stopped("a"));
    assert!(pool.drained());
}
#[test]
fn f27_busy_model_does_not_block_a_different_warm_model() {
    use Decision::*;
    let mut pool = Pool::new(20, 3);
    let now = Instant::now();
    let r = |id, name: &str| Request {
        id,
        content: name.into(),
        runtime: "cpu".into(),
        context: 512,
        bytes: 10,
        parallelism: 1,
    };
    for (id, name) in [(1, "a"), (2, "b")] {
        assert_eq!(pool.submit(r(id, name), now), Start);
        assert!(pool.ready(name, id));
    }
    pool.finish(2, now);
    assert_eq!(pool.submit(r(3, "a"), now), Queued);
    assert_eq!(pool.submit(r(4, "b"), now), Serve);
    assert_eq!(pool.front().map(|q| q.id), Some(3));
    assert_eq!(pool.submit(r(5, "b"), now), Queued);
    pool.finish(4, now);
    // A new arrival cannot overtake an older ticket for the same target.
    assert_eq!(pool.submit(r(6, "b"), now), Queued);
    assert_eq!(pool.submit(r(7, "b"), now), Unavailable);
    assert_eq!(pool.advance_ticket(6, now), Queued);
    pool.finish(5, now);
    assert_eq!(pool.advance_ticket(5, now), Invalid);
    assert_eq!(pool.advance_ticket(6, now), Serve);
    pool.finish(1, now);
    assert_eq!(pool.advance(now), Serve);
    assert!(pool.front().is_none());
    pool.finish(6, now);
    // A ticket cannot jump ahead of an eviction, even on its former target.
    assert_eq!(pool.submit(r(8, "c"), now), Stop("b".into()));
    pool.finish(3, now);
    assert_eq!(pool.submit(r(9, "a"), now), Queued);
    assert!(pool.stopped("b"));
    assert_eq!(pool.advance(now), Start);
    assert_eq!(pool.advance(now), Serve);
}

#[test]
fn f27_active_requests_survive_pressure() {
    use Decision::*;
    let mut p = Pool::new(20, 1);
    let now = Instant::now();
    let r = |id, content: &str| Request {
        id,
        content: content.into(),
        runtime: "cpu".into(),
        context: 4096,
        bytes: 10,
        parallelism: 2,
    };
    assert_eq!(p.submit(r(1, "a"), now), Start);
    assert!(p.ready("a", 1));
    assert_eq!(p.submit(r(2, "a"), now), Serve);
    assert_eq!(p.submit(r(3, "b"), now), Start);
    assert!(p.ready("b", 3));
    assert_eq!(p.submit(r(4, "c"), now), Queued);
    assert_eq!(p.submit(r(5, "d"), now), Unavailable);
    p.finish(1, now);
    assert_eq!(p.advance(now), Queued);
    assert!(!p.stopped("a"));
    p.finish(3, now);
    assert_eq!(p.advance(now), Stop("b".into()));
    assert_eq!(p.advance(now), Queued);
    assert!(p.stopped("b"));
    assert_eq!(p.advance(now), Start);
    assert_eq!(p.submit(r(6, "d"), now), Queued);
    p.finish(6, now);
    assert!(p.front().is_none());
    p.finish(2, now);
    assert_eq!(p.expire(now + Duration::from_secs(599)), Queued);
    assert_eq!(p.expire(now + Duration::from_secs(600)), Stop("a".into()));
}

impl Decision {
    pub fn retry(&self) -> Option<(u16, (&'static str, &'static str))> {
        matches!(self, Self::Unavailable).then_some((503, ("Retry-After", "5")))
    }
}
/// Emit only on an already accepted SSE response, never for a JSON request.
pub const EVENT_STREAM_HEARTBEAT: &[u8] = b": keep-alive\n\n";
#[test]
fn gateway_idle_clock_starts_after_the_last_active_reply() {
    for minutes in [1, 10, 1440] {
        let mut pool = Pool::new(8, 2);
        let idle = Duration::from_secs(minutes * 60);
        if minutes != 10 {
            pool.set_timeout(idle);
        }
        let now = Instant::now();
        let request = |id| Request {
            id,
            content: "a".into(),
            runtime: "cpu".into(),
            context: 512,
            bytes: 8,
            parallelism: 2,
        };
        assert_eq!(pool.submit(request(1), now), Decision::Start);
        assert!(pool.ready("a", 1));
        assert_eq!(pool.submit(request(2), now), Decision::Serve);
        pool.finish(1, now);
        let end = now + idle + Duration::from_secs(1);
        assert_eq!(pool.expire(end), Decision::Queued);
        pool.finish(2, end);
        assert_eq!(
            pool.expire(end + idle - Duration::from_nanos(1)),
            Decision::Queued
        );
        assert_eq!(pool.expire(end + idle), Decision::Stop("a".into()));
    }
}

#[test]
fn f27_idle_order_and_backend_change() {
    use Decision::*;
    let mut p = Pool::new(20, 4);
    let now = Instant::now();
    let r = |id, name: &str, backend: &str| Request {
        id,
        content: name.into(),
        runtime: backend.into(),
        context: 4096,
        bytes: 10,
        parallelism: 2,
    };
    for (id, name) in [(1, "a"), (2, "z")] {
        assert_eq!(p.submit(r(id, name, "cpu"), now), Start);
        assert!(p.ready(name, id));
    }
    let later = now + Duration::from_secs(1);
    p.finish(2, now);
    p.finish(1, later);
    assert_eq!(p.submit(r(3, "c", "cpu"), later), Stop("z".into()));
    assert!(p.stopped("z"));
    assert_eq!(p.advance(later), Start);
    assert_eq!(p.submit(r(4, "a", "gpu"), later), Stop("a".into()));
    assert!(!p.ready("a", 1));
    assert!(p.stopped("a"));
    assert_eq!(p.advance(later), Start);
    assert_eq!(
        p.submit(
            Request {
                bytes: 21,
                ..r(5, "a", "gpu")
            },
            later
        )
        .retry(),
        Some((503, ("Retry-After", "5")))
    );
}

#[test]
fn f27_abandoned_start_cannot_be_revived() {
    let mut pool = Pool::new(10, 2);
    let now = Instant::now();
    let request = Request {
        id: 1,
        content: "a".into(),
        runtime: "cpu".into(),
        context: 512,
        bytes: 10,
        parallelism: 2,
    };
    assert_eq!(pool.submit(request, now), Decision::Start);
    pool.finish(1, now);
    assert!(!pool.ready("a", 1));
    assert_eq!(pool.expire(now), Decision::Stop("a".into()));
    assert!(pool.stopped("a"));
}

#[test]
fn f27_parallel_capacity_and_reconfiguration() {
    use Decision::*;
    let mut pool = Pool::new(20, 1);
    let now = Instant::now();
    let request = |id, parallelism| Request {
        id,
        content: "a".into(),
        runtime: "cpu".into(),
        context: 512,
        bytes: 10,
        parallelism,
    };
    assert_eq!(pool.submit(request(1, 0), now), Invalid);
    assert_eq!(pool.submit(request(1, MAX_PARALLELISM + 1), now), Invalid);
    assert_eq!(pool.submit(request(1, 2), now), Start);
    assert!(pool.ready("a", 1));
    assert!(!pool.ready("a", 1));
    assert_eq!(pool.submit(request(2, 2), now), Serve);
    assert_eq!(pool.submit(request(3, 2), now), Queued);
    assert_eq!(pool.submit(request(4, 2), now), Unavailable);
    assert_eq!(pool.advance(now), Queued);
    pool.finish(2, now);
    assert_eq!(pool.advance(now), Serve);
    assert_eq!(pool.submit(request(5, 3), now), Queued);
    pool.finish(1, now);
    assert_eq!(pool.advance(now), Queued);
    pool.finish(3, now);
    assert_eq!(pool.advance(now), Stop("a".into()));
    assert!(pool.stopped("a"));
    assert_eq!(pool.advance(now), Start);
}
