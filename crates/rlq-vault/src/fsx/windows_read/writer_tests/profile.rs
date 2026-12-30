//! Disposable NTFS profile creation. No post-creation ACL repair and no keys.
use super::*;
use fs_at::os::windows::{OpenOptionsExt as _, SECURITY_DESCRIPTOR};
use std::ptr;
use windows_permissions::{
    LocalBox, SecurityDescriptor,
    utilities::current_process_sid,
    wrappers::{ConvertSidToStringSid, GetSecurityDescriptorDacl},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_TRAVERSE,
    READ_CONTROL,
};

const DIRECTORY_NO_FOLLOW: u32 = 1 | 0x0020_0000; // FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT
const INSPECT: u32 = FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | FILE_TRAVERSE | READ_CONTROL;

fn verify(root: &Directory, name: &str, profile: &Directory) -> Result<()> {
    profile.check_chain()?;
    private_parent(&profile.file)?;
    let reopened = fs_at::OpenOptions::default()
        .desired_access(INSPECT)
        .create_options(DIRECTORY_NO_FOLLOW)
        .follow(false)
        .open_dir_at(&root.file, name)?;
    if info(&reopened, true)?.0 != info(&profile.file, true)?.0
        || root.child(name)?.identity() != profile.identity()
    {
        return Err(BAD);
    }
    private_parent(&reopened)?;
    private_parent(&profile.file)?;
    profile.check_chain()
}

fn create(
    root: &Directory,
    name: &str,
    before_create: impl FnOnce() -> Result<()>,
) -> Result<Directory> {
    if root.present(name)? {
        return Err(BAD);
    }
    let user = current_process_sid()?;
    let sid = ConvertSidToStringSid(&user)?
        .into_string()
        .map_err(|_| BAD)?;
    let policy = crate::fsx::windows_acl::profile_policy(&sid).ok_or(BAD)?;
    let backing: LocalBox<SecurityDescriptor> = policy.parse()?;
    // Only parse the locally constructed non-null single-entry ACL.
    let acl = GetSecurityDescriptorDacl(&backing)?.ok_or(BAD)?;
    before_create()?;
    root.check_chain()?;
    // fs_at copies an absolute descriptor, not the self-relative buffer.
    // Keep both allocations alive for the entire synchronous call and
    // never return or store the pointer-bearing options.
    const DACL_PRESENT: u16 = 0x0004;
    const DACL_PROTECTED: u16 = 0x1000;
    let file = fs_at::OpenOptions::default()
        .desired_access(INSPECT | FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY)
        .create_options(DIRECTORY_NO_FOLLOW)
        .security_descriptor(SECURITY_DESCRIPTOR {
            Revision: 1,
            Sbz1: 0,
            Control: DACL_PRESENT | DACL_PROTECTED,
            Owner: user.as_ptr().cast(),
            Group: ptr::null_mut(),
            Sacl: ptr::null_mut(),
            Dacl: ptr::from_ref(acl).cast_mut().cast(),
        })
        .follow(false)
        .create_new(true)
        .open_dir_at(&root.file, name)?;
    private_parent(&file)?;
    let mut profile = root.child(name)?;
    if info(&file, true)?.0 != info(&profile.file, true)?.0 {
        return Err(BAD);
    }
    profile.file = Arc::new(file);
    profile.check_names(&[])?;
    verify(root, name, &profile)?;
    Ok(profile)
}

#[test]
fn windows_profile_protected_at_creation() -> Result<()> {
    fixture(|_, root| {
        let profile = create(&root, "profile", || Ok(()))?;
        let mut file = private_create(&profile, "inert")?;
        verify(&root, "profile", &profile)?;
        private_file(&file)?;
        file.write_all(b"fixture")?;
        file.sync_all()?;
        recheck(&profile, "inert", &file)?;
        let mut reopened = profile.read("inert")?;
        private_file(&reopened)?;
        readback(&mut reopened, b"fixture")?;
        verify(&root, "profile", &profile)
    })
}

#[test]
fn windows_profile_collision_preserves_intervening_entry() -> Result<()> {
    fixture(|_, root| {
        let mut original = None;
        let result = create(&root, "profile", || {
            let existing = create(&root, "profile", || Ok(()))?;
            let mut sentinel = private_create(&existing, "sentinel")?;
            sentinel.write_all(b"unchanged")?;
            sentinel.sync_all()?;
            original = Some((existing, sentinel));
            Ok(())
        });
        assert_eq!(
            result.err(),
            Some(Failure::io(io::ErrorKind::AlreadyExists))
        );
        let (existing, sentinel) = original.ok_or(BAD)?;
        verify(&root, "profile", &existing)?;
        existing.check_names(&[("sentinel".into(), false)])?;
        recheck(&existing, "sentinel", &sentinel)?;
        readback(&mut existing.read("sentinel")?, b"unchanged")?;
        assert!(create(&root, "PROFILE", || Ok(())).is_err());
        verify(&root, "profile", &existing)
    })
}

#[test]
fn windows_profile_rejects_detached_ancestor() -> Result<()> {
    fixture(|path, root| {
        let ancestor = create(&root, "ancestor", || Ok(()))?;
        let profile = create(&ancestor, "profile", || Ok(()))?;
        // Rename only as a test stimulus under the disposable root.
        fs::rename(path.join("ancestor"), path.join("held"))?;
        let replacement = create(&root, "ancestor", || Ok(()))?;
        let other = create(&replacement, "profile", || Ok(()))?;
        assert!(verify(&ancestor, "profile", &profile).is_err());
        assert!(private_create(&profile, "inert").is_err());
        other.check_names(&[])?;
        root.relative("held/profile", false)?.check_names(&[])
    })
}

mod journal;
mod metadata;
