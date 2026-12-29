//! The gallery receives only preview counts, an opaque single-use ID and a
//! saved flag. Consent, model replies and rankings stay on the native side.
use super::*;
use rlq_engine::supervision::GalleryOwner;

struct Source {
    drive: ConnectedVault,
    file: PathBuf,
    ticket: String,
}
impl Source {
    fn check(&self, cx: &Context) -> Result<()> {
        if !cx.offline_desktop() || self.drive.confirm(&cx.home)? != cx.vault {
            return Err(Fault::Changed);
        }
        with_task_file(&self.file, |_, ticket| {
            if ticket != self.ticket {
                return Err(Fault::Changed);
            }
            Ok(())
        })
        .map_err(|_| Fault::Changed)
    }
}

pub struct DesktopComparison {
    cx: Context,
    source: Source,
    prepared: Prepared,
    judge: Option<Selection>,
    key: String,
    version: String,
    id: String,
    started: Instant,
}
impl DesktopComparison {
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        cx: Context,
        drive: &str,
        file: &Path,
        models: &[String],
        repeat: u8,
        blind: bool,
        runtime: Option<(&str, &str)>,
        judge: Option<&str>,
    ) -> Result<(Value, Option<Self>)> {
        if !cx.offline_desktop()
            || !file.is_absolute()
            || models.iter().any(|m| records::id(m).is_err())
        {
            return Err(Fault::Invalid);
        }
        if let Some((key, version)) = runtime {
            Context::validate_runtime_key(key, Some(version))?;
        }
        if judge.is_some() && runtime.is_none() {
            return Err(Fault::Invalid);
        }
        let drive = ConnectedVault::inspect(&history(&cx.home)?, drive)?;
        if drive.path != cx.vault {
            return Err(Fault::Changed);
        }
        let file = host_path(file.into())?;
        let (comparison, inventory, ticket) =
            cx.prepare_comparison(&file, models, repeat, blind, runtime)?;
        let judge_content = judge
            .map(|id| cx.judge_content(&comparison, id))
            .transpose()?;
        let source = Source {
            drive,
            file,
            ticket,
        };
        source.check(&cx)?;
        let mut view = comparison.preview();
        if let Some(found) = inventory {
            view.as_object_mut()
                .ok_or(Fault::Invalid)?
                .insert("inventory_match".into(), json!(found));
        }
        let Some((key, version)) =
            runtime.filter(|_| inventory == Some(true) && comparison.eligible == models.len())
        else {
            return Ok((view, None));
        };
        let prepared = match cx.qualify_batch(comparison, models, (key, version), &|| true) {
            Err(Fault::Unsupported) => return Ok((view, None)),
            other => other?,
        };
        source.check(&cx)?;
        let judge = if let Some(id) = judge {
            let selection = match select(&cx, id, version, key) {
                Err(Fault::Unsupported) => return Ok((view, None)),
                other => other?,
            };
            if Some(&selection.pin.content) != judge_content.as_ref()
                || selection.pin.manifest != (prepared.comparison.runtime)()?
            {
                return Err(Fault::Changed);
            }
            Some(selection)
        } else {
            None
        };
        source.check(&cx)?;
        diagnostic::verify_consent_helper()?;
        let id = Uuid::now_v7().to_string();
        view.as_object_mut()
            .ok_or(Fault::Invalid)?
            .insert("review_id".into(), json!(id));
        Ok((
            view,
            Some(Self {
                cx,
                source,
                prepared,
                judge,
                key: key.into(),
                version: version.into(),
                id,
                started: Instant::now(),
            }),
        ))
    }

    pub fn run(self, drive: &str, review: &str, live: &dyn Fn() -> bool) -> Result<bool> {
        let Self {
            mut cx,
            source,
            prepared,
            judge,
            key,
            version,
            id,
            started,
        } = self;
        if id != review || source.drive.id != drive {
            return Err(Fault::Changed);
        }
        if started.elapsed() >= Duration::from_secs(1800) {
            return Err(Fault::Expired);
        }
        let owner = GalleryOwner::capture().map_err(|_| Fault::Cancelled)?;
        let alive = || live() && owner.live();
        if !alive() {
            return Err(Fault::Cancelled);
        }
        source.check(&cx)?;
        if let Some(selected) = &judge {
            selected.recheck(&cx)?;
        }
        let mut reports =
            cx.execute_batch(prepared, (&key, &version), &alive, Some(drive), |plan| {
                source.check(&cx)?;
                if !diagnostic::ask_comparison(plan, &alive)? {
                    return Err(Fault::Cancelled);
                }
                source.check(&cx)?;
                plan.get("plan_hash")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or(Fault::Invalid)
            })?;
        source.check(&cx)?;
        let mut unavailable = false;
        if let Some(selected) = judge {
            selected.recheck(&cx)?;
            let mut offered = false;
            let decision = reports.execute_judge(
                &cx,
                &selected.pin.id,
                (&key, &version),
                &alive,
                Some((drive, &selected.pin)),
                |plan| {
                    offered = true;
                    source.check(&cx)?;
                    if !diagnostic::ask_comparison_judge(plan, &alive)? {
                        return Ok(None);
                    }
                    source.check(&cx)?;
                    Ok(Some(
                        plan.get("plan_hash")
                            .and_then(Value::as_str)
                            .ok_or(Fault::Invalid)?
                            .to_owned(),
                    ))
                },
            );
            match decision {
                Err(Fault::Unsupported) if !offered => unavailable = true,
                other => {
                    other?;
                }
            }
            source.check(&cx)?;
        }
        let Some(ranking) =
            diagnostic::view_comparison(reports.judging(), reports.blind, unavailable, &alive)?
        else {
            return Ok(false);
        };
        save(
            &mut cx,
            &source,
            reports,
            &ranking,
            &alive,
            diagnostic::ask_comparison_save,
        )
    }
}

fn save(
    cx: &mut Context,
    source: &Source,
    reports: Reports,
    ranking: &[usize],
    live: &dyn Fn() -> bool,
    ask: impl FnOnce(&Value, &dyn Fn() -> bool) -> Result<bool>,
) -> Result<bool> {
    if !live() {
        return Err(Fault::Cancelled);
    }
    source.check(cx)?;
    let plan = reports.native_plan(cx, ranking)?;
    let Input::SaveComparison { blind, ranking } = &plan.input else {
        return Err(Fault::Restricted);
    };
    if plan.vault_id.as_deref() != Some(&source.drive.id) {
        return Err(Fault::Changed);
    }
    let approval = Approval::desktop(&plan)?;
    let view = json!({"plan_hash":plan.plan_hash,"vault_id":plan.vault_id,"created_at":plan.created_at,
        "expires_at":plan.expires_at,"blind":blind,"ranking":ranking,"destination":plan.destination});
    if !ask(&view, live)? {
        return Ok(false);
    }
    let check = || {
        if !live() {
            return Err(Fault::Cancelled);
        }
        source.check(cx)
    };
    check()?;
    cx.apply_guarded(&plan.input, &plan, approval, |_| {}, |_| check(), &|_| {
        Ok(())
    })?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::compare::tests::{RAW, Synthetic};

    #[test]
    fn private_desktop_delivery_needs_a_second_live_decision() -> Result<()> {
        let base = std::env::temp_dir()
            .canonicalize()
            .map_err(|_| Fault::Storage)?;
        let name = Uuid::now_v7().to_string();
        let dir = Directory::absolute(&base)?.mkdir(&name)?;
        let root = base.join(name);
        let home = root.join("profile");
        let vault = root.join("vault");
        let cli = Context::new(home.clone(), vault.clone(), true)?;
        let create = cli.plan(Input::Create {
            name: "Test".into(),
        })?;
        cli.apply(&create.input, &create, Approval::script(&create), |_| {})?;
        let id = cli.open()?.id.to_string();
        let drive = ConnectedVault::inspect(&history(&home)?, &id)?;
        let file = root.join("tasks.yaml");
        dir.put_new("tasks.yaml", RAW.as_bytes())?;
        let ticket = with_task_file(&file, |_, ticket| Ok(ticket))?;
        let source = Source {
            drive,
            file,
            ticket,
        };
        let mut cx = Context::desktop(home.clone(), vault.clone())?;
        let make = || {
            Comparison {
                scope: report_scope(&cli, cli.open()?.generation(&vault)?)?,
                tasks: Tasks::parse(RAW)?,
                identities: vec!["alpha-model".into(), "beta-model".into()],
                labels: BTreeSet::new(),
                eligible: 2,
                blind: true,
                repeat: 1,
                verify: Box::new(|_| Ok(())),
                runtime: Box::new(|| Ok("a".repeat(64))),
            }
            .evaluate(&mut Synthetic::default(), |_| Ok(()))
        };
        assert!(matches!(make()?.plan_view(&mut cx), Err(Fault::Restricted)));
        assert!(matches!(
            make()?.plan_locked(&mut cx, &[1, 2]),
            Err(Fault::Restricted)
        ));
        assert!(
            save(
                &mut cx,
                &source,
                make()?,
                &[2, 2],
                &|| true,
                |_, _| panic!()
            )
            .is_err()
        );
        let before = Directory::absolute(&home)?.entries()?;
        assert!(!save(
            &mut cx,
            &source,
            make()?,
            &[],
            &|| true,
            |view, _| {
                assert_eq!(view.get("blind"), Some(&json!(true)));
                assert!(!view.to_string().contains("budget"));
                Ok(false)
            }
        )?);
        assert_eq!(Directory::absolute(&home)?.entries()?, before);
        let alive = std::cell::Cell::new(true);
        assert!(matches!(
            save(&mut cx, &source, make()?, &[], &|| alive.get(), |_, _| {
                alive.set(false);
                Ok(true)
            }),
            Err(Fault::Cancelled)
        ));
        assert_eq!(Directory::absolute(&home)?.entries()?, before);
        let mut destination = None;
        assert!(save(
            &mut cx,
            &source,
            make()?,
            &[2, 1],
            &|| true,
            |view, _| {
                assert_eq!(view.get("blind"), Some(&json!(false)));
                assert_eq!(view.get("ranking"), Some(&json!([2, 1])));
                destination = view
                    .get("destination")
                    .and_then(Value::as_str)
                    .and_then(|v| v.strip_prefix("RELIQUARY_HOME/"))
                    .map(str::to_owned);
                Ok(true)
            }
        )?);
        let folder = Directory::absolute(&home)?.child(&destination.ok_or(Fault::Invalid)?)?;
        let doc: Value =
            serde_json::from_reader(folder.read("report.json")?).map_err(|_| Fault::Invalid)?;
        assert_eq!(doc.get("ranking"), Some(&json!([2, 1])));
        folder.read("report.html")?;
        std::fs::rename(&source.file, root.join("old")).map_err(|_| Fault::Storage)?;
        dir.put_new("tasks.yaml", RAW.as_bytes())?;
        assert!(matches!(source.check(&cx), Err(Fault::Changed)));
        dir.verify()?;
        std::fs::remove_dir_all(&root).map_err(|_| Fault::Storage)?;
        Ok(())
    }
}
