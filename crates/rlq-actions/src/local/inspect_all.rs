//! One read-only report for all live models in the selected vault.
use super::*;
use crate::InspectionReport;
use rlq_vault::fsx::Stamp;

#[derive(PartialEq, Eq)]
struct Selected {
    model: Model,
    pin: Option<Stamp>,
    files: disk::InspectionSnapshot,
}

pub(super) fn stamp(local: Option<&Directory>, name: &str) -> Result<Option<Stamp>> {
    let Some(local) = local else {
        return Ok(None);
    };
    optional(local.read(name))?
        .map(|file| Stamp::read(&file).map_err(Fault::from))
        .transpose()
}

fn folder(vault: &Vault, model: &Model) -> Result<Directory> {
    let (group, leaf) = model.location.split_once('/').ok_or(Fault::Damage)?;
    Ok(vault.models.child(group)?.child(leaf)?)
}

fn selections(cx: &Context, vault: &Vault, local: Option<&Directory>) -> Result<Vec<Selected>> {
    // Inventory order is the sorted group and leaf order. Reopen each directory
    // relative to the original vault instead of retaining an FD per model.
    let models = cx.list()?;
    let mut selected = Vec::new();
    selected
        .try_reserve_exact(models.len())
        .map_err(|_| Fault::Storage)?;
    for model in models {
        let dir = folder(vault, &model)?;
        let pin = stamp(local, &format!("{}-{}.pin", vault.id, model.id))?;
        let files = disk::inspection_snapshot(&dir).map_err(evidence_error)?;
        selected.push(Selected { model, pin, files });
    }
    Ok(selected)
}

impl Context {
    /// Full scans without writing pass records, updating history or taking a
    /// writer lock. Only the CLI may inspect without a local profile.
    pub fn inspect_all(&self) -> Result<InspectionReport> {
        self.inspect_all_with(|| Ok(()))
    }

    fn inspect_all_with(
        &self,
        before_recheck: impl FnOnce() -> Result<()>,
    ) -> Result<InspectionReport> {
        let home = self.local(false)?;
        let local = home.as_ref();
        if local.is_none() && self.caller != "cli" {
            return Err(Fault::UnknownIdentity);
        }
        let profile = if local.is_some() {
            let held = Profile::capture(self)?;
            let binding = held.binding(self)?;
            Some((held, binding))
        } else {
            None
        };
        let markers =
            || -> Result<_> { Ok((stamp(local, "host.id")?, stamp(local, "drives.json")?)) };
        let initial = markers()?;
        let verify_home = || -> Result<()> {
            if let Some((profile, binding)) = &profile {
                profile.verify(self, binding)?;
            }
            if self.local(false)?.as_ref().map(Directory::identity)
                != local.map(Directory::identity)
                || markers()? != initial
            {
                return Err(Fault::Changed);
            }
            Ok(())
        };
        let vault = self.open()?;
        let generation = vault.generation(&self.vault)?;
        let verify = || -> Result<()> {
            verify_home()?;
            vault.models.verify()?;
            generation
                .verify_vault(&vault, &self.vault)
                .map_err(|_| Fault::Changed)
        };
        let selected = selections(self, &vault, local)?;
        verify()?;
        let mut checks = Vec::new();
        checks
            .try_reserve_exact(selected.len())
            .map_err(|_| Fault::Storage)?;
        for item in &selected {
            let model = &item.model;
            let dir = folder(&vault, model)?;
            let check = match local {
                Some(local) => disk::inspect(&vault, local, &dir),
                None => disk::inspect_unconfirmed(&vault, &dir),
            }
            .map_err(evidence_error)?;
            if !check.matches_snapshot(&item.files)
                || check.pin.vault != vault.id
                || check.pin.model.to_string() != model.id
                || check.pin.content != model.content_id
                || check.report.identity_confirmed != model.confirmed
            {
                return Err(Fault::Changed);
            }
            dir.verify()?;
            checks.push(crate::inspection(model.clone(), &check));
        }
        // A later model may have taken hours to read. Check even the first
        // model's file stamps and local pin again, including on damage reports.
        before_recheck()?;
        verify()?;
        if selections(self, &vault, local)? != selected {
            return Err(Fault::Changed);
        }
        verify()?;
        InspectionReport::new(checks)
    }
}

#[test]
fn inspection_rejects_replaced_bytes_and_pins_even_after_a_damaged_scan() -> Result<()> {
    let base = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = Uuid::now_v7().to_string();
    let root = Directory::absolute(&base)?.mkdir(&name)?;
    let path = base.join(name);
    let desktop = || Context::desktop(path.join("private"), path.join("vault"));
    let save = |input| {
        let review = DesktopReview::prepare(desktop()?, input)?;
        let hash = review.plan().plan_hash.clone();
        review.approve(&hash, |_| {})
    };
    let drive = save(Input::Create {
        name: "Travel".into(),
    })?
    .vault_id;
    root.mkdir("sample")?.put_new("file.bin", b"abc")?;
    let id = save(Input::Add {
        name: "sample".into(),
        source: path.join("sample").to_str().ok_or(Fault::Invalid)?.into(),
        kind: "folder".into(),
        item: None,
    })?
    .model_id
    .ok_or(Fault::Missing)?;
    let cx = desktop()?;
    let report = cx.inspect_all()?;
    let [row] = report.checks.as_slice() else {
        return Err(Fault::Missing);
    };
    assert!(row.intact && row.model.id == id);
    let payload = cx
        .vault
        .join("models")
        .join(&row.model.location)
        .join("files/file.bin");
    let replace = |file: &Path, bytes: &[u8]| -> Result<()> {
        let (folder, leaf) = parent(file)?;
        std::fs::rename(file, path.join(Uuid::now_v7().to_string())).map_err(|_| Fault::Storage)?;
        folder.put_new(leaf, bytes)?;
        Ok(())
    };
    replace(&payload, b"bad")?;
    assert_eq!(cx.inspect_all()?.fault(), Some(Fault::Damage));
    assert!(matches!(
        cx.inspect_all_with(|| replace(&payload, b"bad")),
        Err(Fault::Changed)
    ));
    let pin = cx.home.join(format!("{drive}-{id}.pin"));
    let bytes = std::fs::read(&pin).map_err(|_| Fault::Storage)?;
    assert!(matches!(
        cx.inspect_all_with(|| replace(&pin, &bytes)),
        Err(Fault::Changed)
    ));
    std::fs::remove_dir_all(path).map_err(|_| Fault::Storage)
}
