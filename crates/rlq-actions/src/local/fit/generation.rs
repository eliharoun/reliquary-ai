//! Signed history ranks otherwise eligible releases. It cannot validate bytes,
//! override a pin, authorize launch or satisfy a capability or isolation check.
use super::*;
use rlq_engine::release::Candidate as Runtime;

#[derive(Default)]
pub(super) struct Reviews(BTreeMap<Option<String>, Option<Runtime>>);
impl Reviews {
    pub(super) fn choose(
        &mut self,
        ctx: &Context,
        v: &Vault,
        key: &str,
        pin: Option<&str>,
        row: &RunCheck,
    ) -> Result<Option<Runtime>> {
        let mut lookup = |tag: Option<&str>| -> Result<Option<Runtime>> {
            let id = tag.map(str::to_owned);
            if let Some(found) = self.0.get(&id) {
                return Ok(found.clone());
            }
            let found = ctx.native_candidate(v, key, tag)?;
            self.0.insert(id, found.clone());
            Ok(found)
        };
        let Some((target, _)) = rlq_fit::native_runtime() else {
            return Ok(None);
        };
        let id = records::id(&row.model_id).map_err(|_| Fault::Damage)?;
        let local = ctx.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let inputs = row.inputs.as_ref().ok_or(Fault::Damage)?;
        let history = disk::generations(v, &local, id)?;
        if history.is_empty() {
            return lookup(pin);
        }
        let host = Hardware::detect().map_err(|_| Fault::Unsupported)?;
        let memory = (host.total_bytes >> 30).checked_ilog2().map(|e| 1u64 << e);
        let backend = target.rsplit('-').next().ok_or(Fault::Unsupported)?;
        let signer = records::digest(
            records::public(key)
                .map_err(|_| Fault::UnknownIdentity)?
                .as_bytes(),
        );
        let mut valid = Vec::new();
        for item in history {
            let Ok(date) = item.date.parse::<jiff::Timestamp>() else {
                continue;
            };
            if item.context == inputs.context
                && item.template_sha256 == inputs.template_sha256
                && item.inputs_sha256 == inputs.inputs_sha256
                && item.signer == signer
                && item.backend == backend
                && item.target == target
                && memory == Some(item.memory_class_gib)
                && rlq_engine::release::stable_tag(&item.version)
                && pin.is_none_or(|p| p == item.version)
            {
                valid.push((date, item));
            }
        }
        valid.sort_by_key(|(date, _)| std::cmp::Reverse(*date));
        for (_, item) in valid {
            if let Some(mut found) = lookup(Some(&item.version))?
                && found.target == item.target
                && found.signer == item.signer
                && found.manifest_sha256 == item.manifest_sha256
                && found.source_manifest_sha256 == item.source_manifest_sha256
                && found.server_sha256 == item.server_sha256
            {
                found.generated_text = true;
                found.previous_generation = Some(rlq_engine::release::PreviousGeneration {
                    date: item.date,
                    visible_tokens: item.visible_tokens,
                    measured_millitokens_per_second: item.measured_millitokens_per_second,
                    chat_passed: item.chat_passed,
                });
                found.pinned = pin.is_some();
                return Ok(Some(found));
            }
        }
        lookup(pin)
    }
}

impl Reviews {
    pub(super) fn recheck(
        &self,
        ctx: &Context,
        v: &Vault,
        key: &str,
        rows: &mut [RunCheck],
    ) -> Result<()> {
        self.recheck_with(rows, |tag| ctx.native_candidate(v, key, tag))
    }

    fn recheck_with(
        &self,
        rows: &mut [RunCheck],
        mut lookup: impl FnMut(Option<&str>) -> Result<Option<Runtime>>,
    ) -> Result<()> {
        let mut verified = BTreeMap::new();
        for row in rows {
            let Some(runtime) = &row.runtime else {
                continue;
            };
            // A historical preference used an exact version lookup even when
            // the displayed row correctly reports no explicit user pin. Keep
            // that separate from a latest-version lookup of the same release.
            let tag = (runtime.pinned || runtime.generated_text).then(|| runtime.version.clone());
            let valid = match verified.entry(tag) {
                std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let prior = self.0.get(entry.key()).and_then(Option::as_ref);
                    let same = match prior {
                        // Compare all fields of the original undressed candidate,
                        // including the private cache and space observations.
                        Some(original) => match lookup(entry.key().as_deref()) {
                            Ok(Some(current)) => digest(original)? == digest(&current)?,
                            Ok(None)
                            | Err(Fault::Changed | Fault::Damage | Fault::UnknownIdentity) => false,
                            Err(error) => return Err(error),
                        },
                        None => false,
                    };
                    *entry.insert(same)
                }
            };
            if !valid {
                row.status = RunStatus::RuntimeVerificationFailed;
                row.runtime = None;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use rlq_engine::release::{PreviousGeneration, Qualification};

    pub(in crate::local::fit) fn runtime() -> Runtime {
        Runtime {
            qualification: Qualification::Unqualified,
            capabilities: Default::default(),
            server_sha256: "1".repeat(64),
            library_count: 2,
            required_library_count: 1,
            code_bytes: 800,
            session_peak_bytes: 4096,
            local_space_sufficient: true,
            version: "v1.2.3".into(),
            commit: "a".repeat(40),
            target: "macos-arm64-metal".into(),
            minimum_os: "15".into(),
            signer: "2".repeat(64),
            manifest_sha256: "3".repeat(64),
            source_manifest_sha256: "4".repeat(64),
            pinned: false,
            generated_text: false,
            previous_generation: None,
            cache_verified: true,
            cache_copy_bytes: 0,
            cache_peak_bytes: 0,
            cache_space_sufficient: true,
            loader_verified: false,
            launch_authorized: false,
        }
    }

    fn row(candidate: Runtime) -> RunCheck {
        RunCheck {
            runtime: Some(candidate),
            status: RunStatus::RuntimeChecksPending,
            ..RunCheck::failed(Uuid::now_v7().to_string())
        }
    }

    #[test]
    fn drill_rechecks_raw_selected_lookups_once_without_fallback() -> Result<()> {
        let latest = runtime();
        let exact = Runtime {
            pinned: true,
            ..latest.clone()
        };
        let historical = Runtime {
            generated_text: true,
            previous_generation: Some(PreviousGeneration {
                date: "2026-01-01T00:00:00Z".into(),
                visible_tokens: 5,
                measured_millitokens_per_second: 1000,
                chat_passed: Some(true),
            }),
            ..latest.clone()
        };
        let reviews = Reviews(BTreeMap::from([
            (None, Some(latest.clone())),
            (Some(exact.version.clone()), Some(exact.clone())),
            (Some("v0.0.1".into()), None),
        ]));
        let mut rows = [
            row(historical.clone()),
            row(historical),
            row(latest.clone()),
        ];
        let mut calls = Vec::new();
        reviews.recheck_with(&mut rows, |tag| {
            calls.push(tag.map(str::to_owned));
            Ok(Some(if tag.is_some() {
                exact.clone()
            } else {
                latest.clone()
            }))
        })?;
        assert_eq!(calls, [Some(exact.version.clone()), None]);
        let [first, second, _] = &rows;
        for item in [first, second] {
            assert!(
                item.runtime.as_ref().is_some_and(|r| r.generated_text
                    && !r.pinned
                    && r.previous_generation.is_some())
            );
        }
        calls.clear();
        reviews.recheck_with(&mut rows, |tag| {
            calls.push(tag.map(str::to_owned));
            Ok(Some(if tag.is_some() {
                Runtime {
                    cache_verified: false,
                    ..exact.clone()
                }
            } else {
                latest.clone()
            }))
        })?;
        assert_eq!(calls, [Some(exact.version), None]);
        let [first, second, other] = &rows;
        for item in [first, second] {
            assert!(
                item.runtime.is_none()
                    && matches!(item.status, RunStatus::RuntimeVerificationFailed)
            );
        }
        assert!(other.runtime.is_some() && matches!(other.status, RunStatus::RuntimeChecksPending));
        Ok(())
    }

    #[test]
    fn drill_refuses_lost_or_replaced_auto_selection() -> Result<()> {
        let original = runtime();
        let reviews = Reviews(BTreeMap::from([(None, Some(original.clone()))]));
        for result in [
            Ok(None),
            Err(Fault::Damage),
            Err(Fault::UnknownIdentity),
            Err(Fault::Changed),
            Ok(Some(Runtime {
                version: "v1.2.4".into(),
                ..original.clone()
            })),
        ] {
            let mut rows = [
                row(original.clone()),
                RunCheck::failed(Uuid::now_v7().to_string()),
            ];
            reviews.recheck_with(&mut rows, |tag| {
                assert!(tag.is_none());
                result.clone()
            })?;
            let [selected, untouched] = rows;
            assert!(
                selected.runtime.is_none()
                    && matches!(selected.status, RunStatus::RuntimeVerificationFailed)
            );
            assert!(matches!(untouched.status, RunStatus::FailedVerification));
        }
        Ok(())
    }
}
