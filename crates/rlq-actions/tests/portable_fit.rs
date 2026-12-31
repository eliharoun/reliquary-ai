#![cfg(any(unix, windows))]
use rlq_actions::{ChatInput, Fault, SuppliedDevice, portable_fit};
use std::{fs, path::PathBuf};

#[test]
fn f21_connected_estimates_are_never_trust_or_measurements()
-> Result<(), Box<dyn std::error::Error>> {
    let base = std::env::var_os("RUNNER_TEMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    #[cfg(unix)]
    let base = base.canonicalize()?;
    let root = base.join(uuid::Uuid::now_v7().to_string());
    let dir = root.join("models/sample/archive");
    fs::create_dir_all(root.join(".reliquary"))?;
    fs::create_dir_all(dir.join("files"))?;
    let sample: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/contracts/fit-v1.json"))?;
    let field = |name: &str| sample.get(name).and_then(|v| v.as_str()).ok_or("fixture");
    fs::write(root.join(".reliquary/vault.json"), field("vault")?)?;
    fs::write(dir.join("model.json"), field("model")?)?;
    fs::write(dir.join("model.json.sig"), field("sig")?)?;
    let run = |context| portable_fit(&root, Some("sample"), Some("16GB Mac"), Some(context), None);
    assert!(run(512).is_err());
    for (name, hex) in sample
        .get("files")
        .and_then(|v| v.as_object())
        .ok_or("files")?
    {
        let data = hex
            .as_str()
            .ok_or("bytes")?
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| Ok(u8::from_str_radix(std::str::from_utf8(pair)?, 16)?))
            .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;
        fs::write(dir.join("files").join(name), data)?;
    }
    let result = run(512).map_err(|_| "fit")?;
    let [row] = result.estimates.as_slice() else {
        return Err("one variant".into());
    };
    assert!(result.hypothetical && !result.measured && result.hardware.unified);
    assert!(matches!(row.chat_input, ChatInput::Unconfirmed));
    assert_eq!(row.weight_files, 2);
    let estimate = row.estimate.as_ref().ok_or("estimate")?;
    assert_eq!((estimate.weights_bytes, estimate.context), (712, 512));
    assert!(matches!(run(8192), Err(Fault::ContextExceeded(_))));
    assert!(matches!(run(0), Err(Fault::Invalid)));
    let mut input = b"2, 8192, 4096\n".as_slice();
    let report = portable_fit(
        &root,
        None,
        Some("dedicated + 32GB"),
        None,
        Some(SuppliedDevice {
            id: "nvidia2",
            placement: None,
            input: &mut input,
        }),
    )
    .map_err(|_| "device")?;
    assert_eq!(report.hardware.graphics_free_bytes, Some(4096 << 20));
    assert!(report.hypothetical && !report.measured);
    let shard = dir.join("files/model-00002-of-00002.gguf");
    let alias = root.join("linked");
    fs::hard_link(&shard, &alias)?;
    assert!(run(512).is_err());
    fs::remove_file(&alias)?;
    let drive = rlq_vault::inventory_unconfirmed(&root)?;
    // Replacing a shard during the final runtime check invalidates the
    // entire report, even if the replacement contains identical bytes.
    let mut rechecked = false;
    let changed = drive.visit_headers_checked::<rlq_vault::fsx::Failure>(
        None,
        |_, _, headers| {
            headers.gguf("files/model-00002-of-00002.gguf", 356)?;
            Ok(())
        },
        || {
            fs::rename(&shard, &alias)?;
            fs::copy(&alias, &shard)?;
            rechecked = true;
            Ok(())
        },
    );
    assert!(rechecked && changed.is_err());
    drop(drive);
    let drive = rlq_vault::inventory_unconfirmed(&root)?;
    let mut visited = false;
    let changed = drive.visit_headers::<rlq_vault::fsx::Failure>(None, |_, _, headers| {
        headers.gguf("files/model-00002-of-00002.gguf", 356)?;
        fs::write(&shard, b"GGUF")?;
        visited = true;
        Ok(())
    });
    assert!(visited && changed.is_err());
    drop(drive);
    assert!(run(512).is_err());
    fs::remove_dir_all(root)?;
    Ok(())
}
