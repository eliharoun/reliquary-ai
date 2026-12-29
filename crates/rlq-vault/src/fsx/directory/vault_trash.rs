//! A vault can only be purged from an application trash slot.
//! All paths come from a no-follow walk, never from a saved deletion list.
use super::*;
use std::collections::BTreeMap;

// The archive layout adds three directory names above files/. A path
// which exceeds the ordinary traversal budget must fit that exact layout
// and the original payload bounds. Never relax the general path API.
fn member_path(path: &str, folder: bool) -> bool {
    let count = path.split('/').count();
    let max = paths::PAYLOAD_DEPTH - usize::from(folder);
    if count <= max && paths::valid(path) {
        return true;
    }
    let mut parts = path.splitn(4, '/');
    let (Some(root), Some(group), Some(leaf), Some(inner)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    matches!(
        (root, group),
        ("models", _) | (".reliquary", "trash" | "staging")
    ) && paths::component(group)
        && paths::component(leaf)
        && inner.starts_with("files/")
        && paths::valid(inner)
        && count <= max + 4
}

#[test]
fn only_payloads_receive_the_archive_prefix_allowance() {
    let deep = "d/".repeat(63) + "data";
    for prefix in [
        "models/group/leaf",
        ".reliquary/trash/item",
        ".reliquary/staging/job",
    ] {
        let file = format!("{prefix}/files/{deep}");
        assert!(member_path(&file, false));
        assert!(!member_path(&file, true));
        assert!(!member_path(&format!("{file}/more"), false));
        assert!(!member_path(&format!("{prefix}/repair/{deep}"), false));
    }
    for prefix in [
        "other/a/b",
        "models/../leaf",
        ".reliquary/state/job",
        "models/g/CON",
    ] {
        assert!(!member_path(&format!("{prefix}/files/{deep}"), false));
    }
    let long = format!(
        "models/a/b/files/{}{}",
        ("d".repeat(255) + "/").repeat(15),
        "x".repeat(250)
    );
    assert!(member_path(&long, false));
    assert!(!member_path(&(long + "x"), false));
}

#[derive(Default, serde::Serialize)]
pub struct VaultTree {
    files: BTreeMap<String, Stamp>,
    dirs: BTreeMap<String, Object>,
}
impl VaultTree {
    fn visit(&mut self, root: &Directory, prefix: &str, depth: u8) -> Result<()> {
        ensure(usize::from(depth) < paths::PAYLOAD_DEPTH + 4)?;
        root.controlled()?;
        for (name, folder) in root.entries()? {
            let path = format!("{prefix}{name}");
            ensure(self.files.len() + self.dirs.len() < 100_000 && member_path(&path, folder))?;
            if folder {
                ensure(depth == 0 || name != ".reliquary")?;
                let child = root.child(&name)?;
                self.dirs.insert(path.clone(), child.identity());
                self.visit(&child, &format!("{path}/"), depth + 1)?;
            } else {
                let f = root.read(&name)?;
                let m = f.metadata()?;
                // Finder adds 0644 metadata inside private vault directories.
                // Review and stamp it like every other file, without changing
                // its permissions or following links.
                let finder = name == ".DS_Store" && m.mode() & 0o7777 == 0o644;
                ensure(
                    m.uid() == rustix::process::geteuid().as_raw()
                        && (m.mode() & 0o077 == 0 || finder),
                )?;
                self.files.insert(path, Stamp::read(&f)?);
            }
        }
        root.verify()
    }
    pub fn entries(&self) -> Result<BTreeMap<String, String>> {
        let mut result = BTreeMap::new();
        for (name, obj) in &self.dirs {
            result.insert(
                name.clone(),
                crate::records::digest(&serde_json::to_vec(obj).map_err(|_| INVALID)?),
            );
        }
        for (name, obj) in &self.files {
            result.insert(
                name.clone(),
                crate::records::digest(&serde_json::to_vec(obj).map_err(|_| INVALID)?),
            );
        }
        Ok(result)
    }
    /// The durable trash ticket identifies the writer record across metadata
    /// changes. Plan review and unlink still compare complete, current stamps.
    pub fn ticket_entries(
        &self,
        root: &Directory,
        host: uuid::Uuid,
        prior: Option<&BTreeMap<String, String>>,
    ) -> Result<BTreeMap<String, String>> {
        const LOCK: &str = ".reliquary/lock";
        let mut entries = self.entries()?;
        let Some(stamp) = self.files.get(LOCK) else {
            return Ok(entries);
        };
        let control = root.child(".reliquary")?;
        let f = control.read("lock")?;
        control.check_private_file("lock", &f)?;
        ensure(Stamp::read(&f)? == *stamp && (1..=4096).contains(&stamp.len))?;
        let mut bytes = Vec::new();
        (&f).take(4097).read_to_end(&mut bytes)?;
        ensure(bytes.len() as u64 == stamp.len && Stamp::read(&f)? == *stamp)?;
        control.check_private_file("lock", &f)?;
        let (owner, _, _) = contention::writer_record(&bytes)?;
        ensure(owner == host)?;
        use crate::records::digest;
        let stable = Stamp {
            changed: stamp.modified,
            ..*stamp
        };
        if let Some(old) = prior.and_then(|map| map.get(LOCK)) {
            // Older tickets stored the complete stamp just after writing the
            // lock, when ctime and mtime normally coincided. Keep inode,
            // device, length and modification time pinned on that path.
            if entries.get(LOCK) == Some(old)
                || (stamp.changed > stamp.modified
                    && digest(&serde_json::to_vec(&stable).map_err(|_| INVALID)?) == *old)
            {
                entries.insert(LOCK.into(), old.clone());
                return Ok(entries);
            }
        }
        let key =
            serde_json::to_vec(&("vault-lock-v2", stable, digest(&bytes))).map_err(|_| INVALID)?;
        entries.insert(LOCK.into(), digest(&key));
        Ok(entries)
    }
    pub fn sizes(&self) -> impl Iterator<Item = (&str, u64)> {
        self.files.iter().map(|(name, s)| (name.as_str(), s.len))
    }
}
impl Directory {
    pub fn vault_tree(&self) -> Result<VaultTree> {
        let mut tree = VaultTree::default();
        tree.visit(self, "", 0)?;
        Ok(tree)
    }
    pub fn trash_lock(&self) -> Result<ExclusiveFile> {
        let control = self.child(".reliquary")?;
        control.controlled()?;
        let f = control.open("lock", OFlags::RDWR)?;
        control.check_private_file("lock", &f)?;
        ExclusiveFile::acquire(f)
    }
    pub fn purge_vault(
        &self,
        mut reviewed: VaultTree,
        verify: impl Fn() -> Result<()>,
    ) -> Result<()> {
        let (parent, name) = self.parent.as_ref().ok_or(INVALID)?;
        crate::records::id(name.strip_prefix("rlq-trash-").ok_or(INVALID)?).map_err(|_| INVALID)?;
        let _guard = parent.creation_lock()?;
        ensure(self.vault_tree()?.entries()? == reviewed.entries()?)?;
        // Invalidate the vault before releasing its writer lock or dropping data.
        if let Some(stamp) = reviewed.files.remove(".reliquary/vault.json") {
            let control = self.child(".reliquary")?;
            let file = control.read("vault.json")?;
            verify()?;
            control.controlled()?;
            ensure(Stamp::read(&file)? == stamp)?;
            control.same("vault.json", &file)?;
            fs::unlinkat(&control.file, "vault.json", AtFlags::empty())?;
            control.file.sync_all()?;
        }
        self.unlink_members(
            &reviewed.files,
            &reviewed.dirs,
            |_| verify(),
            |path| {
                ensure(member_path(path, true))?;
                path.split('/')
                    .try_fold(self.copy_handle()?, |dir, name| dir.child(name))
            },
        )?;
        // Like vault creation, the containing directory can be a volume root.
        verify()?;
        self.controlled()?;
        ensure(self.entries()?.is_empty())?;
        parent.require_vault_mount()?;
        parent.same(name, &self.file)?;
        fs::unlinkat(&parent.file, name.as_str(), AtFlags::REMOVEDIR)?;
        parent.file.sync_all()?;
        Ok(())
    }
}
