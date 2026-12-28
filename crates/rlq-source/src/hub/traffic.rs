use super::*;
use std::{rc::Rc, time::Instant};

#[derive(Clone, Copy)]
struct Window(u16, u16);
fn minute(raw: &str) -> Result<u16> {
    let (h, m) = raw.split_once(':').ok_or(Error::Invalid)?;
    if h.len() != 2 || m.len() != 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return Err(Error::Invalid);
    }
    let hour = h.parse::<u16>().map_err(|_| Error::Invalid)?;
    let min = m.parse::<u16>().map_err(|_| Error::Invalid)?;
    if hour > 23 || min > 59 {
        return Err(Error::Invalid);
    }
    Ok(hour * 60 + min)
}
impl Window {
    fn parse(raw: &str) -> Result<Self> {
        let (a, b) = raw.split_once('-').ok_or(Error::Invalid)?;
        let value = Self(minute(a)?, minute(b)?);
        if value.0 == value.1 {
            return Err(Error::Invalid);
        }
        Ok(value)
    }
    fn contains(self, n: u16) -> bool {
        if self.0 < self.1 {
            (self.0..self.1).contains(&n)
        } else {
            n >= self.0 || n < self.1
        }
    }
    fn sample(self, zone: &jiff::tz::TimeZone, at: jiff::Timestamp) -> (bool, Clock) {
        let t = zone.to_datetime(at);
        (
            self.contains(t.hour() as u16 * 60 + t.minute() as u16),
            Clock {
                seconds: at.as_second(),
                offset: zone.to_offset(at).seconds(),
            },
        )
    }
    fn now(self) -> Result<(bool, Clock)> {
        let zone = jiff::tz::TimeZone::try_system().map_err(|_| Error::Unavailable)?;
        Ok(self.sample(&zone, jiff::Timestamp::now()))
    }
}
#[derive(Clone, Copy)]
struct Clock {
    seconds: i64,
    offset: i32,
}
impl Clock {
    // The minimum closed interval is one minute. A gap this long can
    // hide a complete boundary crossing while the computer is asleep.
    fn discontinuity(self, previous: Self) -> bool {
        previous.offset != self.offset || !(0..60).contains(&(self.seconds - previous.seconds))
    }
}
struct Bucket {
    last: Instant,
    rate: u64,
    credit: u128,
}
impl Bucket {
    fn delay(&mut self, n: u64, now: Instant) -> u64 {
        let rate = u128::from(self.rate);
        let added = now
            .saturating_duration_since(self.last)
            .as_nanos()
            .saturating_mul(rate);
        self.last = now;
        // Retain at most half a second across checkpoint hashing and
        // fsync, capped at one chunk. Never bank idle time overnight.
        let capacity = (rate / 2).min(u128::from(crate::CHUNK)) * 1_000_000_000;
        self.credit = self.credit.saturating_add(added).min(capacity);
        let need = u128::from(n) * 1_000_000_000;
        if self.credit >= need {
            self.credit -= need;
            0
        } else {
            (need - self.credit).div_ceil(rate) as u64
        }
    }
}
#[derive(Clone)]
pub(super) struct Traffic {
    last_sample: Rc<std::cell::Cell<Option<Clock>>>,
    paused: Rc<std::cell::Cell<bool>>,
    window: Option<Window>,
    bucket: Option<Rc<RefCell<Bucket>>>,
}
impl Traffic {
    pub(super) fn new(limit: Option<&str>, between: Option<&str>) -> Result<Option<Self>> {
        if limit.is_none() && between.is_none() {
            return Ok(None);
        }
        let window = between.map(Window::parse).transpose()?;
        let last_sample = Rc::new(std::cell::Cell::new(
            window.map(Window::now).transpose()?.map(|(_, clock)| clock),
        ));
        let bucket = if let Some(s) = limit {
            let rate = s
                .strip_suffix("MB/s")
                .filter(|v| v.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|n| (1..=10000).contains(n))
                .ok_or(Error::Invalid)?
                * 1_000_000;
            Some(Rc::new(RefCell::new(Bucket {
                rate,
                credit: 0,
                last: Instant::now(),
            })))
        } else {
            None
        };
        Ok(Some(Self {
            window,
            last_sample,
            bucket,
            paused: Default::default(),
        }))
    }
    pub(super) fn wait(&self, runtime: &Runtime, permitted: &dyn Fn() -> bool) -> Result<bool> {
        self.wait_after(runtime, permitted, || {})
    }
    pub(super) fn wait_after(
        &self,
        runtime: &Runtime,
        permitted: &dyn Fn() -> bool,
        close: impl FnOnce(),
    ) -> Result<bool> {
        let mut close = Some(close);
        let mut waited = self.paused.replace(false);
        if let Some(w) = self.window {
            loop {
                let (allowed, clock) = w.now()?;
                if self
                    .last_sample
                    .replace(Some(clock))
                    .is_some_and(|prior| clock.discontinuity(prior))
                {
                    waited = true;
                }
                waited |= !allowed;
                if waited && let Some(close) = close.take() {
                    close();
                }
                if allowed {
                    break;
                }
                poll()?;
                if !permitted() {
                    return Err(Error::Replan);
                }
                // Let the single-thread HTTP driver close dropped requests
                // while the transfer waits outside the window.
                runtime.block_on(async { tokio::time::sleep(Duration::from_millis(100)).await });
            }
        }
        if waited && let Some(bucket) = &self.bucket {
            let mut b = bucket.borrow_mut();
            b.last = Instant::now();
            b.credit = 0;
        }
        Ok(waited)
    }
    pub(super) fn paused(&self) -> bool {
        self.paused.get()
    }
    pub(super) fn charge(&self, n: u64) -> Result<()> {
        loop {
            poll()?;
            if let Some(w) = self.window {
                let (allowed, clock) = w.now()?;
                let gap = self
                    .last_sample
                    .replace(Some(clock))
                    .is_some_and(|prior| clock.discontinuity(prior));
                if !allowed || gap {
                    self.paused.set(true);
                    return Err(Error::Interrupted);
                }
            }
            let Some(b) = &self.bucket else { return Ok(()) };
            let delay = b.borrow_mut().delay(n, Instant::now());
            if delay == 0 {
                return Ok(());
            }
            std::thread::sleep(Duration::from_nanos(delay.min(50_000_000)));
        }
    }
}
#[test]
fn shared_rate_and_civil_boundaries() -> Result<()> {
    let w = Window::parse("22:00-07:00")?;
    assert!(
        w.contains(1320)
            && w.contains(0)
            && w.contains(419)
            && !w.contains(420)
            && !w.contains(1319)
    );
    assert!(Window::parse("24:00-00:00").is_err());
    let t = Traffic::new(Some("5MB/s"), None)?.ok_or(Error::Invalid)?;
    let sibling = t.clone();
    sibling.paused.set(true);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|_| Error::Invalid)?;
    assert!(t.paused() && t.wait(&rt, &|| true)? && !sibling.wait(&rt, &|| true)?);
    let start = Instant::now();
    for _ in 0..50 {
        t.charge(50000)?;
        sibling.charge(50000)?;
    }
    let elapsed = start.elapsed().as_secs_f64();
    assert!((0.909..=1.1112).contains(&elapsed), "{elapsed}");
    Ok(())
}

#[test]
fn bounded_credit_after_checkpoint() {
    let start = Instant::now();
    let mut bucket = Bucket {
        last: start,
        rate: 5_000_000,
        credit: 0,
    };
    let after = start + Duration::from_secs(60);
    assert_eq!(bucket.delay(0, after), 0);
    assert_eq!(bucket.credit, 2_500_000 * 1_000_000_000);
    assert_eq!(bucket.delay(2_500_000, after), 0);
    assert_eq!(bucket.delay(50_000, after), 10_000_000);
}

#[cfg(any(unix, windows))]
#[test]
fn civil_transitions_and_suspended_reader() -> Result<()> {
    let ny = jiff::tz::TimeZone::get("America/New_York").map_err(|_| Error::Unavailable)?;
    let utc = jiff::tz::TimeZone::UTC;
    let civil = Window::parse("01:00-02:00")?;
    let sample = |raw: &str| -> Result<_> {
        Ok(civil.sample(&ny, raw.parse().map_err(|_| Error::Invalid)?))
    };
    let (first, a) = sample("2024-11-03T05:59:59Z")?;
    let (second, b) = sample("2024-11-03T06:00:00Z")?;
    assert!(first && second && b.discontinuity(a));
    let (before, c) = sample("2024-03-10T06:59:59Z")?;
    let (after, d) = sample("2024-03-10T07:00:00Z")?;
    assert!(before && !after && d.discontinuity(c));
    let (abroad, e) = civil.sample(
        &utc,
        "2024-11-03T06:00:00Z".parse().map_err(|_| Error::Invalid)?,
    );
    assert!(!abroad && e.discontinuity(b));
    assert!(
        Clock {
            seconds: b.seconds + 60,
            ..b
        }
        .discontinuity(b)
    );
    assert!(a.discontinuity(b));
    assert!(
        !Clock {
            seconds: b.seconds + 1,
            ..b
        }
        .discontinuity(b)
    );
    Ok(())
}

#[test]
fn stalled_request_detects_clock_jump_without_restarting() -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|_| Error::Invalid)?;
    // Always begin inside the window, including across midnight.
    let zone = jiff::tz::TimeZone::try_system().map_err(|_| Error::Unavailable)?;
    let now = zone.to_datetime(jiff::Timestamp::now());
    let minute = now.hour() as u16 * 60 + now.minute() as u16;
    let mut traffic = Traffic::new(Some("5MB/s"), None)?.ok_or(Error::Invalid)?;
    traffic.window = Some(Window((minute + 1440 - 30) % 1440, (minute + 30) % 1440));
    let starts = Cell::new(0);
    let result: Result<()> = drive_payload(&rt, Some(&traffic), &|| true, async {
        starts.set(starts.get() + 1);
        let mut seen = traffic.last_sample.get().ok_or(Error::Invalid)?;
        seen.seconds -= 120;
        traffic.last_sample.set(Some(seen));
        tokio::time::sleep(Duration::from_secs(1)).await;
        Ok(())
    });
    assert_eq!(result, Err(Error::Interrupted));
    assert_eq!(starts.get(), 1);
    assert!(traffic.paused() && traffic.wait(&rt, &|| true)?);
    traffic.window = Some(Window((minute + 360) % 1440, (minute + 420) % 1440));
    let closed = Cell::new(false);
    let checks = Cell::new(0);
    let result = traffic.wait_after(
        &rt,
        &|| {
            assert!(closed.get());
            checks.set(checks.get() + 1);
            checks.get() == 1
        },
        || closed.set(true),
    );
    assert_eq!(result, Err(Error::Replan));
    assert_eq!(checks.get(), 2);
    Ok(())
}
