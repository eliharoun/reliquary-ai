use super::*;

fn fixture(run: impl FnOnce(&Directory) -> Result<()>) -> Result<()> {
    let tmp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = format!("rlq-catalogue-{}", Uuid::now_v7());
    let local = Directory::absolute(&tmp)?.mkdir(&name)?;
    let result = run(&local);
    std::fs::remove_dir_all(tmp.join(name)).map_err(|_| Fault::Storage)?;
    result
}

fn record(repo: &str) -> Catalogue {
    let mut c = Catalogue::default();
    c.wishes.insert(repo.into());
    c
}

fn encoded(c: &Catalogue) -> Result<Vec<u8>> {
    serde_json::to_vec(c).map_err(|_| Fault::Invalid)
}

fn verify(local: &Directory, c: &Catalogue) -> Result<Stamp> {
    let file = local.read("drives.json")?;
    let stamp = Stamp::read(&file)?;
    assert_eq!(
        rlq_vault::disk::checked_digest(file, stamp)?,
        rlq_vault::records::digest(&encoded(c)?)
    );
    Ok(stamp)
}

fn staged(local: &Directory) -> Result<bool> {
    Ok(local
        .entries()?
        .iter()
        .any(|(name, dir)| !dir && name.starts_with(".rlq-") && name.ends_with(".tmp")))
}

#[test]
fn catalogue_writer_tracks_its_own_creations_and_replacements() -> Result<()> {
    fixture(|local| {
        let lock = local.lock(local.local_id(true)?)?;
        let writer = CatalogueWriter::capture(local, &lock, &|| Ok(()))?;
        assert!(local.read("drives.json").is_err());
        let first = record("example/first");
        writer.save(&first)?;
        let original = verify(local, &first)?;
        let second = record("example/second");
        writer.save(&second)?;
        assert_ne!(verify(local, &second)?.inode, original.inode);
        let third = record("example/third");
        writer.save(&third)?;
        verify(local, &third)?;
        assert!(!staged(local)?);
        Ok(())
    })
}

#[test]
fn catalogue_writer_refuses_late_creation_and_byte_identical_replacement() -> Result<()> {
    fixture(|local| {
        let lock = local.lock(local.local_id(true)?)?;
        let stale = CatalogueWriter::capture(local, &lock, &|| Ok(()))?;
        let first = record("example/first");
        let raw = encoded(&first)?;
        local.put_new("drives.json", &raw)?;
        let original = verify(local, &first)?;
        let update = record("example/update");
        assert!(stale.save(&update).is_err());
        assert_eq!(verify(local, &first)?, original);

        let writer = CatalogueWriter::capture(local, &lock, &|| Ok(()))?;
        lock.save_catalogue_checked(Some(original), &raw, || Ok(()))?;
        let replacement = verify(local, &first)?;
        assert_ne!(replacement.inode, original.inode);
        assert!(writer.save(&update).is_err());
        assert_eq!(verify(local, &first)?, replacement);
        Ok(())
    })
}

#[test]
fn catalogue_writer_preserves_an_edit_during_publication() -> Result<()> {
    fixture(|local| {
        let lock = local.lock(local.local_id(true)?)?;
        let first = record("example/first");
        local.put_new("drives.json", &encoded(&first)?)?;
        let original = verify(local, &first)?;
        let newer = record("example/newer");
        let edited = Cell::new(None);
        let profile = || {
            if edited.get().is_none() && staged(local)? {
                lock.save_catalogue_checked(Some(original), &encoded(&newer)?, || Ok(()))?;
                edited.set(Some(verify(local, &newer)?));
            }
            Ok(())
        };
        let writer = CatalogueWriter::capture(local, &lock, &profile)?;
        let update = record("example/update");
        assert!(writer.save(&update).is_err());
        assert_eq!(edited.get(), Some(verify(local, &newer)?));
        assert!(!staged(local)?);
        Ok(())
    })
}

#[test]
fn catalogue_writer_never_adopts_a_replacement_after_sync() -> Result<()> {
    fixture(|local| {
        let lock = local.lock(local.local_id(true)?)?;
        let newer = record("example/newer");
        let edited = Cell::new(None);
        let profile = || {
            if edited.get().is_none()
                && let Some(stamp) = lock.catalogue_revision(local)?
            {
                lock.save_catalogue_checked(Some(stamp), &encoded(&newer)?, || Ok(()))?;
                edited.set(Some(verify(local, &newer)?));
            }
            Ok(())
        };
        let writer = CatalogueWriter::capture(local, &lock, &profile)?;
        let update = record("example/update");
        assert!(writer.save(&update).is_err());
        assert!(writer.verify().is_err());
        assert!(writer.save(&update).is_err());
        assert_eq!(edited.get(), Some(verify(local, &newer)?));
        Ok(())
    })
}

#[test]
fn catalogue_writer_rechecks_profile_before_replacing_a_record() -> Result<()> {
    fixture(|local| {
        let lock = local.lock(local.local_id(true)?)?;
        let first = record("example/first");
        local.put_new("drives.json", &encoded(&first)?)?;
        let original = verify(local, &first)?;
        let revoked = Cell::new(false);
        let profile = || {
            if staged(local)? {
                revoked.set(true);
                return Err(Fault::Changed);
            }
            Ok(())
        };
        let writer = CatalogueWriter::capture(local, &lock, &profile)?;
        assert!(writer.save(&record("example/update")).is_err());
        assert!(revoked.get());
        assert_eq!(verify(local, &first)?, original);
        assert!(!staged(local)?);
        Ok(())
    })
}

#[test]
fn catalogue_writer_rejects_another_directory_lock_even_when_both_are_empty() -> Result<()> {
    fixture(|local| {
        let other = local.mkdir("other")?;
        let lock = other.lock(other.local_id(true)?)?;
        assert!(CatalogueWriter::capture(local, &lock, &|| Ok(())).is_err());
        assert!(local.read("drives.json").is_err());
        assert!(other.read("drives.json").is_err());
        Ok(())
    })
}
