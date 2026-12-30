use super::*;
use rlq_vault::fsx::Stamp;
use serde_json::Value;

const PREFIX: &str = "manifests/registry.ollama.ai/reliquary/";
const MODEL: &str = "application/vnd.ollama.image.model";
const LIMIT: usize = 64 * 1024;

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

fn descriptor(layer: &Value) -> Result<(&str, &str, u64)> {
    let media = layer.get("mediaType").and_then(Value::as_str).ok_or(BAD)?;
    let hash = layer
        .get("digest")
        .and_then(Value::as_str)
        .and_then(|s| s.strip_prefix("sha256:"))
        .ok_or(BAD)?;
    let size = layer.get("size").and_then(Value::as_u64).ok_or(BAD)?;
    ensure(!media.is_empty() && media.bytes().all(|b| b.is_ascii_graphic()) && digest(hash))?;
    Ok((media, hash, size))
}

pub fn ollama_receipt_path(item: &str) -> bool {
    item.strip_prefix(PREFIX)
        .and_then(|s| s.strip_suffix("/latest"))
        .is_some_and(|id| records::id(id).is_ok())
}

/// Compare only the declarations in a local Reliquary tag. This hint does
/// not inspect any blob. Always use observe_weight before relying on a match.
pub fn ollama_weight_hint(root: &Directory, item: &str, sha256: &str, size: u64) -> Result<bool> {
    ensure(ollama_receipt_path(item))?;
    ensure(size > 0 && digest(sha256))?;
    root.verify()?;
    let file = root.read_path(item)?;
    let stamp = Stamp::read(&file)?;
    ensure(stamp.len <= LIMIT as u64)?;
    let mut raw = Vec::new();
    (&file).take(stamp.len).read_to_end(&mut raw)?;
    ensure(raw.len() as u64 == stamp.len)?;
    let doc = records::parse(&raw).map_err(|_| BAD)?;
    ensure(doc.get("schemaVersion").and_then(Value::as_u64) == Some(2))?;
    let (config, _, _) = descriptor(doc.get("config").ok_or(BAD)?)?;
    ensure(config != MODEL)?;
    let mut model = None;
    for layer in doc.get("layers").and_then(Value::as_array).ok_or(BAD)? {
        let (media, hash, bytes) = descriptor(layer)?;
        if media == MODEL {
            ensure(bytes > 0 && model.is_none())?;
            model = Some((hash, bytes));
        }
    }
    let declared = model.ok_or(BAD)?;
    ensure(Stamp::read(&file)? == stamp && Stamp::read(&root.read_path(item)?)? == stamp)?;
    root.verify()?;
    Ok(declared == (sha256, size))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use uuid::Uuid;

    #[test]
    fn hints_read_only_one_bounded_manifest_and_never_need_blobs() -> Result<()> {
        let tmp = std::env::temp_dir().canonicalize()?;
        let name = Uuid::now_v7().to_string();
        let root = Directory::absolute(&tmp)?.mkdir(&name)?;
        let tags = root
            .mkdir("manifests")?
            .mkdir("registry.ollama.ai")?
            .mkdir("reliquary")?;
        let store = |id: &str, bytes: &[u8]| -> Result<String> {
            tags.mkdir(id)?.put_new("latest", bytes)?;
            Ok(format!("{PREFIX}{id}/latest"))
        };
        let hash = records::digest(b"weight");
        let config = records::digest(b"{}");
        let raw = format!(
            r#"{{"schemaVersion":2,"config":{{"mediaType":"config","digest":"sha256:{config}","size":2}},"layers":[{{"mediaType":"{MODEL}","digest":"sha256:{hash}","size":6}}]}}"#
        );
        let mut padded = raw.as_bytes().to_vec();
        padded.resize(LIMIT, b' ');
        let id = "0191fabc-1234-789a-8abc-000000000001";
        let item = store(id, &padded)?;
        let hint = |item: &str| ollama_weight_hint(&root, item, &hash, 6);
        assert!(hint(&item)?);
        assert!(!ollama_weight_hint(&root, &item, &config, 2)?);
        assert!(!ollama_weight_hint(&root, &item, &hash, 7)?);
        assert!(ollama_weight_hint(&root, &item, &hash.to_uppercase(), 6).is_err());
        assert!(observe_weight(&root, "ollama", Some(&item), &hash).is_err());
        padded.push(b' ');
        assert!(hint(&store(&Uuid::now_v7().to_string(), &padded)?).is_err());
        for invalid in [
            id.to_uppercase(),
            id.replace("-789a-", "-489a-"),
            id.replace("-8abc-", "-0abc-"),
        ] {
            // A case-insensitive filesystem can resolve the uppercase spelling.
            if invalid != id.to_uppercase() {
                store(&invalid, raw.as_bytes())?;
            }
            assert!(hint(&format!("{PREFIX}{invalid}/latest")).is_err());
        }
        for invalid in [
            item.replace("registry.ollama.ai", "registry.example"),
            item.replace("/latest", "/other"),
            item.replace(id, &format!("../reliquary/{id}")),
        ] {
            assert!(matches!(
                hint(&invalid),
                Err(Failure(io::ErrorKind::InvalidData, ..))
            ));
        }
        std::fs::remove_dir_all(tmp.join(name))?;
        Ok(())
    }

    #[test]
    fn hints_refuse_duplicate_fields_ambiguous_models_and_malformed_layers() -> Result<()> {
        let tmp = std::env::temp_dir().canonicalize()?;
        let name = Uuid::now_v7().to_string();
        let root = Directory::absolute(&tmp)?.mkdir(&name)?;
        let tags = root
            .mkdir("manifests")?
            .mkdir("registry.ollama.ai")?
            .mkdir("reliquary")?;
        let hash = records::digest(b"weight");
        let layer = |media, size: Value| json!({"mediaType":media,"digest":format!("sha256:{hash}"),"size":size});
        let model = layer(MODEL, json!(6));
        let config = layer("config", json!(6));
        let document =
            |layers: Value| json!({"schemaVersion":2,"config":config,"layers":layers}).to_string();
        let valid = document(json!([model]));
        for invalid in [
            valid.replace(r#""size":6"#, r#""size":6,"size":6"#),
            valid.replace(&hash, &hash.to_uppercase()),
            valid.replace("sha256:", "sha1:"),
            valid.replace(r#""schemaVersion":2"#, r#""schemaVersion":1"#),
            document(json!([model, model])),
            document(json!([layer(
                "application/vnd.ollama.image.adapter",
                json!(6)
            )])),
            document(json!([model, {}])),
            document(json!([layer(MODEL, json!("6"))])),
            document(json!([layer(MODEL, json!(0))])),
            document(json!([])),
        ] {
            let id = Uuid::now_v7().to_string();
            tags.mkdir(&id)?.put_new("latest", invalid.as_bytes())?;
            assert!(ollama_weight_hint(&root, &format!("{PREFIX}{id}/latest"), &hash, 6).is_err());
        }
        std::fs::remove_dir_all(tmp.join(name))?;
        Ok(())
    }
}
