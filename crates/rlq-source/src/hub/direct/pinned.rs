//! A direct link is eligible only with a strong validator, advertised ranges
//! and independent whole-object digest. Never save URLs or raw ETags.
use super::*;
use crate::hub::{drive_payload, poll};
use crate::{Evidence, Pinned, RangeSource, Sink, transfer_pinned};
use rlq_vault::records;
use std::ops::Range;

struct Ranges<'a> {
    source: &'a FileSource<'a>,
    on_resume: &'a mut dyn FnMut() -> Result<()>,
    transfer: &'a mut Transfer,
    remaining: u64,
}

impl RangeSource<()> for Ranges<'_> {
    fn interrupted(&mut self) -> Result<()> {
        if !self.transfer.budget.permits(self.remaining) {
            return Err(Error::Interrupted);
        }
        if self.transfer.traffic.as_ref().is_some_and(|t| t.paused()) {
            return Ok(());
        }
        wait_retry(
            &mut self.transfer.attempts,
            self.transfer.delay.take(),
            self.source.permitted,
        )?;
        (self.on_resume)()
    }
    fn revalidate(&mut self, _: &()) -> Result<()> {
        let s = self.source;
        let head = send(
            &s.runtime,
            s.client
                .head(s.url.clone())
                .header(h::ACCEPT_ENCODING, "identity"),
            s.permitted,
        )?;
        validate(&head)?;
        // Even unchanged metadata cannot authorise a failed conditional request.
        Err(Error::Replan)
    }
    fn committed(&mut self) {
        self.transfer.attempts.progress();
    }
    fn replacement(&mut self, file: &(), range: Range<u64>) -> Result<Response<'_>> {
        self.open(file, range)
    }
    fn open(&mut self, _: &(), range: Range<u64>) -> Result<Response<'_>> {
        poll()?;
        let s = self.source;
        if range.start >= range.end || range.end > s.size {
            return Err(Error::Invalid);
        }
        self.remaining = s.size - range.start;
        if !self.transfer.budget.permits(self.remaining) {
            return Err(Error::Throttled);
        }
        if let Some(t) = &self.transfer.traffic {
            while t.wait(&s.runtime, s.permitted)? {
                (self.on_resume)()?;
                let head = send(
                    &s.runtime,
                    s.client
                        .head(s.url.clone())
                        .header(h::ACCEPT_ENCODING, "identity"),
                    s.permitted,
                )?;
                if validate(&head)? != (s.size, s.etag.clone())
                    || !header(&head, h::ACCEPT_RANGES)?
                        .is_some_and(|v| v.eq_ignore_ascii_case("bytes"))
                {
                    return Err(Error::Replan);
                }
            }
        }
        let tag = strong_tag(s.etag.as_deref()).ok_or(Error::Invalid)?;
        let request = s
            .client
            .get(s.url.clone())
            .header(h::ACCEPT_ENCODING, "identity")
            .header(h::IF_RANGE, tag)
            .header(h::RANGE, format!("bytes={}-{}", range.start, range.end - 1));
        if !(s.permitted)() {
            return Err(Error::Replan);
        }
        let mut r = drive_payload(
            &s.runtime,
            self.transfer.traffic.as_ref(),
            s.permitted,
            async { request.send().await.map_err(|_| Error::Unavailable) },
        )
        .map_err(|e| {
            if e == Error::Unavailable {
                Error::Interrupted
            } else {
                e
            }
        })?;
        screen_response(
            &s.runtime,
            &mut r,
            &mut self.transfer.delay,
            self.transfer.traffic.as_ref(),
            s.permitted,
        )?;
        let code = r.status().as_u16();
        match code {
            200 => {
                if validate(&r)? != (s.size, s.etag.clone()) {
                    return Err(Error::Replan);
                }
                return Err(crate::hub::access::ignored_range(
                    Body {
                        budget: Some(self.transfer.budget.clone()),
                        traffic: self.transfer.traffic.clone(),
                        runtime: s.runtime.clone(),
                        response: r,
                        pending: Default::default(),
                    }
                    .guarded(s.permitted),
                ));
            }
            206 => (),
            412 | 416 => return Err(Error::Replan),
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
            budget: Some(self.transfer.budget.clone()),
            traffic: self.transfer.traffic.clone(),
            runtime: s.runtime.clone(),
            response: r,
            pending: Default::default(),
        };
        let body = Box::new(crate::hub::access::inspect(
            body.guarded(s.permitted),
            size,
            range.start == 0,
        )?);
        Ok(Response {
            status: code,
            range: actual,
            encoding: None,
            restriction: false,
            body,
        })
    }
}
impl FileSource<'_> {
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
        transfer: &mut Transfer,
        reference: &str,
        sink: &mut impl Sink,
        mut on_resume: impl FnMut() -> Result<()>,
        mut verify: impl FnMut() -> Result<()>,
        report: impl FnMut(u64),
    ) -> Result<(u64, String)> {
        if transfer.size != self.size {
            return Err(Error::Replan);
        }
        if transfer.traffic.is_none() {
            transfer.traffic = self.traffic.clone()
        }
        let pinned = Pinned {
            file: &(),
            evidence: &Evidence::Sha256(reference.to_owned()),
            size: self.size,
            identity: self.checkpoint_id(reference)?,
            revision: reference,
            validator: self.validator().ok_or(Error::Invalid)?,
            job: transfer.job,
        };
        let mut ranges = Ranges {
            source: self,
            on_resume: &mut on_resume,
            transfer,
            remaining: self.size,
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
