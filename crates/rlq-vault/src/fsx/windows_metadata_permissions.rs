// Test-only, owner-only DACL changes inside a fresh private trial.
#[test]
fn changed_private_access() -> Result {
    use windows_permissions::{
        LocalBox, SecurityDescriptor,
        constants::{SeObjectType::SE_FILE_OBJECT, SecurityInformation as Security},
        utilities::current_process_sid,
        wrappers::{ConvertSidToStringSid, GetSecurityDescriptorDacl, SetSecurityInfo},
    };
    use windows_sys::Win32::Storage::FileSystem::{FILE_GENERIC_READ, WRITE_DAC};

    const NO_FOLLOW_FILE: u32 = 0x40 | 0x0020_0000;
    fn raw_id(file: &File) -> Result<Id> {
        let info = winapi_util::file::information(file)?;
        Ok((info.volume_serial_number(), info.file_index()))
    }
    fn preserved(parent: &File, name: &str, key: Id, bytes: &[u8]) -> Result {
        // Policy-aware inspect must reject the altered fixture. Read only
        // the exact disposable file through a fresh, no-follow handle.
        let file = fs_at::OpenOptions::default()
            .desired_access(FILE_GENERIC_READ)
            .create_options(NO_FOLLOW_FILE)
            .follow(false)
            .open_at(parent, name)?;
        assert_eq!(raw_id(&file)?, key);
        let mut actual = Vec::new();
        (&file)
            .take(bytes.len() as u64 + 1)
            .read_to_end(&mut actual)?;
        assert_eq!(actual, bytes);
        assert_eq!(raw_id(&file)?, key);
        Ok(())
    }

    for target in [Some(TEMP), Some(FINAL), None] {
        trial("permissions", |_, t| {
            let parent = &t.destination;
            let old = identity(&stage(parent, FINAL, b"old")?)?;
            let file = stage(parent, TEMP, DATA)?;
            let new = identity(&file)?;
            let directory = id(parent)?;
            let mut options = fs_at::OpenOptions::default();
            options
                .desired_access(READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES)
                .follow(false);
            let (mut control, expected, scope, rule) = if let Some(name) = target {
                (
                    options
                        .create_options(NO_FOLLOW_FILE)
                        .open_at(parent, name)?,
                    if name == TEMP { new } else { old },
                    Scope::File,
                    "A;;FRFWSD",
                )
            } else {
                // Keep owner traversal and deletion for teardown. Children
                // can inherit only this same reduced owner-only grant.
                (
                    options
                        .create_options(DIRECTORY_NO_FOLLOW)
                        .open_dir_at(&t.root, "models")?,
                    directory,
                    Scope::Parent,
                    "A;OICI;FRFWFXSD",
                )
            };
            let mut changed = false;
            let result = publish(
                t,
                &file,
                true,
                || {
                    assert_eq!(raw_id(&control)?, expected);
                    private_access(&control, scope)?;
                    let user = current_process_sid()?;
                    let sid = ConvertSidToStringSid(&user)?
                        .into_string()
                        .map_err(|_| BAD)?;
                    let policy: LocalBox<SecurityDescriptor> =
                        format!("D:P({rule};;;{sid})").parse()?;
                    // Only use this wrapper on the locally constructed non-null DACL.
                    let dacl = GetSecurityDescriptorDacl(&policy)?.ok_or(BAD)?;
                    SetSecurityInfo(
                        &mut control,
                        SE_FILE_OBJECT,
                        Security::Dacl | Security::ProtectedDacl,
                        None,
                        None,
                        Some(dacl),
                        None,
                    )?;
                    assert_eq!(raw_id(&control)?, expected);
                    assert_eq!(
                        private_access(&control, scope)
                            .err()
                            .map(|error| error.kind()),
                        Some(io::ErrorKind::PermissionDenied)
                    );
                    changed = true;
                    Ok(())
                },
                || Err(BAD),
                false,
            );
            assert!(changed, "permission change was not observed for {target:?}");
            assert_eq!(
                result.err().map(|e| e.0),
                Some(io::ErrorKind::PermissionDenied)
            );
            assert_eq!(id(parent)?, directory);
            exact_members(parent, &[TEMP, FINAL, LOCK])?;
            preserved(parent, TEMP, new, DATA)?;
            preserved(parent, FINAL, old, b"old")
        })?;
    }
    Ok(())
}
