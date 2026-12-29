//! Keep independent outputs and vaults outside other managed trees. A
//! damaged or unregistered vault cannot be ruled out by consulting a catalogue.
use super::*;

const RESERVED: &[&str] = &[
    ".reliquary",
    "model.json",
    "model.json.sig",
    "identity.key",
    "host.id",
    "drives.json",
    "tails.json",
];
const REPAIR: &[&str] = &[
    "model.json.copy",
    "model.json.sig.copy",
    "index.bin",
    "index.copy.bin",
    "recovery.bin",
];

// Compare names only. Never open a potential identity, payload or signature.
// Read each ancestor once rather than listing it separately for every marker.
fn markers(
    folder: &File,
    names: &[&str],
    mut observe: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    for item in fs::Dir::read_from(folder)? {
        let item = item?;
        let name = item.file_name().to_str().map_err(|_| INVALID)?;
        let key;
        let folded = if name.is_ascii() {
            name
        } else {
            key = paths::comparison_key(name);
            &key
        };
        ensure(!names.iter().any(|n| folded.eq_ignore_ascii_case(n)))?;
        observe(folded)?;
    }
    Ok(())
}

fn child_markers(parent: &File, name: &str, names: &[&str]) -> Result<()> {
    let dir = File::from(fs::openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    markers(&dir, names, |_| Ok(()))?;
    let current = fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
    let held = fs::fstat(&dir)?;
    ensure(current.st_dev == held.st_dev && current.st_ino == held.st_ino)
}

fn check(folder: &File) -> Result<()> {
    let mut start = false;
    let mut recovery = false;
    let mut repair = false;
    let mut identity = false;
    let mut sums = false;
    markers(folder, RESERVED, |name| {
        if name.eq_ignore_ascii_case("repair") {
            ensure(name == "repair" && !repair)?;
            repair = true;
        }
        start |= name.eq_ignore_ascii_case("START-HERE.txt");
        recovery |= name.eq_ignore_ascii_case("recovery");
        identity |= name.eq_ignore_ascii_case("identity.json");
        sums |= name.eq_ignore_ascii_case("SHA256SUMS");
        Ok(())
    })?;
    ensure(!(identity && sums))?;
    if repair {
        child_markers(folder, "repair", REPAIR)?
    }
    if start && recovery {
        child_markers(folder, "recovery", &["VERIFY-WINDOWS.txt"])?
    }
    Ok(())
}

impl Directory {
    /// A vault already has its own markers. Check only its enclosing folders.
    pub fn require_vault_location(&self) -> Result<()> {
        self.verify()?;
        self.walk_ancestors(|dir, id| {
            if id == self.identity() {
                Ok(())
            } else {
                check(dir)
            }
        })?;
        self.verify()
    }

    /// Called for the held parent, never for the completed output itself.
    pub fn require_restore_location(&self, leaf: &str) -> Result<()> {
        ensure(paths::component(leaf))?;
        // Do not let publication itself create a marker. For example, an
        // indexed evidence export named repair would create repair/index.bin.
        let key = paths::comparison_key(leaf);
        ensure(
            !RESERVED.contains(&key.as_str())
                && !matches!(key.as_str(), "repair" | "identity.json" | "sha256sums"),
        )?;
        self.verify()?;
        self.walk_ancestors(|dir, _| check(dir))?;
        self.verify()
    }
}

#[test]
fn restore_location_protects_damaged_trees_without_following_markers() -> Result<()> {
    use std::os::unix::fs::symlink;
    let root = std::env::temp_dir()
        .canonicalize()?
        .join(uuid::Uuid::now_v7().to_string());
    let nested = root.join("private").join("output");
    std::fs::create_dir_all(&nested)?;
    let parent = Directory::absolute(&nested)?;
    let check = || parent.require_restore_location("new");
    check()?;
    for leaf in ["Repair", "identity.json", "SHA256SUMS"] {
        assert!(parent.require_restore_location(leaf).is_err());
    }
    for name in RESERVED {
        assert!(
            parent
                .require_restore_location(&name.to_uppercase())
                .is_err()
        );
        let marker = root.join(name.to_uppercase());
        symlink("absent", &marker)?;
        assert!(check().is_err());
        std::fs::remove_file(marker)?;
    }
    std::fs::create_dir(root.join(".reliquary"))?;
    assert!(check().is_err());
    std::fs::remove_dir(root.join(".reliquary"))?;
    let repair = root.join("repair");
    symlink("private", &repair)?;
    assert!(check().is_err());
    std::fs::remove_file(&repair)?;
    std::fs::create_dir(&repair)?;
    for name in REPAIR {
        let marker = repair.join(name);
        std::fs::write(&marker, [])?;
        assert!(check().is_err());
        std::fs::remove_file(marker)?;
    }
    check()?;
    std::fs::create_dir(root.join("recovery"))?;
    std::fs::write(root.join("START-HERE.txt"), [])?;
    std::fs::write(root.join("recovery/VERIFY-WINDOWS.txt"), [])?;
    assert!(check().is_err());
    std::fs::remove_dir_all(root)?;
    Ok(())
}
