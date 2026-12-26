//! A direct link is eligible only with a strong validator, advertised ranges
//! and independent whole-object digest. Never save URLs or raw ETags.
use super::*;
use crate::hub::{backoff, jitter, poll, wait_for};
use crate::{Evidence, Pinned, RangeSource, Sink, transfer_pinned};
use rlq_vault::records;
use std::{ops::Range, time::SystemTime};

struct Ranges<'a> {
    source: &'a FileSource,
    on_resume: &'a mut dyn FnMut() -> Result<()>,
    attempts: web::Attempts,
    delay: Option<u64>,
}

impl RangeSource<()> for Ranges<'_> {
    fn interrupted(&mut self) -> Result<()> {
        if self.source.traffic.as_ref().is_some_and(|t| t.paused()) {
            return Ok(());
        }
        match self
            .attempts
            .decide(0, false, false, self.delay.take(), jitter())
        {
            web::Decision::WaitMillis(ms) => backoff(ms),
            _ => Err(Error::Interrupted),
        }
    }
    fn revalidate(&mut self, _: &()) -> Result<()> {
        let s = self.source;
        let head = send(
            &s.runtime,
            s.client
                .head(s.url.clone())
                .header(h::ACCEPT_ENCODING, "identity"),
        )?;
        validate(&head)?;
        // Even unchanged metadata cannot authorise a failed conditional request.
        Err(Error::Replan)
    }
    fn committed(&mut self) {
        self.attempts.progress();
    }
    fn open(&mut self, _: &(), range: Range<u64>) -> Result<Response<'_>> {
        poll()?;
        let s = self.source;
        if range.start >= range.end || range.end > s.size {
            return Err(Error::Invalid);
        }
        if let Some(t) = &s.traffic {
            while t.wait()? {
                (self.on_resume)()?;
                let head = send(
                    &s.runtime,
                    s.client
                        .head(s.url.clone())
                        .header(h::ACCEPT_ENCODING, "identity"),
                )?;
                if validate(&head)? != (s.size, s.etag.clone())
                    || !header(&head, h::ACCEPT_RANGES)?
                        .is_some_and(|v| v.eq_ignore_ascii_case("bytes"))
                {
                    return Err(Error::Replan);
                }
            }
        }
        let tag = s.etag.as_ref().ok_or(Error::Invalid)?;
        let request = s
            .client
            .get(s.url.clone())
            .header(h::ACCEPT_ENCODING, "identity")
            .header(h::IF_RANGE, tag)
            .header(h::RANGE, format!("bytes={}-{}", range.start, range.end - 1));
        let r = wait_for(&s.runtime, async { request.send().await }).map_err(|e| {
            if e == Error::Unavailable {
                Error::Interrupted
            } else {
                e
            }
        })?;
        gate(&r)?;
        let code = r.status().as_u16();
        match code {
            200 => {
                if validate(&r)? != (s.size, s.etag.clone()) {
                    return Err(Error::Replan);
                }
                return Err(Error::Restart);
            }
            206 => (),
            412 | 416 => return Err(Error::Replan),
            408 | 429 | 500..=599 => {
                self.delay = header(&r, h::RETRY_AFTER)?
                    .and_then(|v| web::retry_after(&v, SystemTime::now()));
                return Err(Error::Interrupted);
            }
            _ => return Err(Error::Unavailable),
        }
        let (size, etag) = representation(&r)?;
        if etag != s.etag {
            return Err(Error::Replan);
        }
        if size != range.end - range.start {
            return Err(Error::Invalid);
        }
        let actual = header(&r, h::CONTENT_RANGE)?;
        let expected = format!("bytes {}-{}/{}", range.start, range.end - 1, s.size);
        if actual.as_ref() != Some(&expected) {
            return Err(Error::Invalid);
        }
        let body = Body {
            budget: None,
            traffic: s.traffic.clone(),
            runtime: s.runtime.clone(),
            response: r,
            pending: Default::default(),
        };
        let body: Box<dyn Read> = if range.start == 0 {
            Box::new(screened(body, size)?)
        } else {
            Box::new(body)
        };
        Ok(Response {
            status: code,
            range: actual,
            encoding: None,
            restriction: false,
            body,
        })
    }
}
impl FileSource {
    pub fn checkpoint_id(&self, reference: &str) -> Result<String> {
        if !self.ranges || !crate::hex(reference, 64) {
            return Err(Error::Invalid);
        }
        let key = (
            records::digest(self.url.as_str().as_bytes()),
            self.validator(),
            self.size,
            reference,
        );
        Ok(records::digest(
            &serde_json::to_vec(&key).map_err(|_| Error::Invalid)?,
        ))
    }
    pub fn resume(
        &self,
        reference: &str,
        sink: &mut impl Sink,
        mut on_resume: impl FnMut() -> Result<()>,
        mut verify: impl FnMut() -> Result<()>,
        report: impl FnMut(u64),
    ) -> Result<String> {
        let pinned = Pinned {
            file: &(),
            evidence: &Evidence::Sha256(reference.to_owned()),
            size: self.size,
            identity: self.checkpoint_id(reference)?,
        };
        let mut ranges = Ranges {
            source: self,
            on_resume: &mut on_resume,
            attempts: Default::default(),
            delay: None,
        };
        transfer_pinned(
            pinned,
            &mut ranges,
            sink,
            || {
                poll()?;
                verify()
            },
            report,
        )
    }
}
