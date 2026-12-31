//! Read-only coverage measurement shared by recovery previews and standalone verification.
use super::*;
use std::path::Path;

pub(crate) fn coverage(
    reference: &Reference,
    dir: &Directory,
    check: &Check,
    sources: &[Tree<'_>],
    reader: Option<Pages>,
) -> Result<Vec<scan::WindowDeficit>> {
    if check.report.index_valid.contains(&true) && (check.report.deficit == 0 || sources.is_empty())
    {
        return Ok(check.report.deficit_windows.clone());
    }
    let Some(reader) = reader else {
        return Ok(Vec::new());
    };
    let tree = Tree::open(dir)?;
    let deficit = reference.deficit(&tree, &sources.iter().collect::<Vec<_>>(), reader)?;
    tree.stable()?;
    for source in sources {
        source.stable()?;
    }
    Ok(deficit)
}

pub(crate) fn separate_evidence(
    evidence: &Directory,
    source: &Directory,
    donors: &[(Directory, Check)],
) -> Result<()> {
    evidence.separate(source)?;
    for (dir, _) in donors {
        evidence.separate(dir)?;
    }
    Ok(())
}

impl Proof {
    pub(crate) fn restore_reader(
        &self,
        evidence: &Directory,
        dir: &Directory,
        check: &Check,
        donors: &[(Directory, Check)],
    ) -> Result<Option<Pages>> {
        separate_evidence(evidence, dir, donors)?;
        ensure(
            check.pin == *self.reference.pin()
                && !check.replicas.contains(&Replica::Altered)
                && donors
                    .iter()
                    .all(|(_, c)| c.pin == check.pin && c.replicas == [Replica::Valid; 4]),
        )?;
        if let Some(file) = maybe(evidence.read("index.bin"))? {
            return Pages::new(file).map(Some);
        }
        for (folder, found) in
            std::iter::once((dir, check)).chain(donors.iter().map(|(d, c)| (d, c)))
        {
            for (valid, path) in found.report.index_valid.iter().zip([INDEX, COPY]) {
                if *valid {
                    return page(folder, path)?.ok_or(BAD).map(Some);
                }
            }
        }
        ensure(check.report.differing_files == 0 && check.report.lengths_changed == 0)?;
        Ok(None)
    }

    pub(crate) fn measure_restore(
        &self,
        evidence: &Directory,
        dir: &Directory,
        check: &Check,
        donors: &[(Directory, Check)],
        require_index: bool,
    ) -> Result<Vec<scan::WindowDeficit>> {
        let reader = self.restore_reader(evidence, dir, check, donors)?;
        // A restore can rebuild a missing index from fully verified files.
        // An explicit block measurement needs an authenticated index.
        ensure(!require_index || reader.is_some())?;
        if check.report.index_valid.contains(&true) && check.report.deficit == 0 {
            return Ok(Vec::new());
        }
        let sources = Self::donor_trees(donors, require_index)?;
        coverage(&self.reference, dir, check, &sources, reader)
    }

    fn donor_trees(donors: &[(Directory, Check)], bounded: bool) -> Result<Vec<Tree<'_>>> {
        let mut sources = Vec::new();
        let mut remaining = 64usize << 20;
        for (folder, _) in donors {
            let tree = Tree::open(folder)?;
            if bounded {
                // Bound retained path and stamp data across all donor trees.
                for name in tree.files.keys() {
                    remaining = remaining.checked_sub(name.len() + 256).ok_or(BAD)?;
                }
            }
            sources.push(tree);
        }
        Ok(sources)
    }

    fn test_blocks(
        &self,
        evidence: &Directory,
        dir: &Directory,
        check: &Check,
        donors: &[(Directory, Check)],
    ) -> Result<u64> {
        let reader = self
            .restore_reader(evidence, dir, check, donors)?
            .ok_or(BAD)?;
        let tree = Tree::open(dir)?;
        let copies = Self::donor_trees(donors, true)?;
        // The authenticated index covers every padded data block, including
        // recovered bytes. Discard them without making a file-level SHA claim.
        let result = self.reference.rescue(
            &tree,
            &copies.iter().collect::<Vec<_>>(),
            reader,
            |_| Ok(()),
        )?;
        tree.stable()?;
        for copy in copies {
            copy.stable()?;
        }
        Ok(result.reconstructed)
    }
}

fn fingerprint(dir: &Directory) -> Result<blake3::Hash> {
    let meta = observations(dir)?;
    let tree = Tree::open(dir)?;
    let digest = tree.fingerprint(&meta)?;
    tree.stable()?;
    ensure(observations(dir)? == meta)?;
    Ok(digest)
}

/// Measure remaining per-window shortages using independent evidence. The
/// primary inspection remains separate, even when the combined deficit is zero.
pub fn verify_with_donors(
    model: &Path,
    evidence: &Path,
    expected: &str,
    donors: &[&Path],
) -> Result<(Check, bool, Vec<scan::WindowDeficit>)> {
    let report = verify_group(model, evidence, expected, donors, false, &[], || Ok(()))?;
    Ok((report.check, report.external, report.shortages))
}

pub struct RecoveryTest {
    pub check: Check,
    pub external: bool,
    pub shortages: Vec<scan::WindowDeficit>,
    /// None if coverage was insufficient. A successful trial may need no decoding.
    pub reconstructed_blocks: Option<u64>,
}

/// Try indexed data reconstruction without retaining or writing the result.
pub fn test_recovery(
    model: &Path,
    evidence: &Path,
    expected: &str,
    donors: &[&Path],
) -> Result<RecoveryTest> {
    verify_group(model, evidence, expected, donors, true, &[], || Ok(()))
}

pub(super) struct Selected<'a> {
    pub vault: &'a Directory,
    pub model: &'a Directory,
    pub pin: &'a Pin,
}

pub(super) fn verify_group(
    model: &Path,
    evidence: &Path,
    expected: &str,
    donors: &[&Path],
    trial: bool,
    selected: &[Selected<'_>],
    before_recheck: impl FnOnce() -> Result<()>,
) -> Result<RecoveryTest> {
    ensure(donors.len() <= 32 && (!selected.is_empty() || trial || !donors.is_empty()))?;
    ensure(selected.len() <= donors.len() + 1)?;
    let folder = Directory::absolute(evidence)?;
    for entry in selected {
        entry.vault.separate(&folder)?;
    }
    let proof = Proof::read(&folder)?;
    ensure(expected == proof.identity_sha256)?;
    if let Some(entry) = selected.first() {
        ensure(entry.pin == &proof.pin)?;
    }
    // A backup may live under another vault UUID. The signed record itself
    // must match exactly. restore_reader also checks all four replicas using
    // the independent evidence, never the donor descriptor as authority.
    for donor in selected.iter().skip(1) {
        ensure(
            *donor.pin
                == Pin {
                    vault: donor.pin.vault,
                    ..proof.pin.clone()
                },
        )?;
    }
    let paths = || std::iter::once(model).chain(donors.iter().copied());
    let mut roots = Vec::new();
    for (index, path) in paths().enumerate() {
        let dir = Directory::absolute(path)?;
        // Vault selections precede bare donor folders. Check separation at
        // the vault boundary, including aliases not evident in path text.
        if let Some(entry) = selected.get(index) {
            ensure(entry.model.identity() == dir.identity())?;
        }
        dir.separate(&folder)?;
        for (i, other) in roots.iter().enumerate() {
            dir.separate(other)?;
            if let Some(previous) = selected.get(i) {
                previous
                    .vault
                    .separate(selected.get(index).map_or(&dir, |entry| entry.vault))?;
            }
        }
        roots.push(dir);
    }
    let snapshots = roots.iter().map(fingerprint).collect::<Result<Vec<_>>>()?;
    let mut roots = roots.into_iter();
    let source = roots.next().ok_or(BAD)?;
    let (primary, external) = proof.scan_with_evidence(&source, &folder)?;
    let copies = roots
        .map(|dir| {
            let check = proof.scan(&dir)?;
            Ok((dir, check))
        })
        .collect::<Result<Vec<_>>>()?;
    // Plain verification, including UUID selection, needs no surviving index.
    let shortages = if trial || !copies.is_empty() {
        proof.measure_restore(&folder, &source, &primary, &copies, true)?
    } else {
        Vec::new()
    };
    let reconstructed_blocks = if trial && shortages.is_empty() {
        Some(proof.test_blocks(&folder, &source, &primary, &copies)?)
    } else {
        None
    };
    before_recheck()?;
    let held = || std::iter::once(&source).chain(copies.iter().map(|(d, _)| d));
    for (dir, previous) in held().zip(snapshots) {
        ensure(fingerprint(dir)? == previous)?;
    }
    for (path, dir) in paths().zip(held()) {
        ensure(Directory::absolute(path)?.identity() == dir.identity())?;
    }
    proof.recheck_files(&folder)?;
    ensure(Directory::absolute(evidence)?.identity() == folder.identity())?;
    Ok(RecoveryTest {
        check: primary,
        external,
        shortages,
        reconstructed_blocks,
    })
}

#[test]
fn donor_review_rechecks_all_named_inputs() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::{fs, path::PathBuf};
    // Like the standalone reader fixtures, prefer the runner's long path.
    // Windows TEMP can contain short aliases that exact-name checks reject.
    let base = std::env::var_os("RUNNER_TEMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    #[cfg(unix)]
    let base = base.canonicalize()?;
    let root = base.join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&root)?;
    let source = root.join("primary");
    let donor = root.join("donor");
    let proof = root.join("proof");
    let raw: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tests/contracts/recovery-v1.json"))?;
    let field = |name: &str| raw.get(name).and_then(|v| v.as_str()).ok_or("fixture");
    fs::create_dir(&proof)?;
    for name in [
        "identity.json",
        "model.json",
        "model.json.sig",
        "SHA256SUMS",
        "README.txt",
    ] {
        fs::write(proof.join(name), field(name)?)?;
    }
    let index = field("index")?
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok(u8::from_str_radix(std::str::from_utf8(pair)?, 16)?))
        .collect::<std::result::Result<Vec<_>, Box<dyn std::error::Error>>>()?;
    fs::write(proof.join("index.bin"), index)?;
    for path in [&source, &donor] {
        fs::create_dir_all(path.join("repair"))?;
        fs::create_dir(path.join("files"))?;
        fs::write(path.join("files/payload"), vec![0; 65537])?;
        for name in ["model.json", "model.json.sig"] {
            fs::write(path.join(name), field(name)?)?;
            fs::write(
                path.join("repair").join(format!("{name}.copy")),
                field(name)?,
            )?;
        }
    }
    let digest = records::digest(field("identity.json")?.as_bytes());
    // The signed size is independent of source damage, donors, sparse
    // allocation or even the presence of a payload at this location.
    let estimate = |unit| crate::estimate_restore(&proof, &digest, unit);
    let snapshot = || -> Result<BTreeMap<_, _>> {
        let folder = Directory::absolute(&proof)?;
        let mut map = BTreeMap::new();
        for (name, _) in folder.entries()? {
            let stamp = Stamp::read(&folder.read(&name)?)?;
            map.insert(name, stamp);
        }
        Ok(map)
    };
    let original = snapshot()?;
    for unit in [4096u64, 65536] {
        let budget = estimate(unit)?;
        assert_eq!(budget.unit(), unit);
        assert_eq!(budget.payload_bytes(), 65537);
        // Stage, files and repair, intent, two indexes and scratch.
        let peak = 7 * unit + 65537u64.next_multiple_of(unit) + 131072 + (64 << 20);
        assert_eq!(budget.peak_bytes(), peak);
        assert_eq!(budget.required_bytes(), peak + (2 << 30));
    }
    assert!(estimate(0).is_err());
    assert!(estimate(u64::MAX).is_err());
    for wrong in ["", &"0".repeat(64), &digest.to_ascii_uppercase()] {
        assert!(crate::estimate_restore(&proof, wrong, 4096).is_err());
    }
    assert!(snapshot()? == original);
    let record = proof.join("model.json");
    fs::write(&record, b"{}")?;
    assert!(estimate(4096).is_err());
    fs::write(&record, field("model.json")?)?;
    let mut replaced = false;
    let previous = root.join("held");
    let stale = crate::proof::space::estimate_with(&proof, &digest, 4096, || {
        fs::rename(&record, &previous)?;
        fs::copy(&previous, &record)?;
        replaced = true;
        Ok(())
    });
    assert!(replaced && stale.is_err());
    fs::remove_file(previous)?;
    assert!(estimate(4096).is_ok());
    let intact = || verify_with_donors(&source, &proof, &digest, &[&donor]);
    assert!(intact()?.2.is_empty());
    for trial in [false, true] {
        for file in [
            source.join("files/payload"),
            donor.join("files/payload"),
            donor.join("repair/model.json.copy"),
            proof.join("identity.json"),
        ] {
            let member = file.strip_prefix(&root)?;
            let mut replaced = false;
            let result = verify_group(&source, &proof, &digest, &[&donor], trial, &[], || {
                let old = root.join("previous");
                fs::rename(&file, &old)?;
                fs::copy(&old, &file)?;
                replaced = true;
                Ok(())
            });
            assert!(
                replaced,
                "replacement did not complete for {member:?}: {:?}",
                result.as_ref().err()
            );
            assert!(result.is_err(), "accepted replaced {member:?}");
            fs::remove_file(root.join("previous"))?;
        }
    }
    assert!(intact()?.2.is_empty());
    // Resolve the same seal by its signed ID. Byte-identical replacements
    // after selection still invalidate the captured inventory.
    let vault = root.join("vault");
    let control = vault.join(".reliquary");
    fs::create_dir_all(&control)?;
    let descriptor = control.join("vault.json");
    fs::write(&descriptor, field("vault")?)?;
    let group = vault.join("models/sample");
    fs::create_dir_all(&group)?;
    let model = group.join("5fdf66750b75-original");
    fs::rename(&source, &model)?;
    for file in [descriptor, model.join("model.json")] {
        let drive = inventory::inventory_unconfirmed(&vault)?;
        let id = drive
            .records()
            .first()
            .ok_or("empty")?
            .pin
            .model
            .to_string();
        let verify = || drive.verify_evidence(&id, &proof, &digest, &[&donor], true);
        assert_eq!(verify()?.reconstructed_blocks, Some(0));
        let previous = root.join("previous");
        fs::rename(&file, &previous)?;
        fs::copy(&previous, &file)?;
        assert!(verify().is_err());
        fs::remove_file(previous)?;
    }
    // Keep a distinct donor catalogue live. Replacing its descriptor or
    // selected record with the same bytes must invalidate its prior view.
    let backup = root.join("backup");
    fs::create_dir_all(backup.join(".reliquary"))?;
    let descriptor = backup.join(".reliquary/vault.json");
    fs::write(&descriptor, field("vault")?)?;
    fs::create_dir_all(backup.join("models/other"))?;
    let moved = backup.join("models/other/peer");
    fs::rename(&donor, &moved)?;
    let primary = inventory::inventory_unconfirmed(&vault)?;
    let model_id = primary
        .records()
        .first()
        .ok_or("missing model")?
        .pin
        .model
        .to_string();
    for file in [descriptor, moved.join("model.json")] {
        let peers = [inventory::inventory_unconfirmed(&backup)?];
        let verify =
            || primary.verify_evidence_with_vaults(&model_id, &proof, &digest, &[], &peers, true);
        assert_eq!(verify()?.reconstructed_blocks, Some(0));
        let old = root.join("previous");
        fs::rename(&file, &old)?;
        fs::copy(&old, &file)?;
        assert!(verify().is_err());
        fs::remove_file(old)?;
    }
    drop(primary);
    fs::remove_dir_all(root)?;
    Ok(())
}
