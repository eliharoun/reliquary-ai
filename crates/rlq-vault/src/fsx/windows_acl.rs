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

pub(super) fn profile_policy(sid: &str) -> Option<String> {
    account(sid).then(|| format!("O:{sid}D:P(A;OICI;FA;;;{sid})"))
}

pub(super) fn matches_owner(sid: &str, descriptor: &str, scope: Scope) -> bool {
    if !account(sid) {
        return false;
    }
    // P prevents changes higher up from propagating into the parent.
    // OI and CI carry the grant into child files and directories. Require
    // the inherited marker on the file. AI is the OS auto-inheritance bit.
    let (flags, ace) = match scope {
        Scope::Parent => ("P", "OICI"),
        Scope::File => ("", "ID"),
    };
    ["", "AI"]
        .iter()
        .any(|auto| descriptor == format!("O:{sid}D:{flags}{auto}(A;{ace};FA;;;{sid})"))
}

#[cfg(windows)]
pub(super) fn private_access(handle: &std::fs::File, scope: Scope) -> std::io::Result<()> {
    use std::io::ErrorKind;
    use windows_permissions::{
        constants::{SeObjectType::SE_FILE_OBJECT, SecurityInformation as Security},
        utilities::current_process_sid,
        wrappers::{
            ConvertSecurityDescriptorToStringSecurityDescriptor, ConvertSidToStringSid,
            GetSecurityInfo,
        },
    };
    let user = current_process_sid()?;
    let sid = ConvertSidToStringSid(&user)?
        .into_string()
        .map_err(|_| ErrorKind::InvalidData)?;
    let selection = Security::Owner | Security::Dacl;
    let descriptor = GetSecurityInfo(handle, SE_FILE_OBJECT, selection)?;
    // Inspect the entire owner and DACL. Never dereference a DACL obtained
    // from disk, including a descriptor with a present but NULL DACL.
    let rendered = ConvertSecurityDescriptorToStringSecurityDescriptor(&descriptor, selection)?
        .into_string()
        .map_err(|_| ErrorKind::InvalidData)?;
    if !matches_owner(&sid, &rendered, scope) {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(())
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
    let policy = profile_policy(&sid).ok_or(ErrorKind::InvalidData)?;
    let backing: LocalBox<SecurityDescriptor> = policy.parse()?;
    // Only parse the locally constructed non-null single-entry ACL.
    let acl = GetSecurityDescriptorDacl(&backing)?.ok_or(ErrorKind::InvalidData)?;
    // fs_at copies an absolute descriptor, not the self-relative buffer.
    // Keep both allocations alive for the entire synchronous call and
    // never return or store the pointer-bearing options.
    const DACL_PRESENT: u16 = 0x0004;
    const DACL_PROTECTED: u16 = 0x1000;
    let file = fs_at::OpenOptions::default()
        .desired_access(access | READ_CONTROL)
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
        .open_dir_at(parent, name)?;
    private_access(&file, Scope::Parent)?;
    Ok(file)
}

#[test]
fn exact_private_descriptors_only() {
    use Scope::{File, Parent};
    for id in ["S-1-5-21-1-2-3-1001", "S-1-12-1-4294967295-0-123-456"] {
        let parent = format!("O:{id}D:P(A;OICI;FA;;;{id})");
        let file = format!("O:{id}D:AI(A;ID;FA;;;{id})");
        assert_eq!(profile_policy(id).as_ref(), Some(&parent));
        assert!(matches_owner(id, &parent, Parent));
        assert!(matches_owner(id, &parent.replace("D:P", "D:PAI"), Parent));
        assert!(matches_owner(id, &file, File));
        assert!(matches_owner(id, &file.replace("D:AI", "D:"), File));
        assert!(!matches_owner(id, &file, Parent));
        assert!(!matches_owner(id, &parent, File));
        for bad in [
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
}
