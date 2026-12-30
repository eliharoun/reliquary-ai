//! Strict owner-only descriptor policy for the disposable Windows trials.
//! Compare complete owner + DACL renderings. A null, absent, or additional
//! grant never becomes equivalent to a single full-access entry.
#[derive(Clone, Copy)]
pub(super) enum Scope {
    Parent,
    File,
}

fn account(sid: &str) -> bool {
    // The caller obtains the SID from the process token. Restrict its
    // spelling to the account SID forms covered by these trials.
    let Some(parts) = sid
        .strip_prefix("S-1-5-21-")
        .or_else(|| sid.strip_prefix("S-1-12-1-"))
    else {
        return false;
    };
    parts.split('-').count() == 4
        && parts
            .split('-')
            .all(|n| n.parse::<u32>().is_ok_and(|v| v.to_string() == n))
}

fn profile_policy(sid: &str) -> Option<(String, u16)> {
    // Only the ACE list is copied from the parsed SDDL. Request automatic
    // inheritance on the absolute descriptor while keeping the profile
    // protected from its own ancestors. Still require ID on every child.
    const DACL_PRESENT: u16 = 0x0004;
    const DACL_AUTO_INHERIT_REQ: u16 = 0x0100;
    const DACL_AUTO_INHERITED: u16 = 0x0400;
    const DACL_PROTECTED: u16 = 0x1000;
    account(sid).then(|| {
        (
            format!("O:{sid}D:P(A;OICI;FA;;;{sid})"),
            DACL_PRESENT | DACL_PROTECTED | DACL_AUTO_INHERIT_REQ | DACL_AUTO_INHERITED,
        )
    })
}

// Request inheritance without supplying a DACL. SE_DACL_PRESENT must be
// clear: a present NULL DACL would instead grant unrestricted access.
const CHILD_CONTROL: u16 = 0x0100; // SE_DACL_AUTO_INHERIT_REQ

fn owner_policies(sid: &str, scope: Scope) -> Option<[String; 2]> {
    if !account(sid) {
        return None;
    }
    // P prevents changes higher up from propagating into the parent.
    // OI and CI carry the grant into child files and directories. Require
    // the inherited marker on the file. AI is the OS auto-inheritance bit.
    let (flags, ace) = match scope {
        Scope::Parent => ("P", "OICI"),
        Scope::File => ("", "ID"),
    };
    Some(["", "AI"].map(|auto| format!("O:{sid}D:{flags}{auto}(A;{ace};FA;;;{sid})")))
}

#[cfg(windows)]
fn matches_access(
    user: &windows_permissions::Sid,
    descriptor: &windows_permissions::SecurityDescriptor,
    scope: Scope,
    wrong_owner: impl FnOnce(),
) -> std::io::Result<bool> {
    use std::io::ErrorKind;
    use windows_permissions::{
        LocalBox, SecurityDescriptor,
        constants::SecurityInformation as Security,
        wrappers::{
            ConvertSecurityDescriptorToStringSecurityDescriptor, ConvertSidToStringSid,
            GetSecurityDescriptorOwner,
        },
    };
    // Check the actual owner SID independently of any textual aliases.
    if GetSecurityDescriptorOwner(descriptor)? != Some(user) {
        wrong_owner();
        return Ok(false);
    }
    let sid = ConvertSidToStringSid(user)?
        .into_string()
        .map_err(|_| ErrorKind::InvalidData)?;
    let expected = owner_policies(&sid, scope).ok_or(ErrorKind::InvalidData)?;
    let selection = Security::Owner | Security::Dacl;
    // Ask the same Windows renderer to spell both sides. Parse only our
    // locally constructed templates. Never dereference an on-disk DACL
    // (including a present but NULL one) or strip any ACEs or flags.
    let render =
        |d: &SecurityDescriptor| ConvertSecurityDescriptorToStringSecurityDescriptor(d, selection);
    let actual = render(descriptor)?;
    for policy in expected {
        let trusted: LocalBox<SecurityDescriptor> = policy.parse()?;
        if actual == render(&trusted)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(windows)]
#[path = "../../../../tests/windows_acl_report.rs"]
mod report;

#[cfg(windows)]
pub(super) fn private_access(handle: &std::fs::File, scope: Scope) -> std::io::Result<()> {
    use windows_permissions::{
        constants::{SeObjectType::SE_FILE_OBJECT, SecurityInformation as Security},
        utilities::current_process_sid,
        wrappers::GetSecurityInfo,
    };
    let user = current_process_sid()?;
    let descriptor = GetSecurityInfo(handle, SE_FILE_OBJECT, Security::Owner | Security::Dacl)?;
    if !matches_access(&user, &descriptor, scope, || {
        if matches!(scope, Scope::File) {
            report::file_owner();
        }
    })? {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

#[cfg(windows)]
pub(super) fn create_private_file(
    parent: &std::fs::File,
    name: &str,
    access: u32,
) -> std::io::Result<std::fs::File> {
    use fs_at::os::windows::{OpenOptionsExt as _, SECURITY_DESCRIPTOR};
    use std::{io::ErrorKind, ptr};
    use windows_permissions::utilities::current_process_sid;
    use windows_sys::Win32::Storage::FileSystem::READ_CONTROL;
    const FILE_NO_FOLLOW: u32 = 0x40 | 0x0020_0000; // FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT
    if !crate::paths::component(name) {
        return Err(ErrorKind::InvalidInput.into());
    }
    private_access(parent, Scope::Parent)?;
    // The default owner in an elevated token may be a group. Bind the
    // process user explicitly, keeping its SID alive through NtCreateFile.
    // Reopens never receive a descriptor or change existing ownership.
    let user = current_process_sid()?;
    let file = fs_at::OpenOptions::default()
        .desired_access(access | READ_CONTROL)
        .create_options(FILE_NO_FOLLOW)
        .security_descriptor(SECURITY_DESCRIPTOR {
            Revision: 1,
            Sbz1: 0,
            Control: CHILD_CONTROL,
            Owner: user.as_ptr().cast(),
            Group: ptr::null_mut(),
            Sacl: ptr::null_mut(),
            Dacl: ptr::null_mut(),
        })
        .follow(false)
        .create_new(true)
        .open_at(parent, name)?;
    private_access(&file, Scope::File).inspect_err(|_| report::file_acl())?;
    private_access(parent, Scope::Parent)?;
    Ok(file)
}

#[cfg(windows)]
pub(super) fn create_profile(
    parent: &std::fs::File,
    name: &str,
    access: u32,
) -> std::io::Result<std::fs::File> {
    use fs_at::os::windows::{OpenOptionsExt as _, SECURITY_DESCRIPTOR};
    use std::{io::ErrorKind, ptr};
    use windows_permissions::{
        LocalBox, SecurityDescriptor,
        utilities::current_process_sid,
        wrappers::{ConvertSidToStringSid, GetSecurityDescriptorDacl},
    };
    use windows_sys::Win32::Storage::FileSystem::READ_CONTROL;
    const DIRECTORY_NO_FOLLOW: u32 = 1 | 0x0020_0000; // FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT
    if !crate::paths::component(name) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let user = current_process_sid()?;
    let sid = ConvertSidToStringSid(&user)?
        .into_string()
        .map_err(|_| ErrorKind::InvalidData)?;
    let (policy, control) = profile_policy(&sid).ok_or(ErrorKind::InvalidData)?;
    let backing: LocalBox<SecurityDescriptor> = policy.parse()?;
    // Only parse the locally constructed non-null single-entry ACL.
    let acl = GetSecurityDescriptorDacl(&backing)?.ok_or(ErrorKind::InvalidData)?;
    // fs_at copies an absolute descriptor, not the self-relative buffer.
    // Keep both allocations alive for the entire synchronous call and
    // never return or store the pointer-bearing options.
    let file = fs_at::OpenOptions::default()
        .desired_access(access | READ_CONTROL)
        .create_options(DIRECTORY_NO_FOLLOW)
        .security_descriptor(SECURITY_DESCRIPTOR {
            Revision: 1,
            Sbz1: 0,
            Control: control,
            Owner: user.as_ptr().cast(),
            Group: ptr::null_mut(),
            Sacl: ptr::null_mut(),
            Dacl: ptr::from_ref(acl).cast_mut().cast(),
        })
        .follow(false)
        .create_new(true)
        .open_dir_at(parent, name)?;
    private_access(&file, Scope::Parent)?;
    Ok(file)
}

#[cfg(windows)]
fn native_descriptors() -> std::io::Result<()> {
    use Scope::{File, Parent};
    use windows_permissions::{
        LocalBox, SecurityDescriptor, utilities::current_process_sid,
        wrappers::ConvertSidToStringSid,
    };
    let user = current_process_sid()?;
    let id = ConvertSidToStringSid(&user)?
        .into_string()
        .map_err(|_| std::io::ErrorKind::InvalidData)?;
    let accepts = |policy: &str, scope| {
        let descriptor: LocalBox<SecurityDescriptor> = policy.parse()?;
        matches_access(&user, &descriptor, scope, || {})
    };
    for (owner, flags, mismatch) in [("BA", "ID", true), (id.as_str(), "", false)] {
        let descriptor: LocalBox<SecurityDescriptor> =
            format!("O:{owner}D:AI(A;{flags};FA;;;{id})").parse()?;
        let mut observed = false;
        assert!(!matches_access(&user, &descriptor, File, || observed = true)?);
        assert_eq!(observed, mismatch);
    }
    for auto in ["", "AI"] {
        // Equivalent numeric full-control mask, rendered by the OS.
        assert!(accepts(
            &format!("O:{id}D:P{auto}(A;OICI;0x001f01ff;;;{id})"),
            Parent
        )?);
        assert!(accepts(&format!("O:{id}D:{auto}(A;ID;FA;;;{id})"), File)?);
    }
    for policy in [
        format!("O:{id}D:(A;OICI;FA;;;{id})"),
        format!("O:{id}D:P(A;OICIIO;FA;;;{id})"),
        format!("O:{id}D:P(A;OICINP;FA;;;{id})"),
        format!("O:{id}D:P(A;OICI;FA;;;{id})(A;;FR;;;{id})"),
        format!("O:{id}D:P(A;OICI;FA;;;WD)"),
        format!("O:BAD:P(A;OICI;FA;;;{id})"),
        format!("O:{id}D:AI(A;;FA;;;{id})"),
        format!("O:{id}D:AI(A;ID;FR;;;{id})"),
        format!("O:{id}D:AI(A;ID;FA;;;{id})(A;;FR;;;WD)"),
        format!("O:{id}D:"),
        format!("O:{id}"),
    ] {
        assert!(!accepts(&policy, Parent)?);
        assert!(!accepts(&policy, File)?);
    }
    Ok(())
}

#[test]
fn exact_private_descriptors_only() -> std::io::Result<()> {
    use Scope::{File, Parent};
    #[cfg(windows)]
    native_descriptors()?;
    assert_eq!(CHILD_CONTROL, 0x0100);
    let matches_owner = |id: &str, descriptor: &str, scope| {
        owner_policies(id, scope).is_some_and(|policies| policies.iter().any(|p| p == descriptor))
    };
    for id in ["S-1-5-21-1-2-3-1001", "S-1-12-1-4294967295-0-123-456"] {
        let parent = format!("O:{id}D:P(A;OICI;FA;;;{id})");
        let file = format!("O:{id}D:AI(A;ID;FA;;;{id})");
        assert_eq!(profile_policy(id), Some((parent.clone(), 0x1504)));
        assert!(matches_owner(id, &parent, Parent));
        assert!(matches_owner(id, &parent.replace("D:P", "D:PAI"), Parent));
        assert!(matches_owner(id, &file, File));
        assert!(matches_owner(id, &file.replace("D:AI", "D:"), File));
        assert!(!matches_owner(id, &file, Parent));
        assert!(!matches_owner(id, &parent, File));
        for bad in [
            file.replacen(id, "BA", 1),
            parent.replace("D:P", "D:"),
            parent.replace("OICI", "CI"),
            parent.replace("OICI", "OICIIO"),
            parent.replace("OICI", "OICINP"),
            parent.replace("OICI", "OICIID"),
            file.replace(";ID;", ";;"),
            file.replace(";ID;", ";IDIO;"),
            file.replace("FA", "FR"),
            file.replace("(A;", "(D;"),
            file.replacen(id, "BA", 1),
            file.replace(&format!(";;;{id}"), ";;;WD"),
            format!("{file}(A;;FR;;;WD)"),
            format!("O:{id}"),
            format!("O:{id}D:NO_ACCESS_CONTROL"),
            format!("O:{id}D:"),
            format!("{parent}\0"),
        ] {
            assert!(!matches_owner(id, &bad, File));
            assert!(!matches_owner(id, &bad, Parent));
        }
    }
    for id in [
        "",
        "SY",
        "S-1-5-18",
        "S-1-5-21-1-2-3-04",
        "S-1-5-21-1-2-3-4294967296",
        "S-1-5-21-1-2-3-4)(A;;FA;;;WD",
    ] {
        assert!(profile_policy(id).is_none());
        assert!(!matches_owner(
            id,
            &format!("O:{id}D:P(A;OICI;FA;;;{id})"),
            Parent
        ));
    }
    Ok(())
}
