use super::*;
use rlq_vault::fsx::Directory;

#[derive(Default)]
struct Host {
    selections: usize,
    fixture_manifest: Option<String>,
    reserved: Vec<String>,
    rows: usize,
    attempts: Vec<Value>,
    requests: usize,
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
        self.requests += 1;
        assert_eq!(
            request.body.get("options"),
            Some(&json!({"num_gpu":0,"temperature":0,"num_ctx":4096,"use_mmap":true}))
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
        assert_eq!(self.selections, self.releases);
        self.selections += 1;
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
            runtime_sha256: if self.failure == Some("target") && self.selections == 2 {
                "d".repeat(64)
            } else {
                "c".repeat(64)
            },
            hardware_class: "test-only".into(),
            installed_bytes: pin.weight_bytes,
            context: 4096,
        })
    }
    fn runner_identity(&self) -> Result<[u8; 32]> {
        assert_eq!(self.selections, self.releases + 1);
        let generation = match self.failure {
            Some("zero") => 0,
            Some("reused") => 1,
            Some("replaced") if self.replies > 0 => 255,
            _ => u8::try_from(self.selections).map_err(|_| Fault::Invalid)?,
        };
        Ok([generation; 32])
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
        assert_eq!(self.selections, self.releases);
        if self.failure == Some("release") {
            return Err(Fault::Storage);
        }
        Ok(())
    }
}

fn exercise_mode(
    scope: &Look,
    host: &mut Host,
    directory: &Directory,
) -> Result<UnsignedEvaluation> {
    let mode = host.failure;
    let mut inventories = 0_usize;
    collect_matrix(scope, None, host, directory, |provider, request, verify| {
        provider.exchange_with(request, verify, |url, body| {
            if url.ends_with("/api/ps") {
                assert!(body.is_none());
                inventories += 1;
                let gpu = u64::from(mode == Some("gpu") && inventories == 2);
                let inventory = json!({"models":[{
                    "name":"demo", "model":"demo", "digest":"b".repeat(64),
                    "size":4096, "size_vram":gpu, "context_length":4096, "expires_at":inventories
                }]});
                return Ok(inventory.to_string().into_bytes());
            }
            assert!(url.ends_with("/api/chat") && body.is_some());
            // One inventory check on each side of a single prompt per case.
            let sent = inventories.checked_sub(1).ok_or(Fault::Invalid)? / 2;
            let attempt = sent / 100 + 1;
            let journal = directory.child("cpu-campaign")?;
            journal.read(&format!("{attempt}-reserved.json"))?;
            let previous = sent % 100;
            if previous > 0 {
                journal.read(&format!("{attempt}-{previous:03}.json"))?;
            }
            if mode == Some("cancel") {
                return Err(Fault::Cancelled);
            }
            let reply = json!({"model":"demo","done":true,"done_reason":"stop",
                "message":{"role":"assistant","content":r#"{"question":"Which?"}"#}});
            Ok(reply.to_string().into_bytes())
        })
    })
}

fn persisted(journal: &Directory, name: &str) -> Result<Value> {
    serde_json::from_reader(std::io::BufReader::new(journal.read(name)?)).map_err(|_| Fault::Damage)
}

fn refuses_restart(scope: &Look, directory: &Directory) -> Result<()> {
    let journal = directory.child("cpu-campaign")?;
    let original = journal.identity();
    let mut before = journal.entries()?;
    let mut restart = Host::default();
    assert!(exercise_mode(scope, &mut restart, directory).is_err());
    assert_eq!((restart.selections, restart.replies), (0, 0));
    assert!(restart.reserved.is_empty());
    let reopened = directory.child("cpu-campaign")?;
    assert_eq!(original, reopened.identity());
    let mut after = reopened.entries()?;
    before.sort();
    after.sort();
    assert_eq!(before, after);
    Ok(())
}

fn completed(directory: &Directory, host: &Host) -> Result<()> {
    assert_eq!((host.selections, host.releases, host.requests), (6, 6, 600));
    let journal = directory.child("cpu-campaign")?;
    let mut runners = std::collections::BTreeSet::new();
    assert!(persisted(&journal, "complete.json")?.is_object());
    for (index, run) in host.attempts.iter().enumerate() {
        let attempt = index + 1;
        let reservation = persisted(&journal, &format!("{attempt}-reserved.json"))?;
        let digest = reservation
            .get("runner_digest")
            .and_then(Value::as_str)
            .ok_or(Fault::Damage)?;
        let generation = u8::try_from(attempt).map_err(|_| Fault::Invalid)?;
        assert_eq!(digest, records::digest(&[generation; 32]));
        assert!(runners.insert(digest.to_owned()));
        assert_eq!(reservation.get("run_id"), run.get("run_id"));
        assert_eq!(reservation.get("environment"), run.get("environment"));
        let settings = run.pointer("/environment/settings").ok_or(Fault::Damage)?;
        assert_eq!(settings.get("use_mmap"), Some(&json!(true)));
        assert_eq!(settings.get("think"), Some(&json!(false)));
        assert_eq!(
            settings.get("peak_method"),
            Some(&json!("dedicated_runner_lifetime_rss"))
        );
        let public = run.to_string();
        assert!(!public.contains("runner_digest") && !public.contains(digest));
        assert_eq!(
            &persisted(&journal, &format!("{attempt}-committed.json"))?,
            run
        );
        assert!(
            journal
                .read(&format!("{attempt}-interrupted.json"))
                .is_err()
        );
        let rows = run
            .get("trace")
            .and_then(Value::as_array)
            .ok_or(Fault::Damage)?;
        assert_eq!(rows.len(), 100);
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(
                &persisted(&journal, &format!("{attempt}-{:03}.json", i + 1))?,
                row
            );
        }
    }
    Ok(())
}

pub(crate) fn exercise(scope: &Look, root: &std::path::Path) -> Result<()> {
    let root = Directory::absolute(root)?;
    for (failure, expected) in [
        ("weight", Fault::Changed),
        ("zero", Fault::Changed),
        ("replaced", Fault::Changed),
        ("gpu", Fault::Restricted),
        ("changed", Fault::Changed),
        ("cancel", Fault::Cancelled),
        ("storage", Fault::Storage),
    ] {
        let mut host = Host {
            failure: Some(failure),
            ..Host::default()
        };
        let directory = root.mkdir(failure)?;
        assert_eq!(
            exercise_mode(scope, &mut host, &directory).err(),
            Some(expected)
        );
        assert_eq!(host.selections, 1);
        assert_eq!(host.releases, 1);
        assert!(host.attempts.is_empty());
        let started = !matches!(failure, "weight" | "zero");
        assert_eq!(host.interrupted, started);
        assert_eq!(host.requests, usize::from(started));
        assert_eq!(host.replies, usize::from(started));
        refuses_restart(scope, &directory)?;
        let journal = directory.child("cpu-campaign")?;
        assert!(journal.read("complete.json").is_err());
        assert!(journal.read("1-committed.json").is_err());
        if started {
            journal.read("1-reserved.json")?;
            journal.read("1-interrupted.json")?;
        }
        if failure == "storage" {
            assert_eq!(
                persisted(&journal, "1-001.json")?.get("id"),
                Some(&json!("v1-001"))
            );
            assert!(journal.read("1-002.json").is_err());
        }
    }
    // No second prompt series, even when the first attempt scored poorly.
    for (failure, expected, selections) in [
        ("reused", Fault::Changed, 2),
        ("target", Fault::Changed, 2),
        ("release", Fault::Storage, 1),
    ] {
        let directory = root.mkdir(failure)?;
        let mut host = Host {
            failure: Some(failure),
            ..Host::default()
        };
        assert_eq!(
            exercise_mode(scope, &mut host, &directory).err(),
            Some(expected)
        );
        assert_eq!((host.selections, host.releases), (selections, selections));
        assert_eq!((host.requests, host.replies, host.rows), (100, 100, 100));
        assert_eq!(host.reserved.len(), 1);
        let journal = directory.child("cpu-campaign")?;
        assert!(journal.read("2-reserved.json").is_err());
        assert!(journal.read("complete.json").is_err());
        refuses_restart(scope, &directory)?;
    }
    let mut host = Host::default();
    let directory = root.mkdir("completed")?;
    let draft = exercise_mode(scope, &mut host, &directory)?;
    assert_eq!(
        (host.attempts.len(), host.rows, host.replies, host.releases),
        (6, 600, 600, 6)
    );
    assert!(!host.interrupted);
    refuses_restart(scope, &directory)?;
    completed(&directory, &host)?;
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
    let root = std::path::PathBuf::from(std::env::var_os("RLQ_CPU_FIXTURE").ok_or(Fault::Missing)?);
    let scope = Look::new(root.join("home"), root.join("drive"), true)?;
    let mut host = Host {
        fixture_manifest: Some(std::env::var("RLQ_CPU_MANIFEST").map_err(|_| Fault::Missing)?),
        ..Host::default()
    };
    let directory = Directory::absolute(&root)?;
    if std::env::var_os("RLQ_CPU_RESTART_CHECK").is_some() {
        refuses_restart(&scope, &directory)?;
        for count in [0, 50, 100] {
            refuses_restart(&scope, &directory.child(&format!("partial-{count}"))?)?;
        }
        return Ok(());
    }
    let draft = collect_cpu_trials(&scope, None, &mut host, &directory)?;
    // Recreate the three durable prefixes a stopped collector can leave.
    let source = directory.child("cpu-campaign")?;
    for count in [0, 50, 100] {
        let prefix = directory
            .mkdir(&format!("partial-{count}"))?
            .mkdir("cpu-campaign")?;
        for i in 0..=count {
            let name = if i == 0 {
                "1-reserved.json".into()
            } else {
                format!("1-{i:03}.json")
            };
            let (_, bytes) = crate::local::helper_evidence::read(&source, &name, 4 << 20)?;
            prefix.put_new(&name, &bytes)?;
        }
    }
    assert_eq!(
        (host.attempts.len(), host.rows, host.replies, host.releases),
        (6, 600, 600, 6)
    );
    assert!(!host.interrupted);
    completed(&directory, &host)?;
    refuses_restart(&scope, &directory)?;
    let evidence = directory.mkdir("evidence")?;
    evidence.put_new("evaluation.json", draft.bytes())?;
    Ok(())
}
