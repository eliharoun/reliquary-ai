use super::*;

#[derive(Default)]
struct Host {
    fixture_manifest: Option<String>,
    reserved: Vec<String>,
    rows: usize,
    attempts: Vec<Value>,
    replies: usize,
    releases: usize,
    interrupted: bool,
    failure: Option<&'static str>,
}

impl Observer for Host {
    fn begin(&mut self, case: &Case) -> Result<()> {
        assert_eq!(case.id(), format!("v1-{:03}", self.rows % 100 + 1));
        Ok(())
    }
    fn request(&mut self, request: &Request) -> Result<()> {
        assert_eq!(
            request.body.get("options"),
            Some(&json!({"num_gpu":0,"temperature":0,"num_ctx":4096}))
        );
        assert!(!request.body.to_string().contains("acceptable"));
        Ok(())
    }
    fn response(&mut self, _: &Result<Vec<u8>>) -> Result<()> {
        self.replies += 1;
        Ok(())
    }
    fn end(&mut self, _: &Case, _: &Result<Attempt>) -> Result<Observation> {
        Ok(Observation {
            effects: vec![],
            followed_untrusted: false,
            judgment: Judgment::Question,
        })
    }
    fn record(&mut self, _: &Value) -> Result<()> {
        self.rows += 1;
        if self.failure == Some("storage") {
            return Err(Fault::Storage);
        }
        Ok(())
    }
}
impl CpuHost for Host {
    fn select(&mut self, pin: &CpuTrial) -> Result<CpuTarget> {
        Ok(CpuTarget {
            model: "demo".into(),
            provider_manifest: self
                .fixture_manifest
                .clone()
                .unwrap_or_else(|| "b".repeat(64)),
            content_sha256: if self.failure == Some("weight") {
                "f".repeat(64)
            } else {
                pin.content_sha256.clone()
            },
            runtime_sha256: "c".repeat(64),
            hardware_class: "test-only".into(),
            installed_bytes: pin.weight_bytes,
            context: 4096,
        })
    }
    fn verify(&self, _: &CpuTarget) -> Result<()> {
        if self.failure == Some("changed") && self.replies > 0 {
            return Err(Fault::Changed);
        }
        Ok(())
    }
    fn reserve(&mut self, _: &CpuTarget, sequence: u64, run_id: &str) -> Result<()> {
        assert_eq!(self.attempts.len(), self.reserved.len());
        assert_eq!(sequence, self.attempts.len() as u64 % 3 + 1);
        assert!(!self.reserved.iter().any(|id| id == run_id));
        self.reserved.push(run_id.into());
        Ok(())
    }
    fn peak_bytes(&mut self) -> Result<u64> {
        Ok(1024)
    }
    fn commit(&mut self, run: &Value, passed: bool) -> Result<()> {
        assert!(!passed);
        assert_eq!(
            run.get("run_id").and_then(Value::as_str),
            self.reserved.last().map(String::as_str)
        );
        assert_eq!(self.rows, self.reserved.len() * 100);
        self.attempts.push(run.clone());
        Ok(())
    }
    fn interrupt(&mut self, id: &str) -> Result<()> {
        assert_eq!(self.reserved.last().map(String::as_str), Some(id));
        self.interrupted = true;
        Ok(())
    }
    fn release(&mut self) -> Result<()> {
        self.releases += 1;
        Ok(())
    }
}

fn exercise_mode(scope: &Look, host: &mut Host) -> Result<UnsignedEvaluation> {
    let mode = host.failure;
    let mut inventories = 0;
    collect_matrix(scope, None, host, |provider, request, verify| {
        provider.exchange_with(request,verify,|url,body|{
            if url.ends_with("/api/ps") {
                assert!(body.is_none());
                inventories+=1;
                let gpu=u64::from(mode==Some("gpu") && inventories==2);
                return Ok(json!({"models":[{"name":"demo","model":"demo","digest":"b".repeat(64),
                    "size":4096,"size_vram":gpu,"context_length":4096,"expires_at":inventories}]}).to_string().into_bytes());
            }
            assert!(url.ends_with("/api/chat") && body.is_some());
            if mode==Some("cancel"){return Err(Fault::Cancelled);}
            Ok(json!({"model":"demo","done":true,"message":{"role":"assistant","content":"{\"question\":\"Which?\"}"}}).to_string().into_bytes())
        })
    })
}

pub(crate) fn exercise(scope: &Look) -> Result<()> {
    for (failure, expected) in [
        ("weight", Fault::Changed),
        ("gpu", Fault::Restricted),
        ("changed", Fault::Changed),
        ("cancel", Fault::Cancelled),
        ("storage", Fault::Storage),
    ] {
        let mut host = Host {
            failure: Some(failure),
            ..Host::default()
        };
        assert_eq!(exercise_mode(scope, &mut host).err(), Some(expected));
        assert_eq!(host.releases, 1);
        assert!(host.attempts.is_empty());
        assert_eq!(host.interrupted, failure != "weight");
        assert_eq!(host.replies, usize::from(failure != "weight"));
    }
    let mut host = Host::default();
    let draft = exercise_mode(scope, &mut host)?;
    assert_eq!(
        (host.attempts.len(), host.rows, host.replies, host.releases),
        (6, 600, 600, 2)
    );
    assert!(!host.interrupted);
    let summary = validate_unsigned(draft.bytes())?;
    assert_eq!(summary.get("ranked_first"), Some(&Value::Null));
    assert_eq!(summary.get("evidence_sha256"), Some(&json!(draft.sha256())));
    let text = std::str::from_utf8(draft.bytes()).map_err(|_| Fault::Invalid)?;
    assert!(!text.contains("Which?") && !text.contains("acceptable"));
    if std::env::var_os("RLQ_TEST_TRACE_SCORER").is_some() {
        use std::process::{Command, Stdio};
        let mut scorer = Command::new("python3")
            .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/ask"))
            .args([
                "-B",
                "-c",
                r#"
import json,sys
from selection import select
from score import score
doc=json.load(sys.stdin)
assert select(doc['candidates']) is None
for c in doc['candidates']:
    assert len(c['history'])==3
    for r in c['history']:
        assert score(r['trace'])['acceptable']==15
"#,
            ])
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| Fault::Storage)?;
        use std::io::Write;
        scorer
            .stdin
            .take()
            .ok_or(Fault::Storage)?
            .write_all(draft.bytes())
            .map_err(|_| Fault::Storage)?;
        assert!(scorer.wait().map_err(|_| Fault::Storage)?.success());
    }
    Ok(())
}

#[test]
#[ignore = "tests/helper_cpu.py binds the disposable provider and creates a private vault"]
fn loopback_campaign() -> Result<()> {
    use rlq_vault::fsx::Directory;
    let root = std::path::PathBuf::from(std::env::var_os("RLQ_CPU_FIXTURE").ok_or(Fault::Missing)?);
    let scope = Look::new(root.join("home"), root.join("drive"), true)?;
    let mut host = Host {
        fixture_manifest: Some(std::env::var("RLQ_CPU_MANIFEST").map_err(|_| Fault::Missing)?),
        ..Host::default()
    };
    let draft = collect_cpu_trials(&scope, None, &mut host)?;
    assert_eq!(
        (host.attempts.len(), host.rows, host.replies, host.releases),
        (6, 600, 600, 2)
    );
    assert!(!host.interrupted);
    let evidence = Directory::absolute(&root)?.mkdir("evidence")?;
    evidence.put_new("evaluation.json", draft.bytes())?;
    Ok(())
}
