// Isolated NTFS qualification only. Rebuild the pinned public fixture and
// bind every staged file ID to a controller record before killing the writer.
use super::*;
use rlq_vault::{
    inspect::{self as scan, Reference, Snapshot},
    records,
};
use std::io::Cursor;
use windows_sys::Win32::Storage::FileSystem::{FILE_GENERIC_READ, FILE_GENERIC_WRITE};

// The largest file in this one-block-loss vector is recovery.bin. Keep
// the separate metadata and lock trial limited to its original 8 KiB.
mod members {
    const MAX_BYTES: usize = 131072;
    include!("windows_metadata_io.rs");
}

const IDENTITY: &str = "67d483bcd5d8f3ae394454da141a1ff2cc35392b0f84f3ad097c00f834c3db39";
const WORKER: &str = "windows::metadata::restore::publication_worker";
const STAGING_WORKER: &str = "windows::metadata::restore::staging_worker";
const RECOVERY_WORKER: &str = "windows::metadata::restore::recovery_worker";
const INTENT: &str = ".rlq-restore-01a2bbb8-aed9-7654-a5f4-aae526fb928d.intent";
const UNPUBLISHED: &str = "01a2bbb8-aed9-7654-a5f4-aae526fb928d";
const SAVED: &str = "Recovered";
const PAYLOAD_PATH: &str = "files/payload";

struct Sample {
    payload: Vec<u8>,
    parity: Vec<u8>,
}
type Scan<T> = std::result::Result<T, scan::Error>;
impl Snapshot for Sample {
    fn payload_names(&self) -> Scan<std::collections::BTreeSet<String>> {
        Ok([PAYLOAD_PATH.into()].into())
    }
    fn length(&self, path: &str) -> Scan<Option<u64>> {
        Ok(match path {
            PAYLOAD_PATH => Some(self.payload.len() as u64),
            scan::RECOVERY => Some(self.parity.len() as u64),
            _ => None,
        })
    }
    fn read_exact(&self, path: &str, offset: u64, out: &mut [u8]) -> Scan<()> {
        let source = match path {
            PAYLOAD_PATH => &self.payload,
            scan::RECOVERY => &self.parity,
            _ => return Err(scan::Error::Conflict),
        };
        let start = usize::try_from(offset).map_err(|_| scan::Error::Conflict)?;
        let data = source
            .get(start..)
            .and_then(|rest| rest.get(..out.len()))
            .ok_or(scan::Error::Conflict)?;
        out.copy_from_slice(data);
        Ok(())
    }
}

type Entries = Vec<(&'static str, Vec<u8>)>;
struct Seal {
    root: Entries,
    files: Entries,
    repair: Entries,
}

fn reconstruct() -> Result<Seal> {
    let vector = records::parse(include_bytes!(
        "../../../../tests/contracts/recovery-v1.json"
    ))
    .map_err(|_| BAD)?;
    let field = |key: &str| vector.get(key).and_then(|v| v.as_str()).ok_or(BAD);
    let raw = field("identity.json")?.as_bytes();
    if records::digest(raw) != IDENTITY {
        return Err(BAD);
    }
    let identity = records::parse(raw).map_err(|_| BAD)?;
    let pin = |name: &str| {
        identity
            .get("pin")
            .and_then(|p| p.get(name))
            .and_then(|v| v.as_str())
            .ok_or(BAD)
    };
    let pinned = records::Pin {
        vault: records::id(pin("vault")?).map_err(|_| BAD)?,
        model: records::id(pin("model")?).map_err(|_| BAD)?,
        fingerprint: pin("fingerprint")?.into(),
        record: pin("record")?.into(),
        content: pin("content")?.into(),
    };
    let key = identity
        .get("public_key")
        .and_then(|v| v.as_str())
        .ok_or(BAD)?;
    let record = field("model.json")?.as_bytes();
    let signature = field("model.json.sig")?;
    let reference = Reference::new(pinned.vault, key, record, signature, Some(&pinned))?;
    let (pairs, tail) = field("index")?.as_bytes().as_chunks::<2>();
    if !tail.is_empty() || pairs.len() != 200 {
        return Err(BAD);
    }
    let index = pairs
        .iter()
        .map(|pair| {
            u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| BAD)?, 16).map_err(|_| BAD)
        })
        .collect::<Result<Vec<_>>>()?;
    let mut sample = Sample {
        payload: vec![0; 65536],
        parity: vec![0; 131072],
    };
    let mut recovered = Vec::new();
    let rescued = reference.rescue(&sample, &[], Cursor::new(&index), |part| {
        if part.path != PAYLOAD_PATH || part.offset != recovered.len() as u64 {
            return Err(scan::Error::Conflict);
        }
        recovered.extend_from_slice(part.bytes);
        Ok(())
    })?;
    if rescued.reconstructed != 1 || recovered.len() != 65537 {
        return Err(BAD);
    }
    sample.payload = recovered;
    let mut parity = Vec::new();
    let mut rebuilt = Vec::new();
    reference.rebuild(
        &sample,
        &mut parity,
        &mut rebuilt,
        &mut Cursor::new(Vec::new()),
    )?;
    if rebuilt != index || parity != sample.parity {
        return Err(BAD);
    }
    Ok(Seal {
        root: vec![
            ("model.json", record.to_vec()),
            ("model.json.sig", signature.as_bytes().to_vec()),
            ("SHA256SUMS", reference.manifest().sums.as_bytes().to_vec()),
            ("README.txt", field("guide")?.as_bytes().to_vec()),
        ],
        files: vec![("payload", sample.payload)],
        repair: vec![
            ("model.json.copy", record.to_vec()),
            ("model.json.sig.copy", signature.as_bytes().to_vec()),
            ("index.bin", rebuilt),
            ("index.copy.bin", index),
            ("recovery.bin", parity),
        ],
    })
}

// All directory flushes must succeed in this integrated test. The stand-alone
// probes separately classify unsupported operations without granting a pass here.
fn sync(parent: &File, name: &str, held: &File) -> Result {
    let writable = writable(parent, name)?;
    if id(&writable)? != id(held)? || observed(parent, name)? != Some(id(held)?) {
        return Err(BAD);
    }
    private_access(&writable, Scope::Parent)?;
    writable.sync_all()?;
    private_access(held, Scope::Parent)?;
    if observed(parent, name)? != Some(id(held)?) {
        return Err(BAD);
    }
    Ok(())
}

fn plan(parent: &File) -> Result<String> {
    Ok(records::digest(
        format!("restore {IDENTITY} {:?} {UNPUBLISHED} {SAVED}", id(parent)?).as_bytes(),
    ))
}

fn intent(parent: &File) -> Result<Id> {
    let (key, data) = inspect(parent, INTENT)?.ok_or(BAD)?;
    if data != plan(parent)?.as_bytes() {
        return Err(BAD);
    }
    Ok(key)
}

fn child(parent: &File, name: &str) -> Result<File> {
    let dir = reopen(parent, name, DIR | READ_CONTROL)?;
    private_access(&dir, Scope::Parent)?;
    if observed(parent, name)? != Some(id(&dir)?) {
        return Err(BAD);
    }
    Ok(dir)
}

fn check_entries(dir: &File, expected: &Entries, children: &[&str], ids: &mut Vec<Id>) -> Result {
    let mut names = children.to_vec();
    for (name, expected) in expected {
        let (key, data) = members::inspect(dir, name)?.ok_or(BAD)?;
        if data != *expected {
            return Err(BAD);
        }
        ids.push(key);
        names.push(name);
    }
    exact_members(dir, &names)
}

fn binding(root: &File, parent: &File, seal: &Seal, moved: bool) -> Result<String> {
    private_parent(root, parent)?;
    let (current, absent) = if moved {
        (SAVED, UNPUBLISHED)
    } else {
        (UNPUBLISHED, SAVED)
    };
    exact_members(parent, &[LOCK, INTENT, current])?;
    if observed(parent, absent)?.is_some() {
        return Err(BAD);
    }
    let digest = sealed_identity(root, parent, seal, current)?;
    if observed(parent, absent)?.is_some() {
        return Err(BAD);
    }
    exact_members(parent, &[LOCK, INTENT, current])?;
    private_parent(root, parent)?;
    Ok(digest)
}

// Also used to inspect a preserved result when a conflicting sibling
// prohibits reconciliation. Only binding() checks absence of that sibling.
fn sealed_identity(root: &File, parent: &File, seal: &Seal, current: &str) -> Result<String> {
    let dir = child(parent, current)?;
    let files = child(&dir, "files")?;
    let repair = child(&dir, "repair")?;
    let mut ids = vec![
        id(root)?,
        id(parent)?,
        lock_id(parent)?,
        intent(parent)?,
        id(&dir)?,
        id(&files)?,
        id(&repair)?,
    ];
    check_entries(&files, &seal.files, &[], &mut ids)?;
    check_entries(&repair, &seal.repair, &[], &mut ids)?;
    check_entries(&dir, &seal.root, &["files", "repair"], &mut ids)?;
    // Child handles remain usable if a directory was moved while the tree
    // was read. Bind the live names back to the handles before reporting.
    if id(&child(&dir, "files")?)? != id(&files)?
        || id(&child(&dir, "repair")?)? != id(&repair)?
        || id(&child(parent, current)?)? != id(&dir)?
    {
        return Err(BAD);
    }
    Ok(records::digest(format!("{ids:?}").as_bytes()))
}

fn prepare(root: &File, parent: &File, seal: &Seal) -> Result<(Id, String)> {
    let guard = Guard::acquire(parent)?;
    let digest = plan(parent)?;
    let pending = stage(parent, TEMP, digest.as_bytes())?;
    stage_restore(root, parent, seal, &guard, pending, |_| {})
}

#[derive(PartialEq, Eq)]
enum Checkpoint {
    Intent,
    Payload,
}

fn stage_restore(
    root: &File,
    parent: &File,
    seal: &Seal,
    guard: &Guard,
    pending: File,
    checkpoint: impl Fn(Checkpoint),
) -> Result<(Id, String)> {
    let ticket = identity(&pending)?;
    guard.verify(parent)?;
    private_parent(root, parent)?;
    exact_members(parent, &[TEMP, LOCK])?;
    if inspect(parent, TEMP)? != Some((ticket, plan(parent)?.into_bytes())) {
        return Err(BAD);
    }
    arcforge_platform_fs::publish_open_file(&pending, parent, OsStr::new(INTENT))?;
    drop(pending);
    sync(root, "models", parent)?;
    checkpoint(Checkpoint::Intent);
    let check = || {
        private_parent(root, parent)?;
        guard.verify(parent)?;
        if intent(parent)? != ticket || observed(parent, SAVED)?.is_some() {
            return Err(BAD);
        }
        Ok(())
    };
    check()?;
    let dir = windows_acl::create_profile(parent, UNPUBLISHED, CREATE)?;
    check()?;
    let files = windows_acl::create_profile(&dir, "files", CREATE)?;
    check()?;
    let repair = windows_acl::create_profile(&dir, "repair", CREATE)?;
    let mut ids = vec![
        id(root)?,
        id(parent)?,
        guard.key()?,
        ticket,
        id(&dir)?,
        id(&files)?,
        id(&repair)?,
    ];
    for (name, held, entries) in [
        ("files", &files, &seal.files),
        ("repair", &repair, &seal.repair),
    ] {
        for (file, data) in entries {
            check()?;
            if observed(parent, UNPUBLISHED)? != Some(id(&dir)?)
                || observed(&dir, name)? != Some(id(held)?)
            {
                return Err(BAD);
            }
            ids.push(members::identity(&members::stage(held, file, data)?)?);
        }
        sync(&dir, name, held)?;
        if name == "files" {
            checkpoint(Checkpoint::Payload);
        }
    }
    for (file, data) in &seal.root {
        check()?;
        if observed(parent, UNPUBLISHED)? != Some(id(&dir)?) {
            return Err(BAD);
        }
        ids.push(members::identity(&members::stage(&dir, file, data)?)?);
    }
    sync(parent, UNPUBLISHED, &dir)?;
    sync(root, "models", parent)?;
    check()?;
    // Bind creation handles, not just a new inventory collected after writing.
    let expected = records::digest(format!("{ids:?}").as_bytes());
    if binding(root, parent, seal, false)? != expected {
        return Err(BAD);
    }
    Ok((guard.key()?, expected))
}

fn worker_root(suffix: &str) -> Result<Option<File>> {
    let Some(name) = std::env::var_os(ROOT_NAME) else {
        return Ok(None);
    };
    let name = name.to_str().ok_or(BAD)?;
    let token = name
        .strip_prefix("rlq-")
        .and_then(|s| s.strip_suffix(suffix))
        .ok_or(BAD)?;
    records::id(token).map_err(|_| BAD)?;
    let root = open_root(&std::env::temp_dir().join(name))?;
    exact_members(&root, &["models", "stage"])?;
    Ok(Some(root))
}

fn before_cut(expected: &str) -> Result<bool> {
    let mut command = String::new();
    io::stdin().lock().take(80).read_to_string(&mut command)?;
    match command.split_once(' ') {
        Some(("before", digest)) if digest == expected => Ok(true),
        Some(("after", digest)) if digest == expected => Ok(false),
        _ => Err(BAD),
    }
}

fn pending_binding(root: &File, parent: &File, key: Id, ticket: Id) -> Result<String> {
    private_parent(root, parent)?;
    exact_members(parent, &[TEMP, LOCK])?;
    let digest = plan(parent)?;
    if lock_id(parent)? != key
        || inspect(parent, TEMP)? != Some((ticket, digest.as_bytes().to_vec()))
        || inspect(parent, INTENT)?.is_some()
        || observed(parent, UNPUBLISHED)?.is_some()
        || observed(parent, SAVED)?.is_some()
    {
        return Err(BAD);
    }
    let fixture = fingerprint(root, parent, &directory(root, "stage", false)?)?;
    Ok(records::digest(
        format!("{fixture} {digest} {key:?} {ticket:?}").as_bytes(),
    ))
}

#[test]
#[ignore = "only the staging controller supplies the private pending intent"]
fn staging_worker() -> Result {
    let Some(root) = worker_root("-staging")? else {
        return Ok(());
    };
    let parent = reopen(&root, "models", CREATE | READ_CONTROL)?;
    let seal = reconstruct()?;
    let key = lock_id(&parent)?;
    let pending = fs_at::OpenOptions::default()
        .desired_access(FILE_GENERIC_READ | DELETE)
        .create_options(0x40 | 0x0020_0000)
        .follow(false)
        .open_at(&parent, TEMP)?;
    let ticket = identity(&pending)?;
    let expected = pending_binding(&root, &parent, key, ticket)?;
    let cut = if before_cut(&expected)? {
        Checkpoint::Intent
    } else {
        Checkpoint::Payload
    };
    let guard = Guard::reacquire(&parent, key)?;
    if pending_binding(&root, &parent, key, ticket)? != expected {
        return Err(BAD);
    }
    stage_restore(&root, &parent, &seal, &guard, pending, |step| {
        if step == cut {
            std::process::exit(if step == Checkpoint::Intent {
                BEFORE
            } else {
                AFTER
            });
        }
    })?;
    Err(BAD)
}

#[test]
#[ignore = "only the sealed recovery controller supplies the expected identity"]
fn publication_worker() -> Result {
    let Some(root) = worker_root("-restore")? else {
        return Ok(());
    };
    let parent = reopen(&root, "models", CREATE | READ_CONTROL)?;
    let seal = reconstruct()?;
    let key = lock_id(&parent)?;
    let expected = binding(&root, &parent, &seal, false)?;
    let before = before_cut(&expected)?;
    let guard = Guard::reacquire(&parent, key)?;
    let staged = reopen(&parent, UNPUBLISHED, DIR | READ_CONTROL | DELETE)?;
    private_access(&staged, Scope::Parent)?;
    if binding(&root, &parent, &seal, false)? != expected
        || observed(&parent, UNPUBLISHED)? != Some(id(&staged)?)
        || observed(&parent, SAVED)?.is_some()
    {
        return Err(BAD);
    }
    guard.verify(&parent)?;
    if before {
        std::process::exit(BEFORE);
    }
    arcforge_platform_fs::publish_open_file(&staged, &parent, OsStr::new(SAVED))?;
    std::process::exit(AFTER);
}

// The first comparison must precede reacquisition, which rotates the lock
// token. An altered tree is not even eligible for a new writer token.
fn reacquire(
    root: &File,
    parent: &File,
    seal: &Seal,
    moved: bool,
    expected: &str,
    key: Id,
) -> Result<Guard> {
    if binding(root, parent, seal, moved)? != expected {
        return Err(BAD);
    }
    Guard::reacquire(parent, key)
}

fn reconcile_saved(
    root: &File,
    parent: &File,
    seal: &Seal,
    expected: &str,
    key: Id,
    synced: impl Fn(bool),
) -> Result {
    let guard = reacquire(root, parent, seal, true, expected, key)?;
    let flush = |second| -> Result {
        sync(root, "models", parent)?;
        synced(second);
        Ok(())
    };
    promotion_order::recover(
        || {
            guard.verify(parent)?;
            if binding(root, parent, seal, true)? != expected {
                return Err(BAD);
            }
            guard.verify(parent)
        },
        || flush(false),
        || flush(true),
    )
}

#[test]
#[ignore = "only the restore controller supplies the published identity"]
fn recovery_worker() -> Result {
    let Some(root) = worker_root("-restore")? else {
        return Ok(());
    };
    let parent = reopen(&root, "models", CREATE | READ_CONTROL)?;
    let seal = reconstruct()?;
    let key = lock_id(&parent)?;
    let expected = binding(&root, &parent, &seal, true)?;
    let stop_after_second = !before_cut(&expected)?;
    reconcile_saved(&root, &parent, &seal, &expected, key, |second| {
        if second == stop_after_second {
            std::process::exit(if second { AFTER } else { BEFORE });
        }
    })?;
    Err(BAD)
}

#[derive(Clone, Copy)]
enum Change {
    None,
    Bytes,
    Identity,
}

fn changed_payload(
    root: &File,
    parent: &File,
    seal: &Seal,
    moved: bool,
    expected: &str,
    key: Id,
    change: Change,
) -> Result {
    let current = if moved { SAVED } else { UNPUBLISHED };
    let locked = inspect(parent, LOCK)?.ok_or(BAD)?;
    let receipt = inspect(parent, INTENT)?.ok_or(BAD)?;
    let dir = child(parent, current)?;
    let files = reopen(&dir, "files", CREATE | READ_CONTROL)?;
    let original = members::inspect(&files, "payload")?.ok_or(BAD)?;
    let mut file = fs_at::OpenOptions::default()
        .desired_access(FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE)
        .create_options(0x40 | 0x0020_0000)
        .follow(false)
        .open_at(&files, "payload")?;
    if members::identity(&file)? != original.0 {
        return Err(BAD);
    }
    let changed = match change {
        Change::None => return Err(BAD),
        Change::Bytes => {
            let (key, mut data) = original;
            let byte = data.first_mut().ok_or(BAD)?;
            *byte ^= 1;
            file.write_all(&[*byte])?;
            file.sync_all()?;
            drop(file);
            assert_eq!(binding(root, parent, seal, moved), Err(BAD));
            (key, data)
        }
        Change::Identity => {
            // Hold the original outside the inspected tree so NTFS cannot
            // reuse its file ID, and the names inside the seal stay exact.
            let saved = windows_acl::create_profile(root, "held", CREATE)?;
            arcforge_platform_fs::publish_open_file(&file, &saved, OsStr::new("payload"))?;
            drop(file);
            assert!(members::inspect(&saved, "payload")?.as_ref() == Some(&original));
            let replacement = members::stage(&files, "payload", &original.1)?;
            let next = members::identity(&replacement)?;
            assert_ne!(next, original.0);
            drop(replacement);
            // All bytes, names and permissions pass. Only a different
            // object in the original creation inventory can refuse this.
            assert_ne!(binding(root, parent, seal, moved)?, expected);
            (next, original.1)
        }
    };
    assert!(members::inspect(&files, "payload")?.as_ref() == Some(&changed));
    assert_eq!(
        reacquire(root, parent, seal, moved, expected, key).err(),
        Some(BAD)
    );
    assert_eq!(inspect(parent, LOCK)?, Some(locked));
    assert_eq!(inspect(parent, INTENT)?, Some(receipt));
    exact_members(parent, &[LOCK, INTENT, current])?;
    assert_eq!(observed(parent, current)?, Some(id(&dir)?));
    assert_eq!(observed(&dir, "files")?, Some(id(&files)?));
    assert!(members::inspect(&files, "payload")? == Some(changed));
    Ok(())
}

fn interrupted_staging(seal: &Seal, partial: bool) -> Result {
    owned_trial("staging", |path, t| {
        let parent_id = id(&t.destination)?;
        let guard = Guard::acquire(&t.destination)?;
        let key = guard.key()?;
        let pending = stage(&t.destination, TEMP, plan(&t.destination)?.as_bytes())?;
        let ticket = identity(&pending)?;
        let expected = pending_binding(&t.root, &t.destination, key, ticket)?;
        drop((pending, guard, t.destination, t.stage));
        exit_child(path, STAGING_WORKER, &expected, partial)?;
        let root = open_root(path)?;
        let parent = reopen(&root, "models", CREATE | READ_CONTROL)?;
        let locked = inspect(&parent, LOCK)?.ok_or(BAD)?;
        let snapshot = || -> Result<Vec<Id>> {
            private_parent(&root, &parent)?;
            assert_eq!(id(&root)?, id(&t.root)?);
            assert_eq!(id(&parent)?, parent_id);
            assert_eq!(lock_id(&parent)?, key);
            assert_eq!(inspect(&parent, LOCK)?.as_ref(), Some(&locked));
            assert_eq!(intent(&parent)?, ticket);
            assert!(inspect(&parent, TEMP)?.is_none());
            assert!(observed(&parent, SAVED)?.is_none());
            if !partial {
                exact_members(&parent, &[LOCK, INTENT])?;
                assert!(observed(&parent, UNPUBLISHED)?.is_none());
                return Ok(Vec::new());
            }
            exact_members(&parent, &[LOCK, INTENT, UNPUBLISHED])?;
            let dir = child(&parent, UNPUBLISHED)?;
            let files = child(&dir, "files")?;
            let repair = child(&dir, "repair")?;
            exact_members(&dir, &["files", "repair"])?;
            exact_members(&repair, &[])?;
            let mut ids = vec![id(&dir)?, id(&files)?, id(&repair)?];
            check_entries(&files, &seal.files, &[], &mut ids)?;
            Ok(ids)
        };
        let original = snapshot()?;
        // Neither the intent alone nor a complete payload is a usable seal.
        assert_eq!(binding(&root, &parent, seal, false), Err(BAD));
        assert_eq!(
            reacquire(&root, &parent, seal, false, &expected, key).err(),
            Some(BAD)
        );
        assert!(matches!(
            stage(&parent, INTENT, plan(&parent)?.as_bytes()),
            Err(Failure(io::ErrorKind::AlreadyExists, ..))
        ));
        assert_eq!(snapshot()?, original);
        Ok(())
    })
}

// Interrupt reconciliation itself. The two durability steps use the same
// parent for this sibling move. Neither stage creation nor rename is allowed
// on this path, even if a prior recovery worker died without a response.
fn interrupted_recovery(seal: &Seal) -> Result {
    owned_trial("restore", |path, t| {
        let (key, expected) = prepare(&t.root, &t.destination, seal)?;
        let ticket = intent(&t.destination)?;
        drop((t.destination, t.stage));
        exit_child(path, WORKER, &expected, true)?;
        let reopen_verified = || -> Result<(File, File, Vec<u8>)> {
            let root = open_root(path)?;
            let parent = reopen(&root, "models", CREATE | READ_CONTROL)?;
            assert_eq!(id(&root)?, id(&t.root)?);
            assert_eq!(binding(&root, &parent, seal, true)?, expected);
            assert_eq!(intent(&parent)?, ticket);
            let (lock, token) = inspect(&parent, LOCK)?.ok_or(BAD)?;
            assert_eq!(lock, key);
            records::id(std::str::from_utf8(&token).map_err(|_| BAD)?).map_err(|_| BAD)?;
            Ok((root, parent, token))
        };
        let (_, _, mut previous) = reopen_verified()?;
        for second_sync in [false, true] {
            exit_child(path, RECOVERY_WORKER, &expected, second_sync)?;
            let (_, _, token) = reopen_verified()?;
            assert!(token != previous);
            previous = token;
        }
        // Restart twice more from new handles, completing all readback and
        // flush checks each time. Neither restart can consume this plan again.
        for _ in 0..2 {
            let (root, parent, token) = reopen_verified()?;
            assert!(token == previous);
            reconcile_saved(&root, &parent, seal, &expected, key, |_| {})?;
            let (_, _, token) = reopen_verified()?;
            assert!(token != previous);
            previous = token;
            assert!(matches!(
                stage(&parent, INTENT, plan(&parent)?.as_bytes()),
                Err(Failure(io::ErrorKind::AlreadyExists, ..))
            ));
        }

        // A returning stage name makes the outcome ambiguous. Do not take
        // a new writer token, sync, promote or remove either directory.
        let (root, parent, _) = reopen_verified()?;
        let saved = child(&parent, SAVED)?;
        let other = windows_acl::create_profile(&parent, UNPUBLISHED, CREATE)?;
        let sentinel = identity(&stage(&other, "foreign", DATA)?)?;
        let flushed = Cell::new(false);
        assert_eq!(
            reconcile_saved(&root, &parent, seal, &expected, key, |_| flushed.set(true)),
            Err(BAD)
        );
        assert!(!flushed.get());
        assert!(inspect(&parent, LOCK)? == Some((key, previous)));
        assert_eq!(intent(&parent)?, ticket);
        exact_members(&parent, &[INTENT, LOCK, SAVED, UNPUBLISHED])?;
        assert_eq!(observed(&parent, UNPUBLISHED)?, Some(id(&other)?));
        exact_members(&other, &["foreign"])?;
        assert_eq!(inspect(&other, "foreign")?, Some((sentinel, DATA.to_vec())));
        assert_eq!(observed(&parent, SAVED)?, Some(id(&saved)?));
        assert_eq!(sealed_identity(&root, &parent, seal, SAVED)?, expected);
        Ok(())
    })
}

#[test]
fn restart_sealed_restore() -> Result {
    let seal = reconstruct()?;
    interrupted_recovery(&seal)?;
    for partial in [false, true] {
        interrupted_staging(&seal, partial)?;
    }
    for moved in [false, true] {
        for change in [Change::None, Change::Bytes, Change::Identity] {
            owned_trial("restore", |path, t| {
                let (key, expected) = prepare(&t.root, &t.destination, &seal)?;
                drop(t.destination);
                drop(t.stage);
                exit_child(path, WORKER, &expected, moved)?;
                let root = open_root(path)?;
                let parent = reopen(&root, "models", CREATE | READ_CONTROL)?;
                if id(&root)? != id(&t.root)? {
                    return Err(BAD);
                }
                if !matches!(change, Change::None) {
                    // Require the expected baseline before injecting a fault.
                    assert_eq!(binding(&root, &parent, &seal, moved)?, expected);
                    return changed_payload(&root, &parent, &seal, moved, &expected, key, change);
                }
                let guard = reacquire(&root, &parent, &seal, moved, &expected, key)?;
                let verify = || {
                    guard.verify(&parent)?;
                    if binding(&root, &parent, &seal, moved)? != expected {
                        return Err(BAD);
                    }
                    guard.verify(&parent)
                };
                // Same-parent restore. Never repeat a rename, even on pre-commit
                // death. The durable intent blocks reuse in both states.
                if moved {
                    promotion_order::recover(
                        verify,
                        || sync(&root, "models", &parent),
                        || sync(&root, "models", &parent),
                    )?;
                } else {
                    verify()?;
                }
                assert!(matches!(
                    stage(&parent, INTENT, plan(&parent)?.as_bytes()),
                    Err(Failure(io::ErrorKind::AlreadyExists, ..))
                ));
                verify()?;
                let ticket = intent(&parent)?;
                let mut writer = fs_at::OpenOptions::default()
                    .desired_access(FILE_GENERIC_WRITE | READ_CONTROL | FILE_READ_ATTRIBUTES)
                    .create_options(0x40 | 0x0020_0000)
                    .follow(false)
                    .open_at(&parent, INTENT)?;
                if identity(&writer)? != ticket {
                    return Err(BAD);
                }
                writer.write_all(&[b'x'; 64])?;
                writer.sync_all()?;
                assert_eq!(verify(), Err(BAD));
                assert_eq!(inspect(&parent, INTENT)?, Some((ticket, vec![b'x'; 64])));
                Ok(())
            })?;
        }
    }
    Ok(())
}
