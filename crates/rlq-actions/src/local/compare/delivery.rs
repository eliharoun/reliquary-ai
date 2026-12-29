//! No file paths, report bytes or HTML supplied by a caller.
use super::*;
use rlq_vault::fsx::Stamp;

pub(in crate::local) struct Bundle {
    input: Input,
    data: [(&'static str, Vec<u8>); 2],
}

impl Reports {
    // The blind judging view can be saved while the key remains in memory.
    pub fn plan_view(&self, cx: &mut Context) -> Result<Plan> {
        if cx.caller != "cli" {
            return Err(Fault::Restricted);
        }
        self.view_plan(cx)
    }
    fn view_plan(&self, cx: &mut Context) -> Result<Plan> {
        (self.scope)(cx)?;
        cx.prepare_report(&self.judging, self.blind, &[], &self.scope)
    }

    pub fn plan_locked(self, cx: &mut Context, ranking: &[usize]) -> Result<Plan> {
        if cx.caller != "cli" {
            return Err(Fault::Restricted);
        }
        self.locked_plan(cx, ranking)
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    pub(super) fn native_plan(self, cx: &mut Context, ranking: &[usize]) -> Result<Plan> {
        if !cx.offline_desktop() {
            return Err(Fault::Restricted);
        }
        if ranking.is_empty() {
            self.view_plan(cx)
        } else {
            self.locked_plan(cx, ranking)
        }
    }

    fn locked_plan(self, cx: &mut Context, ranking: &[usize]) -> Result<Plan> {
        if !self.blind {
            return Err(Fault::Invalid);
        }
        let scope = self.scope.clone();
        scope(cx)?;
        let mut locked = self.lock_choices(ranking)?;
        let mut report = locked.get_mut("report").ok_or(Fault::Invalid)?.take();
        report
            .as_object_mut()
            .ok_or(Fault::Invalid)?
            .insert("ranking".into(), json!(ranking));
        cx.prepare_report(&report, false, ranking, &scope)
    }
}

impl Context {
    fn prepare_report(
        &mut self,
        doc: &Value,
        blind: bool,
        ranking: &[usize],
        scope: &ReportScope,
    ) -> Result<Plan> {
        if self.caller != "cli" && !self.offline_desktop() {
            return Err(Fault::Restricted);
        }
        let input = Input::SaveComparison {
            blind,
            ranking: ranking.to_vec(),
        };
        let text = render(doc)?;
        let data = serde_json::to_vec_pretty(doc).map_err(|_| Fault::Invalid)?;
        if text.len().saturating_add(data.len()) > 64 * 1024 * 1024 {
            return Err(Fault::Invalid);
        }
        // Only the host renderer can construct the payload. A parsed plan
        // carries digests, never arbitrary bytes or an executable template.
        self.report = Some(Bundle {
            input: input.clone(),
            data: [("report.json", data), ("report.html", text.into_bytes())],
        });
        let plan = self.plan(input).and_then(|plan| {
            scope(self)?;
            Ok(plan)
        });
        if plan.is_err() {
            self.report = None;
        }
        plan
    }

    pub(in crate::local) fn report_bundle(&self, input: &Input) -> Result<&Bundle> {
        self.report
            .as_ref()
            .filter(|bundle| {
                (self.caller == "cli" || self.offline_desktop()) && &bundle.input == input
            })
            .ok_or(Fault::Restricted)
    }
}
pub(in crate::local) fn name(id: Uuid) -> String {
    format!("comparison-{id}")
}
pub(in crate::local) fn baseline(vault: &Vault, files: &[Selection]) -> Result<String> {
    let root = vault.root.identity();
    digest(&(files, vault.descriptor_digest(), root.device, root.inode))
}
impl Bundle {
    pub(in crate::local) fn review(
        &self,
        local: &Directory,
        id: Uuid,
    ) -> Result<(Vec<Selection>, u64, u64)> {
        local.require_local_write()?;
        if optional(local.child(&name(id)))?.is_some() {
            return Err(Fault::Changed);
        }
        let (unit, _) = local.available()?;
        let mut peak = unit.checked_mul(8).ok_or(Fault::Invalid)?;
        let mut bytes = 0u64;
        let mut files = vec![];
        for (path, data) in &self.data {
            let size = data.len() as u64;
            bytes = bytes.checked_add(size).ok_or(Fault::Invalid)?;
            let cost = size
                .div_ceil(unit)
                .checked_mul(unit)
                .ok_or(Fault::Invalid)?;
            peak = peak.checked_add(cost).ok_or(Fault::Invalid)?;
            files.push(Selection {
                path: path.to_string(),
                size,
                sha256: records::digest(data),
            });
        }
        Ok((files, bytes, peak))
    }

    pub(in crate::local) fn publish(
        &self,
        local: &Directory,
        id: Uuid,
        p: &Plan,
        verify: &dyn Fn() -> Result<()>,
    ) -> Result<()> {
        let (files, bytes, peak) = self.review(local, id)?;
        if (local.identity().device, local.identity().inode) != (p.device, p.directory)
            || files != p.files
            || bytes != p.copy_bytes
            || peak != p.peak_bytes
        {
            return Err(Fault::Changed);
        }
        if peak.saturating_add(2 << 30) > local.available()?.1 {
            return Err(Fault::InsufficientSpace);
        }
        let temporary = format!(".comparison-{id}.partial");
        verify()?;
        let folder = local.mkdir(&temporary)?;
        folder.require_local_write()?;
        let mut stamps = Vec::new();
        for (path, raw) in &self.data {
            verify()?;
            folder.put_new_guarded(path, raw, || {
                verify().map_err(|_| Failure::io(ErrorKind::InvalidData))?;
                folder.require_local_write()
            })?;
            stamps.push(Stamp::read(&folder.read(path)?)?);
        }
        self.finish(local, id, &folder, &stamps, verify)
    }

    fn verify_files(&self, folder: &Directory, stamps: &[Stamp]) -> Result<()> {
        folder.require_local_write()?;
        if stamps.len() != self.data.len()
            || folder.entries()?
                != [
                    ("report.html".to_owned(), false),
                    ("report.json".to_owned(), false),
                ]
        {
            return Err(Fault::Changed);
        }
        for ((path, _), stamp) in self.data.iter().zip(stamps) {
            folder.require_private_data(path)?;
            if Stamp::read(&folder.read(path)?)? != *stamp {
                return Err(Fault::Changed);
            }
        }
        Ok(())
    }

    fn finish(
        &self,
        local: &Directory,
        id: Uuid,
        folder: &Directory,
        stamps: &[Stamp],
        verify: &dyn Fn() -> Result<()>,
    ) -> Result<()> {
        self.verify_files(folder, stamps)?;
        let mut buffer = vec![0; 65536];
        for ((path, raw), stamp) in self.data.iter().zip(stamps) {
            let mut file = folder.read(path)?;
            if Stamp::read(&file)? != *stamp {
                return Err(Fault::Changed);
            }
            for expected in raw.chunks(buffer.len()) {
                let part = buffer.get_mut(..expected.len()).ok_or(Fault::Invalid)?;
                file.read_exact(part).map_err(|_| Fault::Storage)?;
                if part != expected {
                    return Err(Fault::Damage);
                }
            }
            if file.read(&mut buffer).map_err(|_| Fault::Storage)? != 0 {
                return Err(Fault::Damage);
            }
            if Stamp::read(&file)? != *stamp {
                return Err(Fault::Changed);
            }
        }
        local.require_local_write()?;
        self.verify_files(folder, stamps)?;
        verify()?;
        local.promote(
            &format!(".comparison-{id}.partial"),
            folder.identity(),
            local,
            &name(id),
        )?;
        let saved = local.child(&name(id))?;
        if saved.identity() != folder.identity() {
            return Err(Fault::Changed);
        }
        verify()?;
        self.verify_files(&saved, stamps)?;
        receipt::issue(local, id, &saved, stamps, &self.data)?;
        verify()?;
        self.verify_files(&saved, stamps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    #[test]
    fn f28_refuse_unreviewed_report_files() -> Result<()> {
        let root = std::env::temp_dir()
            .canonicalize()
            .map_err(|_| Fault::Storage)?;
        let root = Directory::absolute(&root)?;
        let dir_name = format!("rlq-report-{}", Uuid::now_v7());
        let local = root.mkdir(&dir_name)?;
        let bundle = Bundle {
            input: Input::SaveComparison {
                blind: true,
                ranking: vec![],
            },
            data: [
                ("report.json", vec![1; 65537]),
                ("report.html", vec![2; 77]),
            ],
        };
        for change in [
            "extra",
            "replacement",
            "permissions",
            "content",
            "suffix",
            "revoked",
        ] {
            let id = Uuid::now_v7();
            let temporary = format!(".comparison-{id}.partial");
            let folder = local.mkdir(&temporary)?;
            let mut stamps = vec![];
            for (path, raw) in &bundle.data {
                let mut data = raw.clone();
                if *path == "report.json" {
                    match change {
                        "content" => *data.last_mut().ok_or(Fault::Invalid)? = 4,
                        "suffix" => data.push(3),
                        _ => {}
                    }
                }
                folder.put_new(path, &data)?;
                stamps.push(Stamp::read(&folder.read(path)?)?);
            }
            match change {
                "extra" => folder.put_new("other.html", b"unexpected")?,
                "replacement" => {
                    let path = std::env::temp_dir()
                        .join(&dir_name)
                        .join(&temporary)
                        .join("report.html");
                    std::fs::rename(&path, path.with_extension("old"))
                        .map_err(|_| Fault::Storage)?;
                    folder.put_new("report.html", &[2; 77])?;
                    std::fs::remove_file(path.with_extension("old")).map_err(|_| Fault::Storage)?;
                }
                "permissions" => folder
                    .read("report.html")?
                    .set_permissions(std::fs::Permissions::from_mode(0o644))
                    .map_err(|_| Fault::Storage)?,
                _ => {}
            }
            assert!(
                bundle
                    .finish(&local, id, &folder, &stamps, &|| {
                        if change == "revoked" {
                            Err(Fault::Changed)
                        } else {
                            Ok(())
                        }
                    })
                    .is_err(),
                "{change}"
            );
            assert!(local.child(&name(id)).is_err());
            assert_eq!(local.child(&temporary)?.identity(), folder.identity());
        }
        std::fs::remove_dir_all(std::env::temp_dir().join(dir_name)).map_err(|_| Fault::Storage)?;
        Ok(())
    }
    #[test]
    fn f28_review_publish_lock_and_replay() -> Result<()> {
        let root = std::env::temp_dir()
            .canonicalize()
            .map_err(|_| Fault::Storage)?
            .join(format!("rlq-report-{}", Uuid::now_v7()));
        std::fs::create_dir(&root).map_err(|_| Fault::Storage)?;
        let home = root.join("home");
        let vault = root.join("vault");
        let mut cx = Context::new(home.clone(), vault.clone(), true)?;
        let input = Input::Create {
            name: "test".into(),
        };
        let p = cx.plan(input.clone())?;
        cx.apply(&input, &p, Approval::script(&p), |_| {})?;
        let mut compare = Comparison {
            scope: report_scope(&cx, cx.open()?.generation(&vault)?)?,
            tasks: Tasks::parse(super::super::tests::RAW)?,
            identities: vec!["alpha-model".into(), "beta-model".into()],
            labels: BTreeSet::from(["alpha-model".into(), "beta-model".into()]),
            eligible: 2,
            blind: true,
            repeat: 2,
            verify: Box::new(|_| Ok(())),
            runtime: Box::new(|| Ok("a".repeat(64))),
        };
        let make = || compare.evaluate(&mut super::super::tests::Synthetic::default(), |_| Ok(()));
        let reports = make()?;
        let mut other_profile = Context::new(root.join("other"), vault.clone(), true)?;
        assert!(matches!(
            reports.plan_view(&mut other_profile),
            Err(Fault::Changed)
        ));
        assert!(matches!(
            make()?.plan_locked(&mut other_profile, &[1, 2]),
            Err(Fault::Changed)
        ));
        assert!(other_profile.report.is_none());
        let mut approved = false;
        assert_eq!(
            make()?.judge_locally(
                &other_profile,
                "sample",
                ("invalid", "invalid"),
                &mut super::super::tests::Synthetic::default(),
                |_| {
                    approved = true;
                    Ok(())
                }
            ),
            Err(Fault::Changed)
        );
        assert!(!approved);
        let held = root.join("held-home");
        std::fs::rename(&home, &held).map_err(|_| Fault::Storage)?;
        std::fs::create_dir(&home).map_err(|_| Fault::Storage)?;
        assert!(matches!(reports.plan_view(&mut cx), Err(Fault::Changed)));
        std::fs::remove_dir(&home).map_err(|_| Fault::Storage)?;
        std::fs::rename(&held, &home).map_err(|_| Fault::Storage)?;
        let stale = reports.plan_view(&mut cx)?;
        let old = root.join("former");
        let swap_root = || -> std::io::Result<()> {
            std::fs::rename(&vault, &old)?;
            std::fs::create_dir(&vault)?;
            for item in std::fs::read_dir(&old)? {
                let item = item?;
                std::fs::rename(item.path(), vault.join(item.file_name()))?;
            }
            Ok(())
        };
        swap_root().map_err(|_| Fault::Storage)?;
        assert!(
            cx.apply(&stale.input, &stale, Approval::script(&stale), |_| {})
                .is_err()
        );
        assert!(!home.join(format!("comparison-{}", stale.plan_id)).exists());
        assert!(matches!(reports.plan_view(&mut cx), Err(Fault::Changed)));
        compare.scope = report_scope(&cx, cx.open()?.generation(&vault)?)?;
        let make = || compare.evaluate(&mut super::super::tests::Synthetic::default(), |_| Ok(()));
        let reports = make()?;
        let p = reports.plan_view(&mut cx)?;
        assert_eq!(p.files.len(), 2);
        assert!(!p.execution && !p.network && !p.disclosure);
        assert!(!json!(p).to_string().contains("budget"));
        let path = home.join(format!("comparison-{}", p.plan_id));
        assert!(!path.exists());
        let mut forged = p.clone();
        forged.files.clear();
        forged.plan_hash = forged.digest()?;
        assert!(
            cx.apply(&forged.input, &forged, Approval::script(&forged), |_| {})
                .is_err()
        );
        let other = Context::new(home.clone(), vault, true)?;
        assert!(
            other
                .apply(&p.input, &p, Approval::script(&p), |_| {})
                .is_err()
        );
        symlink(&root, &path).map_err(|_| Fault::Storage)?;
        assert!(
            cx.apply(&p.input, &p, Approval::script(&p), |_| {})
                .is_err()
        );
        assert!(!root.join("report.html").exists());
        std::fs::remove_file(&path).map_err(|_| Fault::Storage)?;
        cx.apply(&p.input, &p, Approval::script(&p), |_| {})?;
        assert!(matches!(
            cx.apply(&p.input, &p, Approval::script(&p), |_| {}),
            Err(Fault::Replay)
        ));
        for name in ["report.html", "report.json"] {
            let file = path.join(name);
            let text = std::fs::read_to_string(&file).map_err(|_| Fault::Storage)?;
            assert!(!text.contains("alpha-model") && !text.contains("runtime_digest"));
            assert_eq!(
                file.metadata()
                    .map_err(|_| Fault::Storage)?
                    .permissions()
                    .mode()
                    & 0o077,
                0
            );
            if name == "report.html" {
                assert!(!text.contains("<script>") && text.contains("default-src 'none'"));
            }
        }
        assert!(make()?.plan_locked(&mut cx, &[1, 1]).is_err());
        let revealed = reports.plan_locked(&mut cx, &[2, 1])?;
        cx.apply(
            &revealed.input,
            &revealed,
            Approval::script(&revealed),
            |_| {},
        )?;
        let output = home.join(format!("comparison-{}", revealed.plan_id));
        let raw = std::fs::read(output.join("report.json")).map_err(|_| Fault::Storage)?;
        let doc: Value = serde_json::from_slice(&raw).map_err(|_| Fault::Invalid)?;
        assert_eq!(doc.get("ranking"), Some(&json!([2, 1])));
        assert_eq!(
            doc.pointer("/models/0/model_digest"),
            Some(&json!("alpha-model"))
        );
        let html =
            std::fs::read_to_string(output.join("report.html")).map_err(|_| Fault::Storage)?;
        assert!(
            html.contains("alpha-model") && html.contains("ranking") && !html.contains("<script>")
        );
        std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)?;
        Ok(())
    }
}
