//! Inert GGUF fixtures with a synthetic runner. No inference.
use super::*;
use std::{fs, process::Command};

#[derive(Default)]
struct Probe {
    starts: usize,
    calls: usize,
    stops: usize,
    revoke: Option<PathBuf>,
    deny: bool,
}

impl Runner for Probe {
    fn start(&mut self, _: &str) -> Result<String> {
        self.starts += 1;
        Ok("a".repeat(64))
    }
    fn generate(&mut self, _: &str, _: &Settings) -> Result<Measurement> {
        self.calls += 1;
        if let Some(pin) = self.revoke.take() {
            fs::rename(&pin, pin.with_extension("revoked"))
                .map_err(|_| Fault::Storage)
                .map_err(|_| Fault::Storage)?;
        }
        if self.deny {
            return Err(Fault::Restricted);
        }
        Ok(Measurement {
            text: "fixture".into(),
            first_visible_ms: 2,
            tokens_per_second: 1.0,
            peak_bytes: None,
        })
    }
    fn stop(&mut self) -> Result<()> {
        self.stops += 1;
        Ok(())
    }
}

#[test]
fn comparison_stops_on_permission_failure() -> Result<()> {
    let run = Comparison {
        tasks: Tasks::parse(tests::RAW)?,
        identities: vec!["alpha".into(), "beta".into()],
        labels: BTreeSet::new(),
        eligible: 2,
        blind: false,
        repeat: 2,
        verify: Box::new(|_| Ok(())),
    };
    let mut probe = Probe {
        deny: true,
        ..Probe::default()
    };
    assert!(matches!(run.evaluate(&mut probe), Err(Fault::Restricted)));
    assert_eq!((probe.starts, probe.calls, probe.stops), (1, 1, 1));
    Ok(())
}

#[test]
#[ignore = "requires rebuilt fixture CLI and private TLS loopback"]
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
print(fixture.trial(Path(sys.argv[1]),pair=True))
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
    let home = root.join("state");
    let cx = Context::new(home.clone(), root.join("vault"), true)?;
    let pin = home.join(format!(
        "{}-{}.pin",
        cx.open()?.id,
        records::id(model.trim()).map_err(|_| Fault::Invalid)?
    ));
    let tasks = root.join("tasks.yaml");
    fs::write(&tasks, tests::RAW).map_err(|_| Fault::Storage)?;
    let prepare = || cx.comparison(&tasks, &["sample".into(), "small".into()], 2, false);
    let run = prepare()?;
    let mut probe = Probe::default();
    run.evaluate(&mut probe)?;
    assert_eq!((probe.starts, probe.calls, probe.stops), (2, 8, 2));
    let mut revoked = Probe {
        revoke: Some(pin.clone()),
        ..Probe::default()
    };
    assert!(matches!(run.evaluate(&mut revoked), Err(Fault::Changed)));
    assert_eq!((revoked.starts, revoked.calls, revoked.stops), (1, 1, 1));
    let mut blocked = Probe::default();
    assert!(matches!(run.evaluate(&mut blocked), Err(Fault::Changed)));
    assert_eq!(blocked.starts, 0);
    fs::rename(pin.with_extension("revoked"), pin).map_err(|_| Fault::Storage)?;
    let stale = prepare()?;
    drop(
        cx.open()?
            .writer(Directory::absolute(&home)?.local_id(false)?)?,
    );
    assert!(matches!(stale.evaluate(&mut blocked), Err(Fault::Changed)));
    assert_eq!(blocked.starts, 0);
    fs::remove_dir_all(root).map_err(|_| Fault::Storage)?;
    Ok(())
}
