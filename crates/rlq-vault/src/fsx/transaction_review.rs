//! Read-only journal accumulation. Replay authenticates neither the
//! transaction nor its payload. Callers must check those independently.
use super::{Event, Failure, Phase};
use std::{collections::BTreeSet, io};
use uuid::Uuid;

const INVALID: Failure = Failure::io(io::ErrorKind::InvalidData);

pub(crate) struct TransactionReview<'a> {
    host: Uuid,
    job: Uuid,
    action: &'a str,
    input: Uuid,
    discard: bool,
    order: &'static [Phase],
    seen: BTreeSet<usize>,
    previous: Option<(String, usize)>,
}

impl<'a> TransactionReview<'a> {
    pub(crate) fn new(
        vault: Uuid,
        host: Uuid,
        job: Uuid,
        action: &'a str,
        retained: Option<Uuid>,
    ) -> Self {
        Self {
            host,
            job,
            action,
            input: retained.unwrap_or(vault),
            discard: retained.is_some(),
            order: if retained.is_some() {
                &[Phase::Intent, Phase::Completed]
            } else {
                &[
                    Phase::Intent,
                    Phase::Prepared,
                    Phase::Promoted,
                    Phase::Completed,
                ]
            },
            seen: BTreeSet::new(),
            previous: None,
        }
    }

    pub(crate) fn visit(&mut self, name: &str, e: Event) -> Result<(), Failure> {
        if e.operation != self.job {
            return Ok(());
        }
        let valid_result = match (e.phase, self.discard) {
            (Phase::Completed, true) => matches!(e.result.as_str(), "discarded" | "absent"),
            (Phase::Completed, false) => e.result == "complete",
            _ => e.result == "pending",
        };
        let index = self
            .order
            .iter()
            .position(|p| *p == e.phase)
            .ok_or(INVALID)?;
        // Monthly files preserve append order internally, but a clock rollback
        // can put later phases in an earlier file. Check global gaps at finish.
        if e.host != self.host
            || e.action != self.action
            || e.inputs != [self.input]
            || e.summary != self.action
            || !valid_result
            || e.undo.is_some()
            || e.caller != "cli"
            || self
                .previous
                .as_ref()
                .is_some_and(|(month, prev)| month == name && *prev >= index)
            || !self.seen.insert(index)
        {
            return Err(INVALID);
        }
        self.previous = Some((name.to_owned(), index));
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<Option<Phase>, Failure> {
        if !self.seen.iter().copied().eq(0..self.seen.len()) {
            return Err(INVALID);
        }
        Ok(self.seen.last().and_then(|i| self.order.get(*i)).copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(review: &TransactionReview<'_>, phase: Phase) -> Event {
        Event {
            time: "2026-01-15T00:00:00Z".into(),
            operation: review.job,
            host: review.host,
            phase,
            action: review.action.into(),
            summary: review.action.into(),
            caller: "cli".into(),
            inputs: vec![review.input],
            result: if phase == Phase::Completed {
                "complete"
            } else {
                "pending"
            }
            .into(),
            undo: None,
        }
    }

    #[test]
    fn rollback_across_months_preserves_only_complete_phase_prefixes() -> Result<(), Failure> {
        let publication =
            || TransactionReview::new(Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7(), "save", None);
        let jan = "2026-01.jsonl";
        let feb = "2026-02.jsonl";
        let mut review = publication();
        let mut unrelated = event(&review, Phase::Completed);
        unrelated.operation = Uuid::now_v7();
        review.visit(jan, unrelated)?;
        assert_eq!(review.finish()?, None);

        let mut review = publication();
        review.visit(jan, event(&review, Phase::Promoted))?;
        review.visit(jan, event(&review, Phase::Completed))?;
        for phase in [Phase::Intent, Phase::Prepared] {
            let mut earlier = event(&review, phase);
            earlier.time = "2026-02-01T00:00:00Z".into();
            review.visit(feb, earlier)?;
        }
        assert_eq!(review.finish()?, Some(Phase::Completed));

        let mut bad = publication();
        bad.visit(jan, event(&bad, Phase::Prepared))?;
        assert_eq!(bad.visit(jan, event(&bad, Phase::Intent)), Err(INVALID));
        let mut duplicate = publication();
        duplicate.visit(jan, event(&duplicate, Phase::Intent))?;
        assert_eq!(
            duplicate.visit(feb, event(&duplicate, Phase::Intent)),
            Err(INVALID)
        );
        let mut gap = publication();
        gap.visit(jan, event(&gap, Phase::Intent))?;
        gap.visit(jan, event(&gap, Phase::Promoted))?;
        assert_eq!(gap.finish(), Err(INVALID));
        Ok(())
    }

    #[test]
    fn retained_cleanup_binds_staging_and_accepts_only_discard_outcomes() -> Result<(), Failure> {
        let vault = Uuid::now_v7();
        let retained = Uuid::now_v7();
        let cleanup = || {
            TransactionReview::new(
                vault,
                Uuid::now_v7(),
                Uuid::now_v7(),
                "discard_repair",
                Some(retained),
            )
        };
        let month = "2026-01.jsonl";
        for outcome in ["absent", "discarded"] {
            let mut review = cleanup();
            assert_eq!(review.input, retained);
            review.visit(month, event(&review, Phase::Intent))?;
            let mut finish = event(&review, Phase::Completed);
            finish.result = outcome.into();
            review.visit(month, finish)?;
            assert_eq!(review.finish()?, Some(Phase::Completed));
        }
        let mut review = cleanup();
        for phase in [Phase::Prepared, Phase::Promoted, Phase::Completed] {
            assert_eq!(review.visit(month, event(&review, phase)), Err(INVALID));
        }
        let mut wrong = event(&review, Phase::Intent);
        wrong.inputs = vec![vault];
        assert_eq!(review.visit(month, wrong), Err(INVALID));
        let mut caller = event(&review, Phase::Intent);
        caller.caller = "desktop".into();
        assert_eq!(review.visit(month, caller), Err(INVALID));
        review.visit(month, event(&review, Phase::Intent))?;
        assert_eq!(review.finish()?, Some(Phase::Intent));
        Ok(())
    }
}
