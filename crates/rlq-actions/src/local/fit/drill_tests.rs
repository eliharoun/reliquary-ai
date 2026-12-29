use super::*;
use rlq_vault::fsx::Stamp;

fn profile_files(dir: &Directory) -> Result<BTreeMap<PathBuf, Stamp>> {
    let mut files = BTreeMap::new();
    for (name, folder) in dir.entries()? {
        if folder {
            for (path, stamp) in profile_files(&dir.child(&name)?)? {
                files.insert(Path::new(&name).join(path), stamp);
            }
        } else {
            let stamp = Stamp::read(&dir.read(&name)?)?;
            files.insert(PathBuf::from(name), stamp);
        }
    }
    Ok(files)
}

fn row<'a>(report: &'a Drill, id: &str) -> Result<&'a RunCheck> {
    assert_eq!(report.outcomes.len(), 2);
    report
        .outcomes
        .iter()
        .find(|row| row.model_id == id)
        .ok_or(Fault::Missing)
}

#[test]
fn late_replacements_invalidate_only_the_affected_archive_or_unconfirmed_copy() -> Result<()> {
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
    let add = |name: &str| -> Result<String> {
        root.mkdir(name)?.put_new("file.bin", name.as_bytes())?;
        save(Input::Add {
            name: name.into(),
            source: path.join(name).to_str().ok_or(Fault::Invalid)?.into(),
            kind: "folder".into(),
            item: None,
        })?
        .model_id
        .ok_or(Fault::Missing)
    };
    let id = add("alpha")?;
    let other = add("beta")?;
    let cx = desktop()?;
    let model = cx
        .list()?
        .into_iter()
        .find(|m| m.id == id)
        .ok_or(Fault::Missing)?;
    let payload = cx
        .vault
        .join("models")
        .join(model.location)
        .join("files/file.bin");
    let pin = cx.home.join(format!("{drive}-{id}.pin"));
    // Keep the original inode allocated so a same-byte replacement is
    // distinguishable even on a filesystem with coarse timestamps.
    let replace = |file: &Path| -> Result<()> {
        let (folder, leaf) = parent(file)?;
        let bytes = std::fs::read(file).map_err(|_| Fault::Storage)?;
        std::fs::rename(file, path.join(Uuid::now_v7().to_string())).map_err(|_| Fault::Storage)?;
        folder.put_new(leaf, &bytes)?;
        Ok(())
    };
    let profile = root.child("private")?;
    for changed in [&payload, &pin] {
        let before = profile_files(&profile)?;
        let good = cx.drill()?;
        assert!(matches!(row(&good, &id)?.status, RunStatus::ArchiveOnly));
        let mut expected = before.clone();
        let report = cx.inspect_drill_with(None, || {
            assert_eq!(profile_files(&profile)?, before);
            replace(changed)?;
            if changed.as_path() == pin.as_path() {
                let leaf = format!("{drive}-{id}.pin");
                expected.insert(PathBuf::from(&leaf), Stamp::read(&profile.read(&leaf)?)?);
            }
            Ok(())
        })?;
        assert!(matches!(
            row(&report, &id)?.status,
            RunStatus::FailedVerification
        ));
        assert!(matches!(
            row(&report, &other)?.status,
            RunStatus::ArchiveOnly
        ));
        assert_eq!(profile_files(&profile)?, expected);
    }
    assert!(matches!(
        cx.inspect_drill_with(None, || replace(&cx.home.join("host.id"))),
        Err(Fault::Changed)
    ));
    let fresh = Context::new(path.join("unseen"), cx.vault.clone(), true)?;
    let good = fresh.drill()?;
    assert!(matches!(
        row(&good, &id)?.status,
        RunStatus::IdentityUnconfirmed
    ));
    let report = fresh.inspect_drill_with(None, || replace(&payload))?;
    assert!(matches!(
        row(&report, &id)?.status,
        RunStatus::FailedVerification
    ));
    assert!(matches!(
        row(&report, &other)?.status,
        RunStatus::IdentityUnconfirmed
    ));
    assert!(!fresh.home.try_exists().map_err(|_| Fault::Storage)?);
    std::fs::remove_dir_all(path).map_err(|_| Fault::Storage)
}
