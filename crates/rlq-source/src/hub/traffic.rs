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
    fn now(self) -> Result<bool> {
        let zone = jiff::tz::TimeZone::try_system().map_err(|_| Error::Unavailable)?;
        let t = zone.to_datetime(jiff::Timestamp::now());
        Ok(self.contains(t.hour() as u16 * 60 + t.minute() as u16))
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
        self.credit = self.credit.saturating_add(added).min(65536 * 1_000_000_000);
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
    window: Option<Window>,
    bucket: Option<Rc<RefCell<Bucket>>>,
}
impl Traffic {
    pub(super) fn new(limit: Option<&str>, between: Option<&str>) -> Result<Option<Self>> {
        if limit.is_none() && between.is_none() {
            return Ok(None);
        }
        let window = between.map(Window::parse).transpose()?;
        if let Some(w) = window {
            w.now()?;
        }
        let bucket = if let Some(s) = limit {
            let rate = s
                .strip_suffix("MB/s")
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
        Ok(Some(Self { window, bucket }))
    }
    pub(super) fn wait(&self) -> Result<bool> {
        let mut waited = false;
        if let Some(w) = self.window {
            while !w.now()? {
                poll()?;
                waited = true;
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        Ok(waited)
    }
    pub(super) fn charge(&self, n: u64) -> Result<()> {
        loop {
            poll()?;
            if let Some(w) = self.window
                && !w.now()?
            {
                return Err(Error::Interrupted);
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
    let start = Instant::now();
    for _ in 0..50 {
        t.charge(50000)?;
        sibling.charge(50000)?;
    }
    let elapsed = start.elapsed().as_secs_f64();
    assert!((0.909..=1.1112).contains(&elapsed), "{elapsed}");
    Ok(())
}
