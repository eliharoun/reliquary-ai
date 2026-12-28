//! A signed description cannot establish that a particular tool ran.
use super::{Fault, Result, Value, hex, number, require, string};
use rlq_model::Role;
use std::{collections::BTreeMap, fmt::Write};

/// Borrow evidence only from the parent inventory. No output directory
/// can substitute its own licences or model cards.
pub struct QuantizationEvidence<'a> {
    parent: &'a str,
    sizes: Vec<(&'a str, u64)>,
    hashes: BTreeMap<&'a str, &'a str>,
}
impl super::Manifest {
    /// Compare authenticated manifests. The caller still verifies both trees,
    /// tensor layouts and snapshots. This never authenticates a tool invocation.
    pub fn verify_quantized_child(&self, child: &Self) -> Result<()> {
        let source = child.data.get("source").ok_or(Fault::Invalid)?;
        require(
            string(source, "kind")? == "derived"
                && string(source, "parent_content_id")? == string(&self.data, "content_id")?
                && string(&child.data, "id")? != string(&self.data, "id")?,
        )?;
        let original = self
            .data
            .get("licence")
            .and_then(Value::as_object)
            .ok_or(Fault::Invalid)?;
        let retained = child
            .data
            .get("licence")
            .and_then(Value::as_object)
            .ok_or(Fault::Invalid)?;
        require(
            original
                .iter()
                .filter(|(k, _)| *k != "allows_sharing")
                .eq(retained.iter().filter(|(k, _)| *k != "allows_sharing"))
                && retained.get("allows_sharing").and_then(Value::as_bool) == Some(false),
        )?;
        let evidence = self.quantization_evidence()?;
        let parent_files = self
            .data
            .get("files")
            .and_then(Value::as_array)
            .ok_or(Fault::Invalid)?;
        let child_files = child
            .data
            .get("files")
            .and_then(Value::as_array)
            .ok_or(Fault::Invalid)?;
        // Signed records sort paths. Compare complete entries, including Git
        // blob or publisher evidence which is outside the content digest.
        require(
            parent_files
                .iter()
                .filter(|f| {
                    matches!(
                        f.get("role").and_then(Value::as_str),
                        Some("card" | "licence")
                    )
                })
                .eq(child_files
                    .iter()
                    .filter(|f| f.get("path").and_then(Value::as_str) != Some("files/model.gguf"))),
        )?;
        let entry = child_files
            .iter()
            .find(|f| f.get("path").and_then(Value::as_str) == Some("files/model.gguf"))
            .ok_or(Fault::Invalid)?;
        require(
            evidence.projected_content_id(string(entry, "sha256")?)?
                == string(&child.data, "content_id")?,
        )
    }

    pub fn quantization_evidence(&self) -> Result<QuantizationEvidence<'_>> {
        let mut sizes = Vec::new();
        let mut hashes = BTreeMap::new();
        let licence = self.data.pointer("/licence/file").and_then(Value::as_str);
        let files = self
            .data
            .get("files")
            .and_then(Value::as_array)
            .ok_or(Fault::Invalid)?;
        for item in files {
            let path = string(item, "path")?;
            let rel = path.strip_prefix("files/").ok_or(Fault::Invalid)?;
            let role = rlq_model::role(rel, None);
            let declared = string(item, "role")?;
            if licence == Some(path) {
                require(role == Role::Licence)?;
            }
            if matches!(role, Role::Licence | Role::Card) || matches!(declared, "licence" | "card")
            {
                require(declared == role.label())?;
                sizes.push((rel, number(item, "size")?));
                require(hashes.insert(rel, string(item, "sha256")?).is_none())?;
            }
        }
        require(crate::paths::payload_set(
            hashes.keys().copied().chain(["model.gguf"]),
        ))?;
        Ok(QuantizationEvidence {
            parent: string(&self.data, "content_id")?,
            sizes,
            hashes,
        })
    }
}
impl<'a> QuantizationEvidence<'a> {
    pub fn sizes(&self) -> &[(&'a str, u64)] {
        &self.sizes
    }

    /// Project only the content identity. The candidate is neither signed
    /// nor evidence of a successful conversion.
    pub fn projected_content_id(&self, output: &str) -> Result<String> {
        require(hex(output, 64))?;
        let mut hashes = self.hashes.clone();
        require(hashes.insert("model.gguf", output).is_none())?;
        let mut sums = String::new();
        for (path, hash) in hashes {
            writeln!(sums, "{hash}  files/{path}").map_err(|_| Fault::Invalid)?;
        }
        super::validate_sums(sums.as_bytes())?;
        let id = super::digest(sums.as_bytes());
        require(id != self.parent)?;
        Ok(id)
    }
}

fn exact(data: &Value, keys: &[&str]) -> Result<()> {
    let object = data.as_object().ok_or(Fault::Invalid)?;
    require(object.len() == keys.len() && keys.iter().all(|k| object.contains_key(*k)))
}

pub(super) fn validate(
    data: &Value,
    source: &Value,
    variant: &Value,
    licence: &Value,
    files: &[Value],
) -> Result<()> {
    exact(
        source,
        &[
            "kind",
            "saved_at",
            "repo",
            "revision",
            "requested",
            "parent_content_id",
            "transformation",
            "tool",
            "settings",
        ],
    )?;
    let parent = string(source, "parent_content_id")?;
    require(
        hex(parent, 64)
            && parent != string(data, "content_id")?
            && string(source, "transformation")? == "quantize"
            && ["repo", "revision", "requested"]
                .iter()
                .all(|k| source.get(k).is_some_and(Value::is_null))
            && data.get("publisher").is_some_and(Value::is_null),
    )?;
    let tool = source.get("tool").ok_or(Fault::Invalid)?;
    exact(tool, &["name", "version", "sha256"])?;
    let build = string(tool, "version")?
        .strip_prefix('b')
        .ok_or(Fault::Invalid)?;
    require(
        string(tool, "name")? == "llama-quantize"
            && hex(string(tool, "sha256")?, 64)
            && (1..=10).contains(&build.len())
            && !build.starts_with('0')
            && build.bytes().all(|b| b.is_ascii_digit()),
    )?;
    let settings = source.get("settings").ok_or(Fault::Invalid)?;
    exact(settings, &["target_size_bytes"])?;
    let target = number(settings, "target_size_bytes")?;
    const ENTRY: &str = "files/model.gguf";
    require(
        string(variant, "purpose")? == "ready"
            && string(variant, "entry")? == ENTRY
            && variant.get("projector").is_some_and(Value::is_null)
            && data.pointer("/model/format").and_then(Value::as_str) == Some("gguf")
            && licence.get("allows_sharing").and_then(Value::as_bool) == Some(false)
            && licence.get("gated").is_some_and(Value::is_boolean),
    )?;
    // The common reader has already checked unique paths and every reference.
    for file in files {
        let path = string(file, "path")?;
        let role = rlq_model::role(path.strip_prefix("files/").ok_or(Fault::Invalid)?, None);
        require(string(file, "role")? == role.label())?;
        if path == ENTRY {
            require(
                role == Role::Weights
                    && (1..=target).contains(&number(file, "size")?)
                    && file.get("publisher_hash").is_some_and(Value::is_null),
            )?;
        } else {
            require(matches!(role, Role::Card | Role::Licence))?;
        }
        if licence.get("file").and_then(Value::as_str) == Some(path) {
            require(role == Role::Licence)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{Identity, Manifest, SigningKey, Uuid, authenticate, digest};
    use super::Fault;
    use serde_json::{Value, json};

    fn fixture() -> Value {
        let hash = digest(b"test");
        let content = digest(format!("{hash}  files/model.gguf\n").as_bytes());
        json!({
            "format":1,"id":Uuid::now_v7(),"slug":"test","name":"test","made_by":"test",
            "publisher":null,"original_publisher":null,
            "source":{"kind":"derived","saved_at":"2026-01-01T00:00:00Z",
                "repo":null,"requested":null,"revision":null,
                "parent_content_id":digest(b"parent"),"transformation":"quantize",
                "tool":{"name":"llama-quantize","version":"b1234","sha256":digest(b"tool")},
                "settings":{"target_size_bytes":4}},
            "variant":{"purpose":"ready","label":"test","entry":"files/model.gguf","projector":null},
            "licence":{"file":null,"allows_sharing":false,"gated":true},
            "files":[{"path":"files/model.gguf","sha256":hash,"size":4,"role":"weights",
                "publisher_hash":null,"matched_publisher":false}],
            "model":{"format":"gguf"},"capabilities":{},"missing":[],
            "repair":{"format":"rlq-rs-1","index_sha256":hash,"recovery_sha256":hash},
            "content_id":content,"total_bytes":4
        })
    }

    #[test]
    fn parent_match_requires_more_than_content_identity() -> super::Result<()> {
        let parent = Manifest::read(fixture().to_string().as_bytes())?;
        let mut record = fixture();
        let hash = digest(b"new");
        *record
            .pointer_mut("/source/parent_content_id")
            .ok_or(Fault::Invalid)? = parent.data.get("content_id").ok_or(Fault::Invalid)?.clone();
        *record
            .pointer_mut("/files/0/sha256")
            .ok_or(Fault::Invalid)? = json!(hash);
        *record.pointer_mut("/files/0/size").ok_or(Fault::Invalid)? = json!(3);
        *record.pointer_mut("/total_bytes").ok_or(Fault::Invalid)? = json!(3);
        *record.pointer_mut("/content_id").ok_or(Fault::Invalid)? = json!(
            parent
                .quantization_evidence()?
                .projected_content_id(&hash)?
        );
        let verify = |value: &Value| -> super::Result<()> {
            let child = Manifest::read(value.to_string().as_bytes())?;
            parent.verify_quantized_child(&child)
        };
        verify(&record)?;
        for (key, value) in [
            ("/id", parent.data.get("id").ok_or(Fault::Invalid)?.clone()),
            ("/source/parent_content_id", json!(digest(b"other"))),
            ("/licence/gated", json!(false)),
            ("/source/kind", json!("folder")),
        ] {
            let mut changed = record.clone();
            *changed.pointer_mut(key).ok_or(Fault::Invalid)? = value;
            let child = Manifest::read(changed.to_string().as_bytes())?;
            assert!(parent.verify_quantized_child(&child).is_err(), "{key}");
        }
        Ok(())
    }

    #[test]
    fn projected_evidence_rejects_conflicts() -> super::Result<()> {
        let mut parent = Manifest::read(fixture().to_string().as_bytes())?;
        let evidence = parent.quantization_evidence()?;
        assert!(evidence.projected_content_id(&digest(b"test")).is_err());
        assert!(evidence.projected_content_id("missing").is_err());
        *parent
            .data
            .pointer_mut("/licence/file")
            .ok_or(Fault::Invalid)? = json!("files/model.gguf");
        assert!(parent.quantization_evidence().is_err());
        *parent
            .data
            .pointer_mut("/licence/file")
            .ok_or(Fault::Invalid)? = Value::Null;
        *parent
            .data
            .pointer_mut("/files/0/role")
            .ok_or(Fault::Invalid)? = json!("card");
        assert!(parent.quantization_evidence().is_err());
        *parent
            .data
            .pointer_mut("/files/0/path")
            .ok_or(Fault::Invalid)? = json!("files/MODEL.GGUF/README.md");
        assert!(parent.quantization_evidence().is_err());
        Ok(())
    }

    #[test]
    fn signature_binds_the_claim_even_when_content_is_identical() -> super::Result<()> {
        let signer = Identity(SigningKey::from_bytes(&[7; 32]));
        let key = signer.0.verifying_key();
        let vault = Uuid::now_v7();
        let mut record = fixture();
        let raw = record.to_string();
        let signature = signer.sign(raw.as_bytes())?;
        let original = authenticate(vault, &key, raw.as_bytes(), &signature)?;
        *record
            .pointer_mut("/source/tool/version")
            .ok_or(Fault::Invalid)? = json!("b1235");
        let changed = record.to_string();
        assert!(authenticate(vault, &key, changed.as_bytes(), &signature).is_err());
        let other = authenticate(
            vault,
            &key,
            changed.as_bytes(),
            &signer.sign(changed.as_bytes())?,
        )?;
        assert_eq!(original.content, other.content);
        assert!(other.compare(Some(&original)).is_err());
        Ok(())
    }

    #[test]
    fn refuse_ambiguous_or_misleading_claims() -> super::Result<()> {
        for (path, value) in [
            (
                "/source/parent_content_id",
                fixture().get("content_id").ok_or(Fault::Invalid)?.clone(),
            ),
            ("/source/parent_content_id", json!("unknown")),
            ("/source/tool/version", json!("../../bin")),
            ("/source/tool/name", json!("python")),
            ("/source/tool/sha256", json!("F".repeat(64))),
            (
                "/source/settings",
                json!({"target_size_bytes":4,"args":["--unsafe"]}),
            ),
            ("/source/settings/target_size_bytes", json!(3)),
            ("/source/repo", json!("maker/model")),
            ("/source/transformation", json!("convert")),
            ("/licence/allows_sharing", json!(true)),
            ("/licence/file", json!("files/model.gguf")),
            ("/variant/projector", json!("files/model.gguf")),
            ("/files/0/role", json!("card")),
        ] {
            let mut record = fixture();
            *record.pointer_mut(path).ok_or(Fault::Invalid)? = value;
            assert!(
                Manifest::read(record.to_string().as_bytes()).is_err(),
                "{path}"
            );
        }
        let mut record = fixture();
        *record
            .pointer_mut("/files/0/publisher_hash")
            .ok_or(Fault::Invalid)? = json!({"algorithm":"sha256","value":digest(b"test")});
        *record
            .pointer_mut("/files/0/matched_publisher")
            .ok_or(Fault::Invalid)? = json!(true);
        assert!(Manifest::read(record.to_string().as_bytes()).is_err());
        Ok(())
    }
}
