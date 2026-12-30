//! Exclusive watcher-owned conversation. No client listener, benchmark,
//! proof or transcript writer can be obtained from this handle.
use super::{Job, forward};
use crate::gateway::Denied::{self, Unavailable as Bad};
use futures_util::future::{Either, select};
use serde_json::Value;
use std::{io, time::Duration};
mod request;

pub struct VaultChat {
    job: Option<Job>,
    content: String,
    closed: bool,
}

impl VaultChat {
    pub(super) fn new(job: Job, content: &str) -> io::Result<Self> {
        job.private_identity(content)
            .map_err(|_| io::ErrorKind::PermissionDenied)?;
        Ok(Self {
            job: Some(job),
            content: content.to_owned(),
            closed: false,
        })
    }

    #[cfg(test)]
    pub(super) fn fixture(job: Job) -> Self {
        Self {
            job: Some(job),
            content: String::new(),
            closed: false,
        }
    }

    fn verify(job: &Job, content: &str) -> Result<(), Denied> {
        #[cfg(test)]
        if content.is_empty() {
            return job.alive().map_err(|_| Bad);
        }
        job.private_identity(content).map(drop)
    }

    pub fn model(&self) -> Option<&str> {
        self.job
            .as_ref()
            .filter(|_| !self.closed)
            .map(|j| j.scope.model.as_str())
    }

    /// The watcher must poll while awaiting input as well as during a turn.
    pub fn tick(&mut self) -> io::Result<()> {
        if !self.closed
            && let Some(job) = self.job.as_mut()
        {
            if matches!(job.tick(), Ok(None)) {
                return Ok(());
            }
            self.stop()?;
        }
        Err(io::ErrorKind::BrokenPipe.into())
    }

    pub fn stop(&mut self) -> io::Result<()> {
        self.closed = true;
        if let Some(job) = self.job.as_mut() {
            job.stop()?;
        }
        self.job = None;
        Ok(())
    }

    /// Deltas are provisional. Commit a turn only after successful completion.
    /// The sink must be bounded and nonblocking. A disconnect, delivery failure
    /// or dropped future retires the entire worker, including its prompt cache.
    pub async fn turn(
        &mut self,
        body: Value,
        cancelled: &dyn Fn() -> bool,
        emit: &mut dyn FnMut(&str) -> Result<(), Denied>,
    ) -> Result<(), Denied> {
        if self.closed {
            return Err(Bad);
        }
        // Own the child across await so dropping this future triggers Job::drop.
        let job = self.job.take().ok_or(Bad)?;
        let result = exchange(&job, &self.content, body, cancelled, emit).await;
        self.job = Some(job);
        if result.is_err() {
            self.stop().map_err(|_| Bad)?;
        }
        result
    }
}

async fn exchange(
    job: &Job,
    content: &str,
    body: Value,
    cancelled: &dyn Fn() -> bool,
    emit: &mut dyn FnMut(&str) -> Result<(), Denied>,
) -> Result<(), Denied> {
    VaultChat::verify(job, content)?;
    let key = &job.credential.as_ref().ok_or(Bad)?.key;
    let (request, limit) = request::request(body, &job.scope.model, key)?;
    let mut prefix = 0;
    let mut deliver = |text: &str| {
        if cancelled() {
            return Err(Bad);
        }
        job.alive().map_err(|_| Bad)?;
        emit(&crate::chat::display_text(text))
    };
    {
        let abort = std::pin::pin!(async {
            while !cancelled() {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        });
        let stream = std::pin::pin!(job.private_exchange(request, limit, cancelled, |text| {
            stream_piece(text, key, &mut prefix, &mut deliver)
        }));
        match select(abort, stream).await {
            Either::Left(_) => return Err(Bad),
            Either::Right((result, _)) => {
                result?;
            }
        }
    }
    VaultChat::verify(job, content)?;
    if prefix > 0 {
        deliver(key.get(..prefix).ok_or(Bad)?)?;
    }
    if cancelled() {
        return Err(Bad);
    }
    Ok(())
}

// Never release a possible credential prefix until the next text
// disambiguates it or a fully validated stop accounts for the entire reply.
fn stream_piece(
    text: &str,
    key: &str,
    prefix: &mut usize,
    emit: &mut dyn FnMut(&str) -> Result<(), Denied>,
) -> Result<(), Denied> {
    let held = key.get(..*prefix).ok_or(Bad)?;
    forward::check_text_fragment(text, key, prefix).map_err(|_| Bad)?;
    let safe = (held.len() + text.len()).checked_sub(*prefix).ok_or(Bad)?;
    if safe > 0 {
        let combined = format!("{held}{text}");
        emit(combined.get(..safe).ok_or(Bad)?)?;
    }
    Ok(())
}

#[test]
fn vault_chat_withholds_split_credentials_and_preserves_unicode() -> Result<(), Denied> {
    let mut prefix = 0;
    let mut output = String::new();
    for part in ["Ωab", "ab", "ab", "ce", "abab", "c"] {
        stream_piece(part, "ababcd", &mut prefix, &mut |s| {
            output.push_str(s);
            Ok(())
        })?;
    }
    assert_eq!(output, "Ωabababce");
    assert_eq!(prefix, 5);
    assert!(stream_piece("d", "ababcd", &mut prefix, &mut |_| panic!("key")).is_err());
    Ok(())
}
