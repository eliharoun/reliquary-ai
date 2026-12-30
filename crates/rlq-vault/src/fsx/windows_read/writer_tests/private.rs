//! Only empty disposable objects receive explicit ACLs. The candidate
//! file must inherit its protection before its first byte.
use super::*;
use fs_at::os::windows::OpenOptionsExt as _;
use windows_permissions::{
    LocalBox, SecurityDescriptor,
    constants::{SeObjectType::SE_FILE_OBJECT, SecurityInformation as Security},
    utilities::current_process_sid,
    wrappers::{ConvertSidToStringSid, GetSecurityDescriptorDacl, SetSecurityInfo},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_TRAVERSE,
    READ_CONTROL, WRITE_DAC, WRITE_OWNER,
};

fn empty_parent(root: &Directory) -> Result<Directory> {
    // mkdir_at in fs_at 0.2.1 does not request ACL access. Retain the
    // exclusive creation handle to set and read back this fixture's DACL.
    const FILE_DIRECTORY_FILE: u32 = 1;
    const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let name = crate::fsx::temporary()?;
    let file = fs_at::OpenOptions::default()
        .desired_access(
            FILE_ADD_FILE
                | FILE_ADD_SUBDIRECTORY
                | FILE_LIST_DIRECTORY
                | FILE_TRAVERSE
                | FILE_READ_ATTRIBUTES
                | READ_CONTROL
                | WRITE_DAC
                | WRITE_OWNER,
        )
        .create_options(FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT)
        .follow(false)
        .create_new(true)
        .open_dir_at(&root.file, &name)?;
    let mut parent = root.child(&name)?;
    if info(&file, true)?.0 != *parent.identity().last().ok_or(BAD)? {
        return Err(BAD);
    }
    parent.file = Arc::new(file);
    parent.check_names(&[])?;
    Ok(parent)
}

enum Policy {
    Private,
    NoInheritance,
    ExtraAce,
    Unprotected,
}

fn set_fixture_policy(parent: &Directory, policy: Policy) -> Result<()> {
    parent.check_names(&[])?;
    let user = current_process_sid()?;
    let sid = ConvertSidToStringSid(&user)?
        .into_string()
        .map_err(|_| BAD)?;
    let mut flags = Security::Owner | Security::Dacl;
    let descriptor = match policy {
        Policy::Private => format!("D:P(A;OICI;FA;;;{sid})"),
        Policy::NoInheritance => format!("D:P(A;;FA;;;{sid})"),
        Policy::ExtraAce => format!("D:P(A;OICI;FA;;;{sid})(A;;RC;;;{sid})"),
        Policy::Unprotected => format!("D:(A;OICI;FA;;;{sid})"),
    };
    flags |= if matches!(policy, Policy::Unprotected) {
        Security::UnprotectedDacl
    } else {
        Security::ProtectedDacl
    };
    let descriptor: LocalBox<SecurityDescriptor> = descriptor.parse()?;
    // The wrapper cannot handle a NULL DACL. Only use it on these generated
    // descriptors with a known nonempty DACL, never on external records.
    let dacl = GetSecurityDescriptorDacl(&descriptor)?.ok_or(BAD)?;
    SetSecurityInfo(
        &mut parent.file.try_clone()?,
        SE_FILE_OBJECT,
        flags,
        Some(&user),
        None,
        Some(dacl),
        None,
    )?;
    parent.check_names(&[])
}

#[test]
fn windows_file_is_private_before_first_byte_and_after_sync() -> Result<()> {
    fixture(|_, root| {
        let parent = empty_parent(&root)?;
        set_fixture_policy(&parent, Policy::Private)?;
        private_parent(&parent.file)?;
        let name = crate::fsx::temporary()?;
        let mut file = private_create(&parent, &name)?;
        assert_eq!(Stamp::read(&file)?.len, 0);
        recheck(&parent, &name, &file)?;
        private_parent(&parent.file)?;
        private_file(&file)?;
        private_file(&parent.read(&name)?)?;
        file.write_all(b"x")?;
        file.sync_all()?;
        private_parent(&parent.file)?;
        private_file(&file)?;
        recheck(&parent, &name, &file)?;
        let mut named = parent.read(&name)?;
        private_file(&named)?;
        readback(&mut named, b"x")?;
        assert!(private_create(&parent, &name).is_err());
        readback(&mut file, b"x")?;
        Ok(())
    })
}

#[test]
fn windows_parent_acl_change_blocks_creation_without_leaving_a_file() -> Result<()> {
    fixture(|_, root| {
        // Even the unprotected test can inherit only owner permissions.
        let shield = empty_parent(&root)?;
        set_fixture_policy(&shield, Policy::Private)?;
        private_parent(&shield.file)?;
        for policy in [Policy::NoInheritance, Policy::ExtraAce, Policy::Unprotected] {
            let parent = empty_parent(&shield)?;
            set_fixture_policy(&parent, Policy::Private)?;
            private_parent(&parent.file)?;
            set_fixture_policy(&parent, policy)?;
            assert!(private_parent(&parent.file).is_err());
            assert!(private_create(&parent, &crate::fsx::temporary()?).is_err());
            parent.check_names(&[])?;
        }
        Ok(())
    })
}

#[test]
fn windows_file_acl_change_invalidates_same_empty_file() -> Result<()> {
    fixture(|_, root| {
        let parent = empty_parent(&root)?;
        set_fixture_policy(&parent, Policy::Private)?;
        let name = crate::fsx::temporary()?;
        let file = private_create(&parent, &name)?;
        private_file(&file)?;
        let id = Stamp::read(&file)?.id;
        let mut control = fs_at::OpenOptions::default()
            .desired_access(READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES)
            .follow(false)
            .open_at(&parent.file, &name)?;
        assert_eq!(Stamp::read(&control)?.id, id);
        private_file(&control)?;
        // Replace inherited full control with an explicit owner-only rule.
        // Keep delete access for fixture teardown. No payload is written.
        let user = current_process_sid()?;
        let sid = ConvertSidToStringSid(&user)?
            .into_string()
            .map_err(|_| BAD)?;
        let descriptor: LocalBox<SecurityDescriptor> = format!("D:P(A;;FRFWSD;;;{sid})").parse()?;
        let dacl = GetSecurityDescriptorDacl(&descriptor)?.ok_or(BAD)?;
        SetSecurityInfo(
            &mut control,
            SE_FILE_OBJECT,
            Security::Dacl | Security::ProtectedDacl,
            None,
            None,
            Some(dacl),
            None,
        )?;
        private_parent(&parent.file)?;
        assert_eq!(Stamp::read(&file)?.id, id);
        assert_eq!(Stamp::read(&file)?.len, 0);
        recheck(&parent, &name, &file)?;
        assert!(private_file(&file).is_err());
        assert!(private_file(&parent.read(&name)?).is_err());
        Ok(())
    })
}
