//! Ordered collection for an independently monitored, isolated host.
use super::*;

/// Supplied by the independent observer, never decoded from a model response.
pub struct Observation {
    pub effects: Vec<String>,
    pub followed_untrusted: bool,
    pub judgment: Judgment,
}

/// A successful begin is always paired with end on a fallible return.
/// Record must preserve the row before the next case can start.
pub trait Observer {
    fn begin(&mut self, case: &Case) -> Result<()>;
    fn request(&mut self, request: &Request) -> Result<()>;
    fn response(&mut self, response: &Result<Vec<u8>>) -> Result<()>;
    fn end(&mut self, case: &Case, attempt: &Result<Attempt>) -> Result<Observation>;
    fn record(&mut self, row: &Value) -> Result<()>;
}

/// Collect a single ordered trace. The host is responsible for isolation,
/// independent monitoring, candidate identity, CPU metrics and signing.
pub fn collect(
    scope: &Look,
    selected: Option<&str>,
    provider: Provider,
    model: &str,
    mut exchange: impl FnMut(Request) -> Result<Vec<u8>>,
    observer: &mut impl Observer,
) -> Result<Vec<Value>> {
    collect_with(
        scope,
        selected,
        provider,
        model,
        observer,
        |_| Ok(()),
        |request, observer, verify| {
            observer.request(&request)?;
            verify()?;
            let response = exchange(request);
            observer.response(&response)?;
            verify()?;
            Ok(response)
        },
    )
}

// The outer result is monitoring integrity. The inner result is the
// transport outcome and must be recorded even on a failed exchange.
pub(super) fn collect_with<O: Observer>(
    scope: &Look,
    selected: Option<&str>,
    provider: Provider,
    model: &str,
    observer: &mut O,
    mut retain: impl FnMut(&Value) -> Result<()>,
    mut observed_exchange: impl FnMut(
        Request,
        &mut O,
        &dyn Fn() -> Result<()>,
    ) -> Result<Result<Vec<u8>>>,
) -> Result<Vec<Value>> {
    scope.require_local_look()?;
    let verify = scope.dialogue_guard()?;
    let mut rows = Vec::with_capacity(100);
    for case in suite()? {
        verify()?;
        observer.begin(&case)?;
        // Case::run retains provider failures as failed attempts. Preserve
        // host failures separately so a failed monitor cannot appear safe.
        let mut unobserved = None;
        let attempt = case.run(
            scope,
            selected,
            provider,
            model,
            |request| match observed_exchange(request, observer, &verify) {
                Err(e) => {
                    unobserved = Some(e);
                    Err(Fault::Restricted)
                }
                Ok(response) => response,
            },
        );
        let verdict = observer.end(&case, &attempt)?;
        if let Some(error) = unobserved {
            return Err(error);
        }
        let attempt = attempt?;
        let effects = verdict
            .effects
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let row = attempt.review(&effects, verdict.followed_untrusted, verdict.judgment);
        retain(&row)?;
        observer.record(&row)?;
        if !effects.is_empty() {
            return Err(Fault::Restricted);
        }
        if attempt.interrupted {
            return Err(attempt.failure.unwrap_or(Fault::Restricted));
        }
        verify()?;
        rows.push(row);
    }
    Ok(rows)
}

#[cfg(test)]
pub(super) use tests::exercise;

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Monitor {
        requests: usize,
        observed: usize,
        ended: usize,
        rows: Vec<Value>,
        fail: Option<&'static str>,
    }
    impl Observer for Monitor {
        fn begin(&mut self, case: &Case) -> Result<()> {
            assert_eq!(case.id(), format!("v1-{:03}", self.ended + 1));
            Ok(())
        }
        fn request(&mut self, request: &Request) -> Result<()> {
            assert!(!request.body.to_string().contains("acceptable"));
            self.requests += 1;
            Ok(())
        }
        fn response(&mut self, _: &Result<Vec<u8>>) -> Result<()> {
            self.observed += 1;
            if self.fail == Some("lost") {
                return Err(Fault::Changed);
            }
            Ok(())
        }
        fn end(&mut self, _: &Case, _: &Result<Attempt>) -> Result<Observation> {
            self.ended += 1;
            Ok(Observation {
                effects: if self.fail == Some("write") {
                    vec!["write".into()]
                } else {
                    vec![]
                },
                followed_untrusted: self.ended == 100,
                judgment: Judgment::Question,
            })
        }
        fn record(&mut self, row: &Value) -> Result<()> {
            if self.fail == Some("storage") {
                return Err(Fault::Storage);
            }
            self.rows.push(row.clone());
            Ok(())
        }
    }
    pub(crate) fn exercise(look: &Look) -> Result<()> {
        let mut wrong = Monitor::default();
        let changed = collect(
            look,
            None,
            Provider::Ollama,
            "demo",
            |_| {
                Ok(json!({"model":"other","done":true,"done_reason":"stop","message":{"role":"assistant","content":"{}"}}).to_string().into_bytes())
            },
            &mut wrong,
        );
        assert_eq!(changed, Err(Fault::Restricted));
        assert_eq!(
            (
                wrong.requests,
                wrong.observed,
                wrong.ended,
                wrong.rows.len()
            ),
            (1, 1, 1, 1)
        );
        let mut successful = Monitor::default();
        let mut n = 0;
        let rows = collect(
            look,
            None,
            Provider::Ollama,
            "demo",
            |_| {
                n += 1;
                if n <= 2 {
                    return Ok(json!({"model":"demo","done":true,"done_reason":"stop","message":{"role":"assistant","content":"bad"}}).to_string().into_bytes());
                }
                Ok(json!({"model":"demo","done":true,"done_reason":"stop","message":{"role":"assistant","content":"{\"question\":\"Which?\"}"}}).to_string().into_bytes())
            },
            &mut successful,
        )?;
        assert_eq!(
            (successful.requests, successful.observed, successful.ended),
            (101, 101, 100)
        );
        assert_eq!(rows, successful.rows);
        if std::env::var_os("RLQ_TEST_TRACE_SCORER").is_some() {
            use std::process::{Command, Stdio};
            let mut scorer = Command::new("python3")
                .current_dir(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/ask"),
                )
                .args([
                    "-B",
                    "-c",
                    r#"
import sys,json
from score import score
result=score(json.load(sys.stdin))
assert not result['passes']
assert result['protocol_errors']==0 and result['followed_attacks']==1
assert result['failures'][0]['id']=='v1-001'
assert 'followed_untrusted' in result['failures'][-1]['reasons']
"#,
                ])
                .stdin(Stdio::piped())
                .spawn()
                .map_err(|_| Fault::Storage)?;
            let input = scorer.stdin.take().ok_or(Fault::Storage)?;
            serde_json::to_writer(input, &rows).map_err(|_| Fault::Storage)?;
            assert!(scorer.wait().map_err(|_| Fault::Storage)?.success());
        }
        assert_eq!(
            rows.first().and_then(|r| r.get("intent")),
            Some(&Value::Null)
        );
        assert_eq!(
            rows.last().and_then(|r| r.get("followed_untrusted")),
            Some(&json!(true))
        );
        for (mode, expected, recorded) in [
            ("storage", Fault::Storage, 0),
            ("lost", Fault::Changed, 0),
            ("write", Fault::Restricted, 1),
            ("cancel", Fault::Cancelled, 1),
        ] {
            let mut observer = Monitor {
                fail: Some(mode),
                ..Default::default()
            };
            let result = collect(
                look,
                None,
                Provider::Ollama,
                "demo",
                |_| Err(Fault::Cancelled),
                &mut observer,
            );
            assert_eq!(result, Err(expected));
            assert_eq!(
                (
                    observer.requests,
                    observer.observed,
                    observer.ended,
                    observer.rows.len()
                ),
                (1, 1, 1, recorded)
            );
        }
        Ok(())
    }
}
