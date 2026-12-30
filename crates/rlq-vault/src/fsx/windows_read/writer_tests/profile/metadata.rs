//! Disposable private staging only. No published name or durability claim.
use super::*;
use crate::fsx::{Step, metadata::stage};
use std::cell::Cell;

const DATA: &[u8] = &[0xa5; 16_385];

fn binding(root: &Directory, profile: &Directory, name: &str, file: &File) -> Result<()> {
    verify(root, "profile", profile)?;
    private_file(file)?;
    recheck(profile, name, file)?;
    let named = profile.read(name)?;
    private_file(&named)?;
    if Stamp::read(&named)? != Stamp::read(file)? {
        return Err(BAD);
    }
    verify(root, "profile", profile)
}

#[test]
fn windows_metadata_private_staging() -> Result<()> {
    fixture(|_, root| {
        let profile = create(&root, "profile", || Ok(()))?;
        let name = crate::fsx::temporary()?;
        let mut file = private_create(&profile, &name)?;
        let before = Stamp::read(&file)?;
        assert_eq!(before.len, 0);
        let checks = Cell::new(0);
        let mut steps = Vec::new();
        stage(
            &mut file,
            DATA,
            |step| steps.push(step),
            |handle| {
                binding(&root, &profile, &name, handle)?;
                assert_eq!(Stamp::read(handle)?.id, before.id);
                if checks.get() == 0 {
                    assert_eq!(Stamp::read(handle)?.len, 0);
                }
                checks.set(checks.get() + 1);
                Ok(())
            },
        )?;
        assert!(checks.get() >= 3);
        assert_eq!(
            steps,
            [Step::Created, Step::Written, Step::Flushed, Step::Synced]
        );
        profile.check_names(&[(name.clone(), false)])?;
        binding(&root, &profile, &name, &file)?;
        readback(&mut file, DATA)?;
        readback(&mut profile.read(&name)?, DATA)
    })
}

#[test]
fn windows_metadata_changed_bytes() -> Result<()> {
    fixture(|_, root| {
        let profile = create(&root, "profile", || Ok(()))?;
        let name = crate::fsx::temporary()?;
        let mut file = private_create(&profile, &name)?;
        let original = Stamp::read(&file)?.id;
        let mut changed = DATA.to_vec();
        *changed.last_mut().ok_or(BAD)? ^= 1;
        let alter = || -> Result<()> {
            let mut other = fs_at::OpenOptions::default()
                .read(true)
                .write(fs_at::OpenOptionsWriteMode::Write)
                .follow(false)
                .open_at(&profile.file, &name)?;
            binding(&root, &profile, &name, &other)?;
            assert_eq!(Stamp::read(&other)?.id, original);
            readback(&mut other, DATA)?;
            other.rewind()?;
            other.write_all(&changed)?;
            other.sync_all()?;
            binding(&root, &profile, &name, &other)
        };
        let mut stimulus = None;
        let result = stage(
            &mut file,
            DATA,
            |step| {
                if step == Step::Synced {
                    stimulus = Some(alter());
                }
            },
            |handle| binding(&root, &profile, &name, handle),
        );
        stimulus.ok_or(BAD)??;
        assert_eq!(result, Err(BAD));
        binding(&root, &profile, &name, &file)?;
        assert_eq!(Stamp::read(&file)?.id, original);
        readback(&mut file, &changed)?;
        readback(&mut profile.read(&name)?, &changed)
    })
}

#[test]
fn windows_metadata_substituted_name() -> Result<()> {
    fixture(|path, root| {
        let profile = create(&root, "profile", || Ok(()))?;
        let name = crate::fsx::temporary()?;
        let mut file = private_create(&profile, &name)?;
        let original = Stamp::read(&file)?.id;
        let substitute = || -> Result<File> {
            // Test stimulus only. Both names stay in this disposable profile.
            fs::rename(path.join("profile").join(&name), path.join("profile/held"))?;
            let mut other = private_create(&profile, &name)?;
            other.write_all(DATA)?;
            other.sync_all()?;
            Ok(other)
        };
        let mut stimulus = None;
        let result = stage(
            &mut file,
            DATA,
            |step| {
                if step == Step::Synced {
                    stimulus = Some(substitute());
                }
            },
            |handle| binding(&root, &profile, &name, handle),
        );
        let mut replacement = stimulus.ok_or(BAD)??;
        assert_eq!(result, Err(BAD));
        assert_eq!(Stamp::read(&file)?.id, original);
        assert_ne!(Stamp::read(&replacement)?.id, original);
        binding(&root, &profile, "held", &file)?;
        binding(&root, &profile, &name, &replacement)?;
        readback(&mut file, DATA)?;
        readback(&mut replacement, DATA)
    })
}
