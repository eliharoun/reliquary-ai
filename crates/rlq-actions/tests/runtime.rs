#![forbid(unsafe_code)]
#![cfg(unix)]
use rlq_actions::{Context, Fault};
use rlq_engine::archive::stored::{SourcePlan, StagePlan};
use rlq_vault::{fsx::Directory, layout::Vault};

const KEY: &str = "ed25519:rpiELS7o7vDCYbcic0caIWZD51vd/p6rpl64r3lPjjc=";
macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!("../../rlq-engine/src/archive/stored/", $name)).as_slice()
    };
}
#[test]
fn signed_source_and_targets() -> Result<(), Fault> {
    let tmp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = uuid::Uuid::now_v7().to_string();
    let parent = Directory::absolute(&tmp)?.mkdir(&name)?;
    let path = tmp.join(name);
    let home = parent.mkdir("home")?;
    let vault = Vault::create(
        &parent,
        "vault",
        "test",
        &home.identity_key(true)?,
        b"inert",
    )?;
    let version = "v1.2.3";
    let dir = vault
        .root
        .mkdir("engines")?
        .mkdir("llama.cpp")?
        .mkdir(version)?;
    let source = parent.mkdir("input")?;
    source.put_new("source.json", fixture!("source/source.json"))?;
    source.put_new("source.json.sig", fixture!("source/source.json.sig"))?;
    source.put_new("source.tar.gz", fixture!("source/source.tar.gz"))?;
    SourcePlan::review(&source, version, KEY)
        .and_then(|plan| plan.stage(&dir))
        .map_err(|_| Fault::Damage)?;
    for (target, asset, manifest, sig, body) in [
        (
            "macos-arm64-metal",
            "llama-v1.2.3-bin-macos-arm64.tar.gz",
            fixture!("stage/tar.json"),
            fixture!("source/tar.sig"),
            fixture!("stage/tar.bin"),
        ),
        (
            "windows-x64-cpu",
            "llama-v1.2.3-bin-win-cpu-x64.zip",
            fixture!("stage/zip.json"),
            fixture!("source/zip.sig"),
            fixture!("stage/zip.bin"),
        ),
    ] {
        let input = source.mkdir(target)?;
        input.put_new("engine.json", manifest)?;
        input.put_new("engine.json.sig", sig)?;
        input.put_new(asset, body)?;
        let item = StagePlan::review(&input, &vault.staging, version, target, KEY)
            .and_then(|plan| plan.stage())
            .map_err(|_| Fault::Damage)?;
        vault
            .staging
            .promote(&item.name, item.directory.identity(), &dir, target)?;
    }
    let cx = Context::new(path.join("home"), path.join("vault"), true)?;
    let report = cx.engines(false, Some(KEY))?;
    let entry = report.pointer("/engine_versions/0").ok_or(Fault::Damage)?;
    assert_eq!(
        entry
            .pointer("/source/recovery_verified")
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    let items = entry
        .get("inventories")
        .and_then(|v| v.as_array())
        .ok_or(Fault::Damage)?;
    assert_eq!(items.len(), 2);
    assert!(
        items
            .iter()
            .all(|i| i.get("recovery_verified").and_then(|v| v.as_bool()) == Some(true))
    );
    let archive = path.join("vault/engines/llama.cpp/v1.2.3/source.tar.gz");
    std::fs::write(archive, b"bad").map_err(|_| Fault::Storage)?;
    assert!(cx.engines(false, Some(KEY)).is_err());
    std::fs::remove_dir_all(path).map_err(|_| Fault::Storage)
}
