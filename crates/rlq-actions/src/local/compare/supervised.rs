//! The watcher host supplies the approved launcher on a blocking thread.
//! No endpoint, key or measurement can be supplied by a task document.
use super::*;
use rlq_engine::supervision::{ComparisonTurn, Job};
use tokio::runtime::{Handle, Runtime};

impl Comparison {
    /// The launch callback must return a ready watcher job or clean up any
    /// partial start before returning an error. It never receives task text.
    pub fn evaluate_supervised(
        &self,
        launch: impl FnMut(&str) -> Result<Job>,
        approve: impl FnOnce(&Value) -> Result<()>,
    ) -> Result<Reports> {
        self.evaluate(&mut SupervisedRunner::new(launch)?, approve)
    }
}

impl Reports {
    /// A separate approval covers only the local judge and its prompt batch.
    pub fn judge_supervised(
        &mut self,
        cx: &Context,
        model: &str,
        runtime: (&str, &str),
        launch: impl FnMut(&str) -> Result<Job>,
        approve: impl FnOnce(&Value) -> Result<()>,
    ) -> Result<()> {
        self.judge_locally(
            cx,
            model,
            runtime,
            &mut SupervisedRunner::new(launch)?,
            approve,
        )
    }
}

impl From<ComparisonTurn> for Measurement {
    fn from(turn: ComparisonTurn) -> Self {
        Self {
            text: turn.text,
            first_visible_ms: turn.first_visible_ms,
            tokens_per_second: turn.tokens_per_second,
            peak_bytes: turn.peak_bytes,
        }
    }
}

struct SupervisedRunner<F> {
    runtime: Runtime,
    launch: F,
    active: Option<(String, Job)>,
}
impl<F: FnMut(&str) -> Result<Job>> SupervisedRunner<F> {
    fn new(launch: F) -> Result<Self> {
        if Handle::try_current().is_ok() {
            return Err(Fault::Restricted);
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| Fault::Storage)?;
        Ok(Self {
            runtime,
            launch,
            active: None,
        })
    }
}
impl<F: FnMut(&str) -> Result<Job>> Runner for SupervisedRunner<F> {
    fn start(&mut self, content: &str) -> Result<String> {
        if self.active.is_some() || Handle::try_current().is_ok() {
            return Err(Fault::Restricted);
        }
        let job = (self.launch)(content)?;
        let (_, job) = self.active.insert((content.to_owned(), job));
        job.comparison_identity(content)
            .map(str::to_owned)
            .map_err(|_| Fault::Restricted)
    }
    fn generate(&mut self, prompt: &str, settings: &Settings) -> Result<Measurement> {
        if Handle::try_current().is_ok() {
            return Err(Fault::Restricted);
        }
        let (content, job) = self.active.as_mut().ok_or(Fault::Restricted)?;
        // Protocol, identity and isolation failures abort the entire comparison.
        let turn = self
            .runtime
            .block_on(job.comparison_turn(
                content,
                prompt,
                settings.temperature,
                settings.seed,
                settings.max_tokens,
            ))
            .map_err(|_| Fault::Restricted)?;
        Ok(turn.into())
    }
    fn stop(&mut self) -> Result<()> {
        if let Some((_, job)) = &mut self.active {
            job.stop().map_err(|_| Fault::Storage)?;
        }
        self.active = None;
        Ok(())
    }
}

#[test]
fn comparison_preserves_optional_peak_memory() {
    for peak_bytes in [None, Some(6_442_450_944)] {
        let result = Measurement::from(ComparisonTurn {
            text: "fixture".into(),
            first_visible_ms: 7,
            tokens_per_second: 3.5,
            peak_bytes,
        });
        assert_eq!(result.peak_bytes, peak_bytes);
    }
}

#[test]
fn supervised_comparison_requires_approval_and_an_active_job() -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Fault::Storage)?;
    let starts = std::cell::Cell::new(0);
    let launch = |_: &str| {
        starts.set(starts.get() + 1);
        Err(Fault::Restricted)
    };
    let run = Comparison {
        scope: std::sync::Arc::new(|_| Ok(())),
        tasks: Tasks::parse(tests::RAW)?,
        identities: vec!["one".into(), "two".into()],
        labels: BTreeSet::new(),
        eligible: 2,
        blind: true,
        repeat: 1,
        verify: Box::new(|_| Ok(())),
        runtime: Box::new(|| Ok("a".repeat(64))),
    };
    assert_eq!(
        run.evaluate_supervised(launch, |_| Err(Fault::Cancelled))
            .err(),
        Some(Fault::Cancelled)
    );
    assert_eq!(starts.get(), 0);
    assert_eq!(
        run.evaluate_supervised(launch, |_| Ok(())).err(),
        Some(Fault::Restricted)
    );
    assert_eq!(starts.get(), 1);
    let mut runner = SupervisedRunner::new(launch)?;
    assert!(runner.generate("no job", &run.tasks.settings).is_err());
    let _entered = runtime.enter();
    assert!(runner.start("nested").is_err());
    assert_eq!(starts.get(), 1);
    Ok(())
}
