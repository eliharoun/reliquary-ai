//! Inert GGUF fixtures with a synthetic runner. No inference.
use super::*;
use std::{
    fs,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default)]
struct Probe {
    starts: usize,
    calls: usize,
    stops: usize,
    revoke: Option<PathBuf>,
    deny: bool,
    revoke_on_reply: Option<Arc<AtomicBool>>,
    fail_start: bool,
    fail_stop: bool,
    manifest: Option<String>,
    verdict: Option<String>,
}

impl Runner for Probe {
    fn start(&mut self, _: &str) -> Result<String> {
        self.starts += 1;
        if self.fail_start {
            return Err(Fault::Offline);
        }
        Ok(self.manifest.clone().unwrap_or_else(|| "a".repeat(64)))
    }
    fn generate(&mut self, prompt: &str, _: &Settings) -> Result<Measurement> {
        if self.verdict.is_some() {
            assert!(prompt.contains("responses"));
            for hidden in [
                "first-model",
                "second-model",
                "runtime_digest",
                "first_visible_ms",
                "peak_bytes",
                "6442450944",
                "8388608",
                "tokens_per_second",
            ] {
                assert!(!prompt.contains(hidden));
            }
        }
        self.calls += 1;
        if let Some(flag) = &self.revoke_on_reply {
            flag.store(true, Ordering::SeqCst);
        }
        if let Some(pin) = self.revoke.take() {
            fs::rename(&pin, pin.with_extension("revoked")).map_err(|_| Fault::Storage)?;
        }
        if self.deny {
            return Err(Fault::Restricted);
        }
        Ok(Measurement {
            text: self.verdict.clone().unwrap_or_else(|| "fixture".into()),
            first_visible_ms: 2,
            tokens_per_second: 1.0,
            peak_bytes: Some(6_442_450_944),
        })
    }
    fn stop(&mut self) -> Result<()> {
        self.stops += 1;
        if self.fail_stop {
            return Err(Fault::Storage);
        }
        Ok(())
    }
}

#[test]
fn comparison_consent_precedes_any_start() -> Result<()> {
    let revoked = Arc::new(AtomicBool::new(false));
    let state = revoked.clone();
    let run = Comparison {
        scope: Arc::new(|_| Ok(())),
        tasks: Tasks::parse(tests::RAW)?,
        identities: vec!["beta".into(), "alpha".into()],
        labels: BTreeSet::new(),
        eligible: 2,
        blind: true,
        repeat: 2,
        verify: Box::new(move |id| {
            if id == "alpha" && state.load(Ordering::SeqCst) {
                return Err(Fault::Changed);
            }
            Ok(())
        }),
        runtime: Box::new(|| Ok("a".repeat(64))),
    };
    let mut probe = Probe::default();
    let denied = run.evaluate(&mut probe, |review| {
        assert_eq!(review.get("generations"), Some(&json!(8)));
        assert_eq!(review.get("max_output_tokens"), Some(&json!(6400)));
        assert_eq!(review.get("model_digests"), Some(&json!(["alpha", "beta"])));
        assert_eq!(review.get("network"), Some(&json!(false)));
        assert!(!review.to_string().contains("budget"));
        Err(Fault::Cancelled)
    });
    assert_eq!(denied.err(), Some(Fault::Cancelled));
    let now = Timestamp::now().as_second();
    for created in [now - 1800, now + 3600] {
        let refused = run.evaluate_checked(&mut probe, &"a".repeat(64), created, |_| Ok(()));
        assert_eq!(refused.err(), Some(Fault::Expired));
    }
    let drift = run.evaluate_checked(&mut probe, &"b".repeat(64), now, |_| Ok(()));
    assert_eq!(drift.err(), Some(Fault::Changed));
    let changed = run.evaluate(&mut probe, |_| {
        revoked.store(true, Ordering::SeqCst);
        Ok(())
    });
    assert_eq!(changed.err(), Some(Fault::Changed));
    assert_eq!((probe.starts, probe.calls, probe.stops), (0, 0, 0));
    Ok(())
}

#[test]
fn comparison_stops_on_permission_failure() -> Result<()> {
    let run = Comparison {
        scope: std::sync::Arc::new(|_| Ok(())),
        tasks: Tasks::parse(tests::RAW)?,
        identities: vec!["alpha".into(), "beta".into()],
        labels: BTreeSet::new(),
        eligible: 2,
        blind: false,
        repeat: 2,
        verify: Box::new(|_| Ok(())),
        runtime: Box::new(|| Ok("a".repeat(64))),
    };
    let mut wrong = Probe {
        manifest: Some("b".repeat(64)),
        ..Probe::default()
    };
    assert!(matches!(
        run.evaluate(&mut wrong, |_| Ok(())),
        Err(Fault::Changed)
    ));
    assert_eq!((wrong.starts, wrong.calls, wrong.stops), (1, 0, 1));
    let mut probe = Probe {
        deny: true,
        ..Probe::default()
    };
    assert!(matches!(
        run.evaluate(&mut probe, |_| Ok(())),
        Err(Fault::Restricted)
    ));
    assert_eq!((probe.starts, probe.calls, probe.stops), (1, 1, 1));
    for fail_stop in [false, true] {
        let mut probe = Probe {
            fail_start: true,
            fail_stop,
            ..Probe::default()
        };
        let expected = if fail_stop {
            Fault::Storage
        } else {
            Fault::Offline
        };
        assert_eq!(run.evaluate(&mut probe, |_| Ok(())).err(), Some(expected));
        assert_eq!((probe.starts, probe.calls, probe.stops), (1, 0, 1));
    }
    Ok(())
}

#[test]
fn revoked_reply_never_reaches_judge() -> Result<()> {
    let revoked = Arc::new(AtomicBool::new(false));
    let observed = revoked.clone();
    let run = Comparison {
        scope: std::sync::Arc::new(|_| Ok(())),
        tasks: Tasks::parse(tests::RAW)?,
        identities: vec!["judge".into()],
        labels: BTreeSet::new(),
        eligible: 1,
        blind: false,
        repeat: 1,
        verify: Box::new(move |_| {
            if observed.load(Ordering::SeqCst) {
                Err(Fault::Changed)
            } else {
                Ok(())
            }
        }),
        runtime: Box::new(|| Ok("a".repeat(64))),
    };
    let mut probe = Probe {
        revoke_on_reply: Some(revoked),
        ..Probe::default()
    };
    let mut processed = 0;
    let result = run.evaluate_checked(
        &mut probe,
        &"a".repeat(64),
        Timestamp::now().as_second(),
        |_| {
            processed += 1;
            Ok(())
        },
    );
    assert_eq!(result.err(), Some(Fault::Changed));
    assert_eq!(
        (probe.starts, probe.calls, probe.stops, processed),
        (1, 1, 1, 0)
    );
    Ok(())
}

#[test]
#[ignore = "requires Apple silicon or Ubuntu x64/arm64, rebuilt fixture CLI and private TLS loopback"]
fn comparison_sealed_handoff() -> Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?
        .join(Uuid::now_v7().to_string());
    fs::create_dir(&root).map_err(|_| Fault::Storage)?;
    let result = Command::new("python3")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args([
            "-B",
            "-c",
            r#"
import sys
from pathlib import Path
sys.path.insert(0,"tests")
import provider_review as fixture
fixture.SMALL={"small-Q4_K_M.gguf":fixture.gguf(layers=3)}
print(*fixture.trial(Path(sys.argv[1]),pair=True))
"#,
        ])
        .arg(&root)
        .output()
        .map_err(|_| Fault::Storage)?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let model = String::from_utf8(result.stdout).map_err(|_| Fault::Invalid)?;
    let (model, key) = model.trim().split_once(' ').ok_or(Fault::Invalid)?;
    let home = root.join("state");
    let cx = Context::new(home.clone(), root.join("vault"), true)?;
    let pin = home.join(format!(
        "{}-{}.pin",
        cx.open()?.id,
        records::id(model.trim()).map_err(|_| Fault::Invalid)?
    ));
    let tasks = root.join("tasks.yaml");
    fs::write(&tasks, tests::RAW).map_err(|_| Fault::Storage)?;
    let models = ["sample".into(), "small".into()];
    let mut desktop = Context::desktop(home.clone(), root.join("vault"))?;
    let pin_review = (key, "v1.10.0");
    let view = desktop.comparison_preview(&tasks, &models, 2, true, Some(pin_review))?;
    assert_eq!(view.get("inventory_match"), Some(&json!(true)));
    assert_eq!(view.get("execution"), Some(&json!(false)));
    assert_eq!(view.get("runtime_verified"), Some(&json!(false)));
    assert!(matches!(
        desktop.comparison(&tasks, &models, 2, true, pin_review),
        Err(Fault::Invalid)
    ));
    desktop.offline = false;
    assert_eq!(
        desktop.comparison_preview(&tasks, &models, 2, true, Some(pin_review)),
        Err(Fault::Invalid)
    );
    let prepare = || cx.comparison(&tasks, &models, 2, false, (key, "v1.10.0"));
    assert!(matches!(
        cx.comparison(&tasks, &models, 2, false, (key, "v1.11.0")),
        Err(Fault::Unsupported)
    ));
    let target = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "macos-arm64-metal",
        ("linux", "aarch64") => "linux-arm64-cpu",
        ("linux", "x86_64") => "linux-x64-cpu",
        _ => return Err(Fault::Unsupported),
    };
    let manifest = root
        .join("vault/engines/llama.cpp/v1.10.0")
        .join(target)
        .join("engine.json");
    let digest = records::digest(&fs::read(&manifest).map_err(|_| Fault::Storage)?);
    let matching = || Probe {
        manifest: Some(digest.clone()),
        ..Probe::default()
    };
    #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
    assert!(matches!(
        cx.run_comparison(
            &tasks,
            &models,
            2,
            true,
            pin_review,
            Some(model),
            &|| true,
            |_| panic!()
        ),
        Err(Fault::Invalid)
    ));
    let run = prepare()?;
    let mut probe = matching();
    let mut original = run.evaluate(&mut probe, |_| Ok(()))?;
    assert_eq!(
        original
            .judging()
            .pointer("/models/0/tasks/0/runs/0/peak_bytes"),
        Some(&json!(6_442_450_944_u64))
    );
    assert_eq!(
        original.judge_locally(&cx, "sample", (key, "v1.10.0"), &mut probe, |_| Ok(())),
        Err(Fault::Restricted)
    );
    assert_eq!((probe.starts, probe.calls, probe.stops), (2, 8, 2));
    let mut judge = Probe {
        verdict: Some("[2,1]".into()),
        ..matching()
    };
    let mut reports = Comparison {
        scope: std::sync::Arc::new(|_| Ok(())),
        tasks: Tasks::parse(tests::RAW)?,
        identities: vec!["first-model".into(), "second-model".into()],
        labels: BTreeSet::new(),
        eligible: 2,
        blind: true,
        repeat: 2,
        verify: Box::new(|_| Ok(())),
        runtime: Box::new(|| Ok("a".repeat(64))),
    }
    .evaluate(&mut tests::Synthetic::default(), |_| Ok(()))?;
    let engine = (key, "v1.10.0");
    let unchanged = reports.judging().clone();
    let prepared = reports.prepare_judge(&cx, model, engine)?;
    assert!(!reports.evaluate_judge(&cx, &prepared, &mut judge, |view| {
        assert_eq!(view.get("purpose"), Some(&json!("ai_judging")));
        assert_eq!(view.get("includes_responses"), Some(&json!(true)));
        assert!(!view.to_string().contains("budget"));
        Ok(false)
    })?);
    assert_eq!(reports.judging(), &unchanged);
    assert_eq!((judge.starts, judge.calls, judge.stops), (0, 0, 0));
    #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
    {
        assert_eq!(
            original.run_judge(&cx, model, engine, &|| true, |_| panic!()),
            Err(Fault::Restricted)
        );
        assert_eq!(
            reports.run_judge(&cx, model, engine, &|| true, |_| panic!()),
            Err(Fault::Unsupported)
        );
        assert_eq!(
            reports.run_judge(&desktop, model, engine, &|| true, |_| panic!()),
            Err(Fault::Invalid)
        );
        assert_eq!(
            reports.run_judge(&cx, model, engine, &|| false, |_| panic!()),
            Err(Fault::Cancelled)
        );
        assert_eq!(reports.judging(), &unchanged);
    }
    assert_eq!(
        reports.judge_locally(&cx, "sample", engine, &mut judge, |review| {
            assert_eq!(review.get("task_count"), Some(&json!(2)));
            assert!(!review.to_string().contains("budget"));
            Err(Fault::Cancelled)
        }),
        Err(Fault::Cancelled)
    );
    assert_eq!(judge.starts, 0);
    #[cfg(all(feature = "https", any(target_os = "linux", target_os = "macos")))]
    {
        let mut launches = 0;
        assert_eq!(
            reports.judge_supervised(
                &cx,
                "sample",
                engine,
                |_| {
                    launches += 1;
                    Err(Fault::Restricted)
                },
                |review| {
                    assert_eq!(review.get("purpose"), Some(&json!("ai_judging")));
                    assert_eq!(review.get("network"), Some(&json!(false)));
                    Err(Fault::Cancelled)
                }
            ),
            Err(Fault::Cancelled)
        );
        assert_eq!(launches, 0);
    }
    let mut bad = Probe {
        verdict: Some("[1,1]".into()),
        ..matching()
    };
    assert_eq!(
        reports.judge_locally(&cx, "sample", engine, &mut bad, |_| Ok(())),
        Err(Fault::Invalid)
    );
    assert_eq!((bad.calls, bad.stops), (1, 1));
    assert!(reports.judging().get("ai_judging").is_none());
    reports.judge_locally(&cx, "sample", engine, &mut judge, |_| Ok(()))?;
    assert_eq!((judge.starts, judge.calls, judge.stops), (1, 2, 1));
    assert_eq!(
        reports.judging().pointer("/ai_judging/rankings"),
        Some(&json!([[2, 1], [2, 1]]))
    );
    assert!(!reports.html().contains(&digest));
    assert!(reports.html().contains("AI judge"));
    assert!(!reports.html().contains("6442450944"));
    assert!(!reports.html().contains("8388608"));
    assert_eq!(
        reports.judge_locally(&cx, "sample", engine, &mut judge, |_| Ok(())),
        Err(Fault::Replay)
    );
    let locked = reports.lock_choices(&[1, 2])?;
    assert_eq!(locked.get("ranking"), Some(&json!([1, 2])));
    assert_eq!(
        locked.pointer("/report/models/0/tasks/0/runs/0/peak_bytes"),
        Some(&json!(8388608))
    );
    assert_eq!(
        locked.pointer("/report/ai_judging/runtime_digest"),
        Some(&json!(digest))
    );
    let mut revoked = Probe {
        revoke: Some(pin.clone()),
        ..matching()
    };
    assert!(matches!(
        run.evaluate(&mut revoked, |_| Ok(())),
        Err(Fault::Changed)
    ));
    assert_eq!((revoked.starts, revoked.calls, revoked.stops), (1, 1, 1));
    let mut blocked = Probe::default();
    assert!(matches!(
        run.evaluate(&mut blocked, |_| Ok(())),
        Err(Fault::Changed)
    ));
    assert_eq!(blocked.starts, 0);
    fs::rename(pin.with_extension("revoked"), pin).map_err(|_| Fault::Storage)?;
    let mut removed = Probe {
        revoke: Some(manifest.clone()),
        ..matching()
    };
    let reviewed = prepare()?;
    assert!(reviewed.evaluate(&mut removed, |_| Ok(())).is_err());
    assert_eq!((removed.starts, removed.calls, removed.stops), (1, 1, 1));
    assert!(reviewed.evaluate(&mut blocked, |_| Ok(())).is_err());
    assert_eq!(blocked.starts, 0);
    fs::rename(manifest.with_extension("revoked"), manifest).map_err(|_| Fault::Storage)?;
    let stale = prepare()?;
    drop(
        cx.open()?
            .writer(Directory::absolute(&home)?.local_id(false)?)?,
    );
    assert!(matches!(
        stale.evaluate(&mut blocked, |_| Ok(())),
        Err(Fault::Changed)
    ));
    assert_eq!(blocked.starts, 0);
    fs::remove_dir_all(root).map_err(|_| Fault::Storage)?;
    Ok(())
}
