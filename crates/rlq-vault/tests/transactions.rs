#![forbid(unsafe_code)]
#![cfg(unix)]
use rlq_vault::{fsx::*, records::*};
use serde_json::json;
use std::{
    fs::{self, File},
    io::Cursor,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::PathBuf,
    process::Command,
};
use uuid::Uuid;
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn fixture() -> (Temp, Directory) {
    let path = std::env::temp_dir().join(Uuid::now_v7().to_string());
    assert!(fs::DirBuilder::new().mode(0o700).create(&path).is_ok());
    let Ok(file) = File::open(&path) else {
        panic!("temp")
    };
    let Ok(root) = Directory::trusted(file) else {
        panic!("handle")
    };
    (Temp(path), root)
}
type Test = Result<(), Failure>;

#[test]
fn fit_rechecks_earlier_weights_after_later_headers() -> Result<(), Box<dyn std::error::Error>> {
    use rlq_vault::{disk::*, layout::Vault};
    let (temp, root) = fixture();
    let local = root.mkdir("local")?;
    let host = local.local_id(true)?;
    let vault = Vault::create(
        &root,
        "drive",
        "drive",
        &local.identity_key(true)?,
        b"fixture",
    )?;
    let sample: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/contracts/fit-v1.json"))?;
    let hex = sample
        .pointer("/files/model-00002-of-00002.gguf")
        .and_then(|v| v.as_str())
        .ok_or("missing shard")?;
    let data = hex
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok(u8::from_str_radix(std::str::from_utf8(pair)?, 16)?))
        .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;
    for name in ["first", "second"] {
        let src = root.mkdir(name)?;
        src.put_new("weight.gguf", &data)?;
        src.put_new("label", name.as_bytes())?;
        archive(&vault, &local, host, &src, &Inventory::scan(&src)?, name)?;
    }
    let path = temp.0.canonicalize()?.join("drive");
    let drive = rlq_vault::inventory_unconfirmed(&path)?;
    let [first, second] = drive.records() else {
        return Err("expected two records".into());
    };
    let earlier = path
        .join("models")
        .join(&first.location)
        .join("files/weight.gguf");
    let mut visits = 0;
    let result = drive.visit_headers::<Failure>(None, |_, _, headers| {
        headers.gguf("files/weight.gguf", data.len() as u64)?;
        visits += 1;
        if visits == 2 {
            fs::rename(&earlier, temp.0.join("original"))?;
            fs::write(&earlier, &data)?;
        }
        Ok(())
    });
    assert_eq!(visits, 2);
    assert!(result.is_err());
    // A scoped estimate must not open another model's payload.
    fs::hard_link(&earlier, temp.0.join("alias"))?;
    drive.visit_headers::<Failure>(Some(&second.pin.model.to_string()), |entry, _, headers| {
        assert_eq!(entry.pin, second.pin);
        headers.gguf("files/weight.gguf", data.len() as u64)?;
        Ok(())
    })?;
    Ok(())
}

fn event(id: Uuid, host: Uuid, phase: Phase) -> Event {
    Event {
        time: "2026-12-24T00:00:00Z".into(),
        operation: id,
        host,
        phase,
        action: "save".into(),
        caller: "cli".into(),
        inputs: vec![],
        summary: "fixture".into(),
        result: "pending".into(),
        undo: None,
    }
}
#[test]
fn c10_reopen_after_promotion() -> Test {
    let (_tmp, root) = fixture();
    let internal = root.mkdir(".reliquary")?;
    let staging = internal.mkdir("staging")?;
    let journal = internal.mkdir("journal")?;
    let models = root.mkdir("models")?;
    let host = Uuid::now_v7();
    let job = Uuid::now_v7();
    let lock = internal.lock(host)?;
    assert!(internal.lock(host).is_err());
    lock.append(&journal, &event(job, host, Phase::Intent))?;
    let stage = staging.mkdir(&job.to_string())?;
    stage.put_new("test", b"data")?;
    lock.append(&journal, &event(job, host, Phase::Prepared))?;
    let expected = stage.identity();
    staging.promote(&job.to_string(), expected, &models, "saved")?;
    assert!(stage.verify().is_err());
    drop(lock);
    let lock = internal.lock(host)?;
    let mut seen = Vec::new();
    assert!(!replay(
        std::io::BufReader::new(journal.read("2026-12.jsonl")?),
        |e| {
            seen.push(e.phase);
            Ok(())
        }
    )?);
    assert_eq!(seen, [Phase::Intent, Phase::Prepared]);
    assert_eq!(models.child("saved")?.identity(), expected);
    let other = staging.mkdir("other")?;
    assert!(
        staging
            .promote("other", other.identity(), &models, "saved")
            .is_err()
    );
    assert_eq!(models.child("saved")?.identity(), expected);
    lock.append(&journal, &event(job, host, Phase::Promoted))?;
    lock.append(&journal, &event(job, host, Phase::Completed))?;
    assert!(replay(Cursor::new(b"{"), |_| Ok(()))?);
    assert!(replay(Cursor::new(b"broken\n{"), |_| Ok(())).is_err());
    Ok(())
}

#[test]
fn r02_link_and_lock_replacement() -> Test {
    let (tmp, root) = fixture();
    let private = root.mkdir("private")?;
    private.put_new("item", b"abc")?;
    fs::hard_link(tmp.0.join("private/item"), tmp.0.join("outside"))?;
    assert!(private.read("item").is_err());
    symlink("private", tmp.0.join("alias"))?;
    assert!(root.child("alias").is_err());
    let lock = private.lock(Uuid::now_v7())?;
    fs::rename(tmp.0.join("private/lock"), tmp.0.join("private/moved"))?;
    assert!(lock.verify().is_err());
    fs::rename(tmp.0.join("private"), tmp.0.join("original"))?;
    root.mkdir("private")?;
    assert!(private.put_new("bad", b"change").is_err());
    assert!(!tmp.0.join("original/bad").exists());
    assert_eq!(fs::read(tmp.0.join("outside"))?, b"abc");
    Ok(())
}
#[test]
fn f14_v11_r03_independent_read() -> Test {
    let (tmp, root) = fixture();
    let config = root.mkdir("private")?;
    assert!(config.identity_key(false).is_err());
    let identity = config.identity_key(true)?;
    assert_eq!(
        config.identity_key(false)?.public_key(),
        identity.public_key()
    );
    let second = root.mkdir("second")?.identity_key(true)?;
    let Ok(key) = public(&identity.public_key()) else {
        panic!("key")
    };
    let payload = b"preserve";
    let name = "files/café demo";
    let hash = digest(payload);
    let sums = format!("{hash}  {name}\n");
    let vault_id = Uuid::now_v7();
    let mut record = json!({
    "format":1,"id":Uuid::now_v7(),"slug":"demo","name":"Demo","publisher":null,"original_publisher":null,
    "source":{"kind":"folder","saved_at":"2026-12-24T00:00:00Z","repo":null,"revision":null,"requested":null},
    "variant":{"entry":null,"projector":null,"label":"original","purpose":"archive"},
    "licence":{"file":null,"id":null,"allows_sharing":false,"gated":false},
    "files":[{"path":name,"sha256":hash,"size":payload.len(),"role":"weights","publisher_hash":null,"matched_publisher":false}],
    "total_bytes":payload.len(),"model":{},"capabilities":{},"missing":[],"made_by":"Reliquary-ai 0.1.0",
    "repair":{"format":"rlq-rs-1","index_sha256":digest(b"index"),"recovery_sha256":digest(b"repair")},
    "content_id":digest(sums.as_bytes()),"future":{"kept":true}
    });
    let raw = record.to_string();
    let Ok(sig) = identity.sign(raw.as_bytes()) else {
        panic!("signature")
    };
    let Ok(pin) = authenticate(vault_id, &key, raw.as_bytes(), &sig) else {
        panic!("verification")
    };
    assert_eq!(pin.compare(None), Err(Fault::Unconfirmed));
    assert!(pin.compare(Some(&pin)).is_ok());
    assert_eq!(config.local_id(true)?, config.local_id(false)?);
    assert!(config.pin(vault_id, pin.model)?.is_none());
    config.remember(&pin)?;
    assert_eq!(config.pin(vault_id, pin.model)?.as_ref(), Some(&pin));
    let mut replacement = pin.clone();
    replacement.record = digest(b"other");
    assert!(config.remember(&replacement).is_err());
    assert_eq!(
        authenticate(vault_id, &key, format!("{raw} ").as_bytes(), &sig),
        Err(Fault::Authentication)
    );
    let (Ok(other), Ok(signature)) = (public(&second.public_key()), second.sign(raw.as_bytes()))
    else {
        panic!("key")
    };
    assert_eq!(
        authenticate(vault_id, &other, raw.as_bytes(), &signature)
            .and_then(|p| p.compare(Some(&pin))),
        Err(Fault::Conflict)
    );
    let Ok(manifest) = Manifest::read(raw.as_bytes()) else {
        panic!("record")
    };
    assert_eq!(manifest.data, record);
    assert_eq!(manifest.sums, sums);
    assert!(parse(br#"{"x":{"k":1,"k":2}}"#).is_err());
    *record
        .get_mut("total_bytes")
        .ok_or(Failure::io(std::io::ErrorKind::InvalidData))? = json!(42);
    assert!(identity.sign(record.to_string().as_bytes()).is_err());
    root.mkdir("files")?.put_new("café demo", payload)?;
    root.put_new("SHA256SUMS", sums.as_bytes())?;
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = Command::new("shasum");
        c.args(["-a", "256"]);
        c
    } else {
        Command::new("sha256sum")
    };
    assert!(
        cmd.current_dir(&tmp.0)
            .args(["-c", "SHA256SUMS"])
            .output()?
            .status
            .success()
    );
    fs::set_permissions(
        tmp.0.join("private/identity.key"),
        fs::Permissions::from_mode(0o644),
    )?;
    assert!(config.identity_key(true).is_err());
    Ok(())
}
#[test]
fn volume_budget() {
    assert_eq!(
        space([1, 4097], 4096, 2 << 30, false),
        Err(SpaceError::Short(12288))
    );
    assert_eq!(
        space([1 << 32], 4096, u64::MAX, true),
        Err(SpaceError::TooLarge)
    );
    assert_eq!(
        space([u64::MAX], 4096, u64::MAX, false),
        Err(SpaceError::Overflow)
    );
}

#[test]
fn r04_vault_layout_reopens() -> Test {
    use rlq_vault::layout::*;
    let (_tmp, root) = fixture();
    let config = root.mkdir("local")?;
    let identity = config.identity_key(true)?;
    let host = config.local_id(true)?;
    let vault = Vault::create(&root, "vault", "Backup", &identity, b"fixture")?;
    assert!(Vault::create(&root, "vault", "Backup", &identity, b"fixture").is_err());
    let mut guide = String::new();
    std::io::Read::read_to_string(&mut vault.recovery.read("README.txt")?, &mut guide)?;
    assert!(guide.contains("rlq-recover verify") && guide.contains("--evidence"));
    assert!(vault.recovery.read("rlq-recover").is_err());
    let id = vault.id;
    let writer = vault.writer(host)?;
    let (operation, stage) = writer.begin()?;
    assert_eq!(
        writer.locate(operation, &vault.models, "demo")?,
        Location::Staged
    );
    assert!(vault.models.child("demo").is_err());
    let (unit, available) = stage.available()?;
    assert!(unit > 0 && available > 0);
    drop(writer);
    drop(vault);
    let reopened = Vault::open(root.child("vault")?)?;
    assert_eq!(id, reopened.id);
    let writer = reopened.writer(host)?;
    assert_eq!(
        writer.locate(operation, &reopened.models, "demo")?,
        Location::Staged
    );
    Ok(())
}

#[test]
fn refuse_alias_on_disk() -> Test {
    let (_tmp, root) = fixture();
    root.put_new("File", b"value")?;
    assert!(root.read("file").is_err());
    assert!(root.mkdir("FILE").is_err());
    assert!(root.put_new("Ｆile", b"other").is_err());
    assert_eq!(root.read("File")?.metadata()?.len(), 5);
    Ok(())
}

#[test]
fn c10_process_death() -> Test {
    const VAR: &str = "RLQ_TEST_C10_ROOT";
    if let Some(path) = std::env::var_os(VAR) {
        let root = Directory::trusted(File::open(path)?)?;
        let vault = rlq_vault::layout::Vault::open(root.child("vault")?)?;
        let writer = vault.writer(Uuid::now_v7())?;
        let (job, stage) = writer.begin()?;
        stage.put_new("payload", b"fixture bytes")?;
        writer.event(job, Phase::Prepared)?;
        vault
            .staging
            .promote(&job.to_string(), stage.identity(), &vault.models, "fixture")?;
        std::process::exit(79);
    }
    let (tmp, root) = fixture();
    let cfg = root.mkdir("local")?;
    let vault = rlq_vault::layout::Vault::create(
        &root,
        "vault",
        "Demo",
        &cfg.identity_key(true)?,
        b"fixture",
    )?;
    let status = Command::new(std::env::current_exe()?)
        .args(["--exact", "c10_process_death"])
        .env(VAR, &tmp.0)
        .status()?;
    assert_eq!(status.code(), Some(79));
    let month = event(Uuid::now_v7(), Uuid::now_v7(), Phase::Intent);
    let mut name = month;
    name.time = jiff::Timestamp::now().to_string();
    let file = name.month()?;
    for round in 0..2 {
        let writer = vault.writer(cfg.local_id(true)?)?;
        let mut events = Vec::new();
        assert!(!replay(
            std::io::BufReader::new(vault.journal.read(&file)?),
            |e| {
                events.push(e);
                Ok(())
            }
        )?);
        let Some(first) = events.first() else {
            panic!("intent")
        };
        let operation = first.operation;
        assert!(events.iter().all(|e| e.operation == operation));
        assert_eq!(events.len(), 2 + round * 2);
        assert_eq!(
            writer.locate(operation, &vault.models, "fixture")?,
            rlq_vault::layout::Location::NeedsAuthentication
        );
        let mut data = Vec::new();
        std::io::Read::read_to_end(
            &mut vault.models.child("fixture")?.read("payload")?,
            &mut data,
        )?;
        assert_eq!(data, b"fixture bytes");
        if events.last().map(|e| e.phase) == Some(Phase::Prepared) {
            writer.event(operation, Phase::Promoted)?;
            writer.event(operation, Phase::Completed)?;
        }
    }
    Ok(())
}

#[test]
fn higher_reader_refuses_writer() -> Test {
    let (tmp, root) = fixture();
    let cfg = root.mkdir("local")?;
    let vault = rlq_vault::layout::Vault::create(
        &root,
        "vault",
        "Demo",
        &cfg.identity_key(true)?,
        b"fixture",
    )?;
    let path = tmp.0.join("vault/.reliquary/vault.json");
    let mut data = super_record(&fs::read(&path)?)?;
    let Some(map) = data.as_object_mut() else {
        panic!("object")
    };
    map.insert("min_reader".into(), json!(2));
    map.insert("future".into(), json!({"field":true}));
    fs::write(&path, data.to_string())?;
    assert!(vault.unchanged().is_err());
    let read_only = rlq_vault::layout::Vault::open(root.child("vault")?)?;
    assert!(read_only.needs_upgrade());
    assert!(read_only.writer(Uuid::now_v7()).is_err());
    assert!(!tmp.0.join("vault/.reliquary/lock").exists());
    assert_eq!(super_record(&fs::read(&path)?)?, data);
    Ok(())
}
fn super_record(bytes: &[u8]) -> Result<serde_json::Value, Failure> {
    parse(bytes).map_err(|_| Failure::io(std::io::ErrorKind::InvalidData))
}

#[test]
fn f11_disk_seal_check_and_repair() -> Test {
    use rlq_vault::{disk::*, layout::Vault};
    let (tmp, root) = fixture();
    let local = root.mkdir("config")?;
    let identity = local.identity_key(true)?;
    let host = local.local_id(true)?;
    let vault = Vault::create(&root, "drive", "Test", &identity, b"fixture")?;
    let source = root.mkdir("origin")?;
    let bytes = vec![42; 3 * 65536 + 17];
    source.put_new("sample.bin", &bytes)?;
    source.put_new("empty", b"")?;
    let plan = Inventory::scan(&source)?;
    let sealed = archive(&vault, &local, host, &source, &plan, "example")?;
    let model = vault.models.child("example")?.child(&sealed.leaf)?;
    let path = tmp.0.join("drive/models/example").join(&sealed.leaf);
    assert!(inspect(&vault, &local, &model)?.intact());
    assert_eq!(
        archive(&vault, &local, host, &source, &plan, "example")?.pin,
        sealed.pin
    );
    let index = path.join("repair/index.bin");
    let parity = path.join("repair/recovery.bin");
    let original_index = fs::read(&index)?;
    let original_parity = fs::read(&parity)?;
    fs::write(&index, b"broken")?;
    fs::write(&parity, b"short")?;
    let degraded = inspect(&vault, &local, &model)?;
    assert!(!degraded.intact());
    assert!(repair(&vault, &local, host, &model, &degraded)?.intact());
    assert_eq!(fs::read(&index)?, original_index);
    assert_eq!(fs::read(&parity)?, original_parity);
    let file = path.join("files/sample.bin");
    let mut broken = bytes.clone();
    broken
        .get_mut(65534..65538)
        .ok_or(Failure::io(std::io::ErrorKind::InvalidInput))?
        .fill(0);
    fs::write(&file, &broken)?;
    fs::remove_file(path.join("files/empty"))?;
    let damage = inspect(&vault, &local, &model)?;
    assert_eq!(damage.report.damaged_blocks, 2);
    assert_eq!(fs::read(&file)?, broken);
    assert!(repair(&vault, &local, host, &model, &damage)?.intact());
    assert_eq!(fs::read(&file)?, bytes);
    assert_eq!(fs::metadata(path.join("files/empty"))?.len(), 0);
    fs::write(&file, &broken)?;
    let stale = inspect(&vault, &local, &model)?;
    fs::write(&file, vec![0; bytes.len()])?;
    let unrepairable = inspect(&vault, &local, &model)?;
    assert_eq!(unrepairable.report.deficit, 2);
    assert!(repair(&vault, &local, host, &model, &stale).is_err());
    assert!(repair(&vault, &local, host, &model, &unrepairable).is_err());
    assert_eq!(fs::read(&file)?, vec![0; bytes.len()]);
    assert_eq!(fs::read(tmp.0.join("origin/sample.bin"))?, bytes);
    Ok(())
}

#[test]
fn f11_stale_inventory_never_promotes() -> Test {
    use rlq_vault::{disk::*, layout::Vault};
    let (tmp, root) = fixture();
    let local = root.mkdir("config")?;
    let identity = local.identity_key(true)?;
    let host = local.local_id(true)?;
    let vault = Vault::create(&root, "drive", "Test", &identity, b"fixture")?;
    let source = root.mkdir("origin")?;
    source.put_new("x", b"one")?;
    let plan = Inventory::scan(&source)?;
    fs::write(tmp.0.join("origin/x"), b"two")?;
    assert!(archive(&vault, &local, host, &source, &plan, "example").is_err());
    assert_eq!(fs::read_dir(tmp.0.join("drive/models"))?.count(), 0);
    Ok(())
}

#[test]
fn copy_then_restore_with_read_only_donor() -> Test {
    use rlq_vault::{disk::*, layout::Vault};
    let (temp, root) = fixture();
    let local = root.mkdir("local")?;
    let host = local.local_id(true)?;
    let key = local.identity_key(true)?;
    let create = |name| Vault::create(&root, name, name, &key, b"fixture");
    let a = create("first")?;
    let b = create("second")?;
    let c = create("third")?;
    let src = root.mkdir("src")?;
    let data = vec![18; 65536 * 4];
    src.put_new("model.bin", &data)?;
    src.put_new("zero", &[])?;
    let seal = archive(&a, &local, host, &src, &Inventory::scan(&src)?, "sample")?;
    let model = |v: &Vault| v.models.child("sample")?.child(&seal.leaf);
    let original = model(&a)?;
    let check = inspect(&a, &local, &original)?;
    replicate(
        (&a, &original),
        &[],
        &b,
        &local,
        host,
        &check,
        ("sample", &seal.leaf),
    )?;
    let donor = model(&b)?;
    let path = temp
        .0
        .join("first/models/sample")
        .join(&seal.leaf)
        .join("files/model.bin");
    fs::write(&path, [])?;
    let check = inspect(&a, &local, &original)?;
    assert!(
        replicate(
            (&a, &original),
            &[(&b, &donor), (&b, &donor)],
            &c,
            &local,
            host,
            &check,
            ("sample", &seal.leaf)
        )
        .is_err()
    );
    let r = replicate(
        (&a, &original),
        &[(&b, &donor)],
        &c,
        &local,
        host,
        &check,
        ("sample", &seal.leaf),
    )?;
    assert_eq!(r.donor_bytes, 131072);
    assert!(inspect(&c, &local, &model(&c)?)?.intact());
    assert_eq!(fs::read(path)?, Vec::<u8>::new());
    let target = temp.0.join("third/models/sample").join(&seal.leaf);
    assert_eq!(fs::read(target.join("files/model.bin"))?, data);
    assert!(
        Command::new("shasum")
            .args(["-a", "256", "-c", "SHA256SUMS"])
            .current_dir(target)
            .status()?
            .success()
    );
    Ok(())
}

/// Large disk evidence is separate from the in-memory counter regression.
#[test]
#[ignore = "requires 5 GiB disposable capacity and release build"]
fn vector_two_disk_rescue() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use rlq_vault::{disk::*, layout::Vault};
    use std::io::{Seek, SeekFrom, Write};
    let (temp, root) = fixture();
    let local = root.mkdir("local")?;
    let host = local.local_id(true)?;
    let key = local.identity_key(true)?;
    let create = |name| Vault::create(&root, name, name, &key, b"fixture");
    let a = create("first")?;
    let b = create("second")?;
    let c = create("third")?;
    let d = create("negative")?;
    let src = root.mkdir("origin")?;
    let mut state = 5u64;
    let mut buf = [0; 65536];
    let mut file = File::create_new(temp.0.join("origin/model.gguf"))?;
    for _ in 0..4800 {
        for word in buf.chunks_exact_mut(8) {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            word.copy_from_slice(&state.to_le_bytes());
        }
        file.write_all(&buf)?;
    }
    file.sync_all()?;
    drop(file);
    let seal = archive(&a, &local, host, &src, &Inventory::scan(&src)?, "sample")?;
    assert_eq!(
        seal.pin.content,
        "c72014e404a14dc947bbce5b9fe505cc3064c2fed382467986eebeeef27836d8"
    );
    let model = |v: &Vault| v.models.child("sample")?.child(&seal.leaf);
    let path = |name: &str| temp.0.join(name).join("models/sample").join(&seal.leaf);
    let original = model(&a)?;
    let location = ("sample", seal.leaf.as_str());
    replicate(
        (&a, &original),
        &[],
        &b,
        &local,
        host,
        &inspect(&a, &local, &original)?,
        location,
    )?;
    let donor = model(&b)?;
    let wipe = |name: &str, start: u64| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .open(path(name).join("files/model.gguf"))?;
        f.seek(SeekFrom::Start(start * 65536))?;
        for _ in 0..208 {
            f.write_all(&[0; 65536])?;
        }
        f.sync_all()
    };
    wipe("first", 112)?;
    wipe("second", 512)?;
    let ca = inspect(&a, &local, &original)?;
    let cb = inspect(&b, &local, &donor)?;
    assert_eq!((ca.report.deficit, cb.report.deficit), (3, 3));
    assert!(repair(&a, &local, host, &original, &ca).is_err());
    assert!(repair(&b, &local, host, &donor, &cb).is_err());
    let r = replicate(
        (&a, &original),
        &[(&b, &donor)],
        &c,
        &local,
        host,
        &ca,
        location,
    )?;
    assert_eq!((r.donor_bytes, r.reconstructed), (196608, 205));
    assert_eq!(inspect(&a, &local, &original)?, ca);
    assert_eq!(inspect(&b, &local, &donor)?, cb);
    assert!(inspect(&c, &local, &model(&c)?)?.intact());
    assert!(
        Command::new("shasum")
            .args(["-a", "256", "-c", "SHA256SUMS"])
            .current_dir(path("third"))
            .status()?
            .success()
    );
    fs::copy(
        temp.0.join("origin/model.gguf"),
        path("second").join("files/model.gguf"),
    )?;
    wipe("second", 114)?;
    let before = inspect(&b, &local, &donor)?;
    assert!(
        replicate(
            (&a, &original),
            &[(&b, &donor)],
            &d,
            &local,
            host,
            &ca,
            location
        )
        .is_err()
    );
    assert!(d.models.entries()?.is_empty());
    assert_eq!(inspect(&a, &local, &original)?, ca);
    assert_eq!(inspect(&b, &local, &donor)?, before);
    Ok(())
}

#[test]
fn f05_f16_verify_selected_headers_and_revision_collisions() -> Test {
    use rlq_vault::{disk::*, layout::Vault};
    let (_tmp, root) = fixture();
    let cfg = root.mkdir("local")?;
    let vault = Vault::create(&root, "drive", "Test", &cfg.identity_key(true)?, b"fixture")?;
    let host = cfg.local_id(true)?;
    let src = root.mkdir("source")?;
    fn string(data: &mut Vec<u8>, s: &str) {
        data.extend((s.len() as u64).to_le_bytes());
        data.extend(s.as_bytes());
    }
    let mut data = b"GGUF".to_vec();
    data.extend(3u32.to_le_bytes());
    data.extend(1u64.to_le_bytes());
    data.extend(1u64.to_le_bytes());
    string(&mut data, "general.architecture");
    data.extend(8u32.to_le_bytes());
    string(&mut data, "llama");
    string(&mut data, "x");
    data.extend(1u32.to_le_bytes());
    data.extend(2u64.to_le_bytes());
    data.extend(0u32.to_le_bytes());
    data.extend(0u64.to_le_bytes());
    data.resize(data.len().next_multiple_of(32) + 8, 0);
    src.put_new("model", &data)?;
    src.put_new("malformed", b"bad")?;
    let save = |path: &str, physical: &str, hash: String| {
        let inv =
            Inventory::selected(&src, "huggingface", [(path.into(), physical.into())].into())?
                .with_origin(OriginInfo {
                    repo: "a/b".into(),
                    revision: "c".repeat(40),
                    requested: "main".into(),
                    variant: "q4_k_m".into(),
                    licence: None,
                    missing: vec![],
                    evidence: [(path.into(), ("sha256".into(), hash))].into(),
                })?;
        archive(&vault, &cfg, host, &src, &inv, "model")
    };
    assert!(save("bad.gguf", "malformed", digest(b"bad")).is_err());
    assert!(vault.models.entries()?.is_empty());
    let a = save("a.gguf", "model", digest(&data))?;
    let b = save("b.gguf", "model", digest(&data))?;
    let d = vault.models.child("model")?.child(&a.leaf)?;
    let (reference, _) = metadata(&vault, &d)?;
    let record = &reference.manifest().data;
    assert_eq!(
        record.pointer("/variant/purpose").and_then(|v| v.as_str()),
        Some("ready")
    );
    assert_eq!(
        record.pointer("/variant/entry").and_then(|v| v.as_str()),
        Some("files/a.gguf")
    );
    assert_eq!(
        record
            .pointer("/capabilities/chat")
            .and_then(|v| v.as_str()),
        Some("incomplete")
    );
    assert_eq!(a.leaf, "cccccccccccc-q4_k_m");
    assert_ne!(a.leaf, b.leaf);
    assert_eq!(
        save("b.gguf", "model", digest(&data))?.pin.model,
        b.pin.model
    );
    assert_eq!(vault.models.child("model")?.entries()?.len(), 2);
    Ok(())
}

#[test]
fn reader_generation_never_locks_and_detects_reuse() -> Test {
    use rlq_vault::layout::Vault;
    let (tmp, root) = fixture();
    let profile = root.mkdir("profile")?;
    let key = profile.identity_key(true)?;
    let host = profile.local_id(true)?;
    let v = Vault::create(&root, "drive", "test", &key, b"fixture")?;
    let path = tmp.0.canonicalize()?.join("drive");
    let initial = v.generation(&path)?;
    initial.verify()?;
    assert!(!path.join(".reliquary/lock").exists());
    let other = Vault::create(&root, "other", "test", &key, b"fixture")?;
    assert!(initial.verify_vault(&other, &path).is_err());
    assert!(v.generation(&path.with_file_name("other")).is_err());
    let writer = v.writer(host)?;
    assert!(initial.verify().is_err());
    drop(writer);
    let prior = v.generation(&path)?;
    prior.verify()?;
    drop(v.writer(host)?);
    assert!(prior.verify().is_err());
    let fresh = v.generation(&path)?;
    let lock = path.join(".reliquary/lock");
    let bytes = fs::read(&lock)?;
    fs::rename(&lock, path.join("old"))?;
    v.control.put_new("lock", &bytes)?;
    assert!(fresh.verify().is_err());
    fs::remove_file(&lock)?;
    symlink(path.join("old"), &lock)?;
    assert!(v.generation(&path).is_err());
    Ok(())
}

#[test]
fn reader_generation_tracks_activity_under_one_writer() -> Test {
    use rlq_vault::layout::Vault;
    let (tmp, root) = fixture();
    let profile = root.mkdir("profile")?;
    let v = Vault::create(
        &root,
        "drive",
        "test",
        &profile.identity_key(true)?,
        b"fixture",
    )?;
    let path = tmp.0.canonicalize()?.join("drive");
    let tx = v.writer(profile.local_id(true)?)?;
    let lock = Stamp::read(&v.control.read("lock")?)?;
    let empty = v.generation(&path)?;
    tx.record(v.id, Phase::Intent, "engines_repair")?;
    assert!(empty.verify().is_err());
    let pending = v.generation(&path)?;
    pending.verify()?;
    tx.record(v.id, Phase::Completed, "engines_repair")?;
    assert!(pending.verify().is_err());
    assert_eq!(lock, Stamp::read(&v.control.read("lock")?)?);
    tx.verify()?;
    // Corrupt contents remain advisory. Also observe earlier months,
    // including a change when the current month stayed unchanged.
    v.journal.put_new("2001-01.jsonl", b"torn")?;
    let stable = v.generation(&path)?;
    stable.verify()?;
    let journal = path.join(".reliquary/journal");
    let old = journal.join("2001-01.jsonl");
    fs::write(&old, b"longer torn")?;
    assert!(stable.verify().is_err());
    let before = v.generation(&path)?;
    fs::rename(&old, path.join("saved"))?;
    v.journal.put_new("2001-01.jsonl", b"longer torn")?;
    assert!(before.verify().is_err());
    let before = v.generation(&path)?;
    fs::rename(&journal, path.join("saved-journal"))?;
    v.control.mkdir("journal")?;
    assert!(before.verify().is_err());
    assert!(v.generation(&path).is_err());
    Ok(())
}

#[test]
fn reader_generation_refuses_unsafe_or_excessive_journal_entries() -> Test {
    use rlq_vault::layout::Vault;
    let (tmp, root) = fixture();
    let profile = root.mkdir("profile")?;
    let v = Vault::create(
        &root,
        "drive",
        "test",
        &profile.identity_key(true)?,
        b"fixture",
    )?;
    let path = tmp.0.canonicalize()?.join("drive");
    let journal = path.join(".reliquary/journal");
    let outside = tmp.0.join("outside");
    fs::write(&outside, b"private")?;
    let file = journal.join("2000-01.jsonl");
    symlink(&outside, &file)?;
    assert!(v.generation(&path).is_err());
    fs::remove_file(&file)?;
    fs::hard_link(&outside, &file)?;
    assert!(v.generation(&path).is_err());
    fs::remove_file(&file)?;
    assert_eq!(fs::read(outside)?, b"private");
    for i in 0..1024 {
        fs::write(
            journal.join(format!("{}-{:02}.jsonl", 1900 + i / 12, 1 + i % 12)),
            b"",
        )?;
    }
    let before = v.generation(&path)?;
    fs::write(journal.join("2026-12.jsonl"), b"")?;
    assert!(before.verify().is_err());
    assert!(v.generation(&path).is_err());
    assert!(!path.join(".reliquary/lock").exists());
    Ok(())
}

#[test]
fn contention_reports_only_vault_acquisitions() -> Test {
    use rlq_vault::layout::Vault;
    let (_tmp, root) = fixture();
    let profile = root.mkdir("profile")?;
    let host = profile.local_id(true)?;
    let v = Vault::create(
        &root,
        "drive",
        "test",
        &profile.identity_key(true)?,
        b"fixture",
    )?;
    let _private = profile.lock(host)?;
    assert!(matches!(
        profile.lock(host),
        Err(Failure(std::io::ErrorKind::WouldBlock, None, None))
    ));
    let observe = || match v.writer(host) {
        Err(Failure(std::io::ErrorKind::WouldBlock, Some(info), None)) => Ok(info),
        _ => Err(Failure::io(std::io::ErrorKind::InvalidData)),
    };
    let guard = v.writer(host)?;
    let first = observe()?;
    assert_eq!(first, observe()?);
    drop(guard);
    let _next = v.writer(host)?;
    assert_ne!(first.owner, observe()?.owner);
    Ok(())
}

#[test]
fn writer_requires_valid_host_and_matching_event_before_creation() -> Test {
    let (_tmp, root) = fixture();
    let dir = root.mkdir("control")?;
    let journal = dir.mkdir("journal")?;
    assert!(dir.lock(Uuid::nil()).is_err());
    assert_eq!(dir.entries()?, [("journal".into(), true)]);
    let host = Uuid::now_v7();
    let guard = dir.lock(host)?;
    assert!(
        guard
            .append(
                &journal,
                &event(Uuid::now_v7(), Uuid::now_v7(), Phase::Intent)
            )
            .is_err()
    );
    assert!(journal.entries()?.is_empty());
    guard.append(&journal, &event(Uuid::now_v7(), host, Phase::Intent))?;
    guard.verify()
}

#[test]
fn writer_rejects_same_inode_owner_changes_before_journal_append() -> Test {
    use rlq_vault::layout::Vault;
    use std::os::unix::fs::{FileExt, MetadataExt};
    for truncate in [false, true] {
        let (tmp, root) = fixture();
        let local = root.mkdir("local")?;
        let host = local.local_id(true)?;
        let v = Vault::create(
            &root,
            "vault",
            "Backup",
            &local.identity_key(true)?,
            b"fixture",
        )?;
        let path = tmp.0.join("vault/.reliquary");
        let lock = path.join("lock");
        let writer = v.writer(host)?;
        let operation = Uuid::now_v7();
        writer.event(operation, Phase::Intent)?;
        let entries = v.journal.entries()?;
        let [(name, false)] = entries.as_slice() else {
            panic!("expected one journal")
        };
        let journal = path.join("journal").join(name);
        let before = fs::read(&journal)?;
        let file = fs::OpenOptions::new().write(true).open(&lock)?;
        let original = file.metadata()?;
        let bytes = fs::read(&lock)?;
        let record = parse(&bytes).map_err(|_| Failure::io(std::io::ErrorKind::InvalidData))?;
        assert_eq!(record.get("host"), Some(&json!(host)));
        if truncate {
            file.set_len(0)?;
        } else {
            let instance = record
                .get("instance")
                .and_then(|value| value.as_str())
                .filter(|value| id(value).is_ok())
                .ok_or(Failure::io(std::io::ErrorKind::InvalidData))?;
            let offset = bytes
                .windows(instance.len())
                .position(|part| part == instance.as_bytes())
                .ok_or(Failure::io(std::io::ErrorKind::InvalidData))?;
            file.write_all_at(Uuid::now_v7().to_string().as_bytes(), offset as u64)?;
            assert_eq!(file.metadata()?.len(), original.len());
            assert!(parse(&fs::read(&lock)?).is_ok());
        }
        file.sync_all()?;
        assert_eq!(fs::metadata(&lock)?.ino(), original.ino());
        assert_ne!(fs::read(&lock)?, bytes);
        assert!(writer.verify().is_err());
        assert!(writer.event(operation, Phase::Prepared).is_err());
        assert_eq!(v.journal.entries()?, entries);
        assert_eq!(fs::read(&journal)?, before);
    }
    Ok(())
}

#[test]
fn writer_reacquisition_rotates_instance_for_same_host() -> Test {
    use rlq_vault::layout::Vault;
    let (tmp, root) = fixture();
    let local = root.mkdir("local")?;
    let host = local.local_id(true)?;
    let v = Vault::create(
        &root,
        "vault",
        "Backup",
        &local.identity_key(true)?,
        b"fixture",
    )?;
    let instance = || {
        let bytes = fs::read(tmp.0.join("vault/.reliquary/lock"))?;
        let bad = Failure::io(std::io::ErrorKind::InvalidData);
        let record = parse(&bytes).map_err(|_| bad)?;
        assert_eq!(record.get("host"), Some(&json!(host)));
        id(record
            .get("instance")
            .and_then(|value| value.as_str())
            .ok_or(bad)?)
        .map_err(|_| bad)
    };
    let first = v.writer(host)?;
    let previous = instance()?;
    drop(first);
    assert_eq!(instance()?, previous);
    let next = v.writer(local.local_id(false)?)?;
    let current = instance()?;
    assert_ne!(previous, current);
    next.event(Uuid::now_v7(), Phase::Intent)?;
    next.verify()?;
    assert_eq!(instance()?, current);
    Ok(())
}

#[test]
fn writer_refuses_exposed_layout_before_creating_or_replacing_lock() -> Test {
    use rlq_vault::layout::Vault;
    let (tmp, root) = fixture();
    let local = root.mkdir("local")?;
    let key = local.identity_key(true)?;
    let host = local.local_id(true)?;
    let v = Vault::create(&root, "vault", "Backup", &key, b"fixture")?;
    let path = tmp.0.join("vault");
    let lock = path.join(".reliquary/lock");
    for relative in [
        "",
        ".reliquary",
        ".reliquary/journal",
        ".reliquary/staging",
        ".reliquary/state",
        ".reliquary/trash",
        "models",
        "recovery",
    ] {
        let folder = path.join(relative);
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o770))?;
        let opened = Vault::open(root.child("vault")?)?;
        assert!(opened.writer(host).is_err(), "{relative}");
        assert!(!lock.exists());
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
    }
    let writer = v.writer(host)?;
    let before = fs::read(&lock)?;
    fs::set_permissions(&lock, fs::Permissions::from_mode(0o666))?;
    assert!(writer.verify().is_err());
    assert!(writer.begin().is_err());
    assert!(v.journal.entries()?.is_empty() && v.staging.entries()?.is_empty());
    drop(writer);
    assert!(v.writer(host).is_err());
    assert_eq!(fs::read(&lock)?, before);
    fs::set_permissions(&lock, fs::Permissions::from_mode(0o600))?;
    let writer = v.writer(host)?;
    fs::set_permissions(
        path.join(".reliquary/journal"),
        fs::Permissions::from_mode(0o777),
    )?;
    assert!(writer.event(Uuid::now_v7(), Phase::Intent).is_err());
    assert!(v.journal.entries()?.is_empty());
    fs::set_permissions(
        path.join(".reliquary/journal"),
        fs::Permissions::from_mode(0o700),
    )?;
    writer.event(Uuid::now_v7(), Phase::Intent)?;
    let entries = v.journal.entries()?;
    let [(name, false)] = entries.as_slice() else {
        panic!("missing journal")
    };
    let journal = path.join(".reliquary/journal").join(name);
    let before = fs::read(&journal)?;
    fs::set_permissions(&journal, fs::Permissions::from_mode(0o644))?;
    assert!(writer.event(Uuid::now_v7(), Phase::Intent).is_err());
    assert_eq!(fs::read(&journal)?, before);
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires an empty private disposable Linux exFAT directory and native TMPDIR"]
fn linux_exfat_vault_roundtrip() -> Test {
    use rlq_vault::{disk::*, layout::Vault};
    let location =
        std::env::var_os("RLQ_TEST_EXFAT").ok_or(Failure::io(std::io::ErrorKind::InvalidInput))?;
    let path = PathBuf::from(location);
    let parent = Directory::absolute(&path)?;
    assert!(parent.entries()?.is_empty());
    assert!(parent.require_local_write().is_err());
    parent.require_vault_mount()?;
    let (_tmp, root) = fixture();
    let local = root.mkdir("config")?;
    let host = local.local_id(true)?;
    let key = local.identity_key(true)?;
    let name = Uuid::now_v7().to_string();
    let vault = Vault::create(&parent, &name, "Portable", &key, b"fixture")?;
    assert!(vault.root.require_local_write().is_err());
    assert!(vault.root.identity_key(true).is_err());
    assert!(vault.root.local_id(true).is_err());
    assert!(vault.root.lock(host).is_err());
    assert!(vault.staging.engine_file(&"a".repeat(64)).is_err());
    assert!(vault.staging.entries()?.is_empty());
    let writer = vault.writer(host)?;
    assert!(vault.writer(host).is_err());
    drop(writer);
    let source = root.mkdir("origin")?;
    let bytes = vec![42; 3 * 65536 + 17];
    source.put_new("sample.bin", &bytes)?;
    let plan = Inventory::scan(&source)?;
    let sealed = archive(&vault, &local, host, &source, &plan, "example")?;
    drop(vault);
    let vault = Vault::open(parent.child(&name)?)?;
    let model = vault.models.child("example")?.child(&sealed.leaf)?;
    assert!(inspect(&vault, &local, &model)?.intact());
    assert!(model.read_path("files/SAMPLE.BIN").is_err());
    let file = path
        .join(&name)
        .join("models/example")
        .join(&sealed.leaf)
        .join("files/sample.bin");
    let mut damaged = bytes.clone();
    *damaged
        .first_mut()
        .ok_or(Failure::io(std::io::ErrorKind::InvalidInput))? = 0;
    fs::write(&file, damaged)?;
    let review = inspect(&vault, &local, &model)?;
    assert!(!review.intact());
    assert!(repair(&vault, &local, host, &model, &review)?.intact());
    assert_eq!(fs::read(&file)?, bytes);
    // Leave the disposable vault for post-run inspection. Never recursively
    // remove a path supplied by the host.
    Ok(())
}
