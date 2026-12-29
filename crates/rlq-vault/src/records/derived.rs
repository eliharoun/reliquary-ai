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

    /// The exact payload-relative name, without the archive's files/ prefix.
    pub fn hash(&self, path: &str) -> Result<&'a str> {
        self.hashes.get(path).copied().ok_or(Fault::Invalid)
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

#[cfg(any(target_os = "macos", test))]
pub(crate) struct DerivedRecord<'a> {
    pub build: &'a str,
    pub executable: &'a str,
    pub target: u64,
    pub bytes: u64,
    pub sha256: &'a str,
    pub parity: &'a str,
    pub index: &'a str,
    pub facts: &'a rlq_model::Facts,
}

#[cfg(any(target_os = "macos", test))]
impl super::Manifest {
    /// Build the exact bytes to sign after supervised conversion and sealing.
    /// No paths, arbitrary parent metadata, tool output or chat proof are copied.
    pub(crate) fn quantized_record(&self, record: DerivedRecord<'_>) -> Result<Vec<u8>> {
        use serde_json::json;
        let facts = record.facts;
        require(
            facts.split.is_none()
                && facts.split_tensors.is_none()
                && facts.quantization_version == Some(2)
                && rlq_model::role("model.gguf", Some(facts)) == Role::Weights
                && (1..=record.target).contains(&record.bytes),
        )?;
        let evidence = self.quantization_evidence()?;
        let content = evidence.projected_content_id(record.sha256)?;
        let slug = string(&self.data, "slug")?;
        let mut licence = self.data.get("licence").cloned().ok_or(Fault::Invalid)?;
        let fields = licence.as_object_mut().ok_or(Fault::Invalid)?;
        // Do not propagate unknown extensions or path-like text from another
        // signer. A licence we cannot preserve safely stops the operation.
        require(
            fields
                .keys()
                .all(|key| matches!(key.as_str(), "id" | "file" | "gated" | "allows_sharing")),
        )?;
        let mut missing = vec!["publisher"];
        match fields.get("id") {
            Some(Value::String(id)) => require(crate::paths::component(id))?,
            None | Some(Value::Null) => missing.push("licence"),
            _ => return Err(Fault::Invalid),
        }
        fields.insert("allows_sharing".into(), Value::Bool(false));
        for (kind, present) in [("tokenizer", facts.tokenizer), ("template", facts.template)] {
            if !present {
                missing.push(kind);
            }
        }
        let chat = if facts.tokenizer && facts.template {
            "unknown"
        } else {
            "incomplete"
        };
        let parent_files = self
            .data
            .get("files")
            .and_then(Value::as_array)
            .ok_or(Fault::Invalid)?;
        let mut files = BTreeMap::new();
        let mut total = record.bytes;
        for file in parent_files {
            if !matches!(string(file, "role")?, "card" | "licence") {
                continue;
            }
            exact(
                file,
                &[
                    "path",
                    "role",
                    "size",
                    "sha256",
                    "publisher_hash",
                    "matched_publisher",
                ],
            )?;
            if let Some(hash) = file.get("publisher_hash").filter(|v| !v.is_null()) {
                exact(hash, &["algorithm", "value"])?;
            }
            total = total
                .checked_add(number(file, "size")?)
                .ok_or(Fault::Overflow)?;
            files.insert(string(file, "path")?, file.clone());
        }
        let entry = "files/model.gguf";
        files.insert(
            entry,
            json!({
                "path":entry,"size":record.bytes,"role":"weights","sha256":record.sha256,
                "publisher_hash":null,"matched_publisher":false
            }),
        );
        let child = json!({
            "format":1,"id":super::Uuid::now_v7(),"name":slug,"slug":slug,
            "publisher":null,"original_publisher":null,
            "source":{"kind":"derived","saved_at":jiff::Timestamp::now().to_string(),
                "repo":null,"revision":null,"requested":null,
                "parent_content_id":evidence.parent,"transformation":"quantize",
                "tool":{"name":"llama-quantize","version":record.build,"sha256":record.executable},
                "settings":{"target_size_bytes":record.target}},
            "variant":{"purpose":"ready","label":"quantized","entry":entry,"projector":null},
            "licence":licence,"files":files.into_values().collect::<Vec<_>>(),"total_bytes":total,
            "model":{"format":"gguf"},"capabilities":{"chat":chat,"vision":"unknown"},
            "missing":missing,"content_id":content,
            "repair":{"format":"rlq-rs-1","index_sha256":record.index,"recovery_sha256":record.parity},
            "made_by":concat!("Reliquary AI ",env!("CARGO_PKG_VERSION"))
        });
        let raw = serde_json::to_vec(&child).map_err(|_| Fault::Invalid)?;
        self.verify_quantized_child(&Self::read(&raw)?)?;
        Ok(raw)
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
    use super::super::{DerivedRecord, Identity, Manifest, SigningKey, Uuid, authenticate, digest};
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
    fn quantized_record_retains_only_parent_evidence() -> super::Result<()> {
        let licence = digest(b"terms");
        let card = digest(b"card");
        let weights = digest(b"weights");
        let other = digest(b"misc");
        let content = digest(format!(
            "{licence}  files/LICENSE\n{other}  files/misc\n{weights}  files/model.gguf\n{card}  files/notes/README.md\n"
        ).as_bytes());
        let parent = Manifest::read(&serde_json::to_vec(&json!({
            "format":1,"id":Uuid::now_v7(),"name":"/private/source","slug":"example",
            "made_by":"previous","publisher":"private-source","original_publisher":null,
            "source":{"kind":"folder","saved_at":"2026-01-01T00:00:00Z","requested":"/private/source"},
            "variant":{"purpose":"archive","entry":null,"label":"other","projector":null},
            "licence":{"id":"custom terms","file":"files/LICENSE","allows_sharing":true,"gated":true},
            "files":[
                {"path":"files/LICENSE","role":"licence","size":5,"sha256":licence,
                 "publisher_hash":{"algorithm":"sha256","value":licence},"matched_publisher":true},
                {"path":"files/misc","role":"optional","size":4,"sha256":other,
                 "publisher_hash":null,"matched_publisher":false},
                {"path":"files/model.gguf","role":"weights","size":7,"sha256":weights,
                 "publisher_hash":{"algorithm":"sha256","value":weights},"matched_publisher":true},
                {"path":"files/notes/README.md","role":"card","size":4,"sha256":card,
                 "publisher_hash":{"algorithm":"git-blob-sha1","value":"a".repeat(40)},"matched_publisher":true}
            ],
            "total_bytes":20,"model":{},"capabilities":{"chat":"complete","vision":"complete"},
            "missing":[],"content_id":content,
            "repair":{"format":"rlq-rs-1","index_sha256":other,"recovery_sha256":other}
        })).map_err(|_| Fault::Invalid)?)?;
        let evidence = parent.quantization_evidence()?;
        assert_eq!(evidence.hash("LICENSE")?, licence);
        assert_eq!(evidence.hash("notes/README.md")?, card);
        for wrong in [
            "model.gguf",
            "misc",
            "files/LICENSE",
            "license",
            "../LICENSE",
        ] {
            assert!(evidence.hash(wrong).is_err());
        }
        let output = digest(b"new");
        let facts = rlq_model::Facts {
            tensors: 1,
            quantization_version: Some(2),
            tokenizer: true,
            architecture: Some("/private/architecture".into()),
            ..Default::default()
        };
        let make = |facts: &rlq_model::Facts| {
            parent.quantized_record(DerivedRecord {
                build: "b125",
                executable: &digest(b"tool"),
                target: 5,
                bytes: 3,
                sha256: &output,
                index: &digest(b"index"),
                parity: &digest(b"parity"),
                facts,
            })
        };
        let raw = make(&facts)?;
        let child = Manifest::read(&raw)?;
        parent.verify_quantized_child(&child)?;
        let at = |key: &str| child.data.pointer(key).ok_or(Fault::Invalid);
        assert_eq!(at("/name")?, "example");
        assert_eq!(at("/slug")?, "example");
        assert_eq!(at("/variant/purpose")?, "ready");
        assert_eq!(at("/source/parent_content_id")?, &content);
        assert_eq!(at("/source/settings/target_size_bytes")?, 5);
        assert_eq!(at("/source/tool/version")?, "b125");
        assert_eq!(
            at("/licence")?,
            &json!({"id":"custom terms","file":"files/LICENSE","gated":true,"allows_sharing":false})
        );
        assert_eq!(
            at("/files/0")?,
            parent.data.pointer("/files/0").ok_or(Fault::Invalid)?
        );
        assert_eq!(
            at("/files/2")?,
            parent.data.pointer("/files/3").ok_or(Fault::Invalid)?
        );
        assert_eq!(at("/files/1/matched_publisher")?, false);
        assert!(at("/files/1/publisher_hash")?.is_null());
        assert_eq!(at("/total_bytes")?, 12);
        assert_eq!(at("/capabilities/chat")?, "incomplete");
        assert_eq!(at("/missing")?, &json!(["publisher", "template"]));
        assert_eq!(at("/repair/index_sha256")?, &digest(b"index"));
        assert_eq!(at("/repair/recovery_sha256")?, &digest(b"parity"));
        assert!(!child.data.to_string().contains("private"));
        assert_eq!(
            child.sums,
            format!(
                "{licence}  files/LICENSE\n{output}  files/model.gguf\n{card}  files/notes/README.md\n"
            )
        );
        let ready = Manifest::read(&make(&rlq_model::Facts {
            template: true,
            ..facts
        })?)?;
        assert_ne!(ready.data.get("id"), child.data.get("id"));
        assert_eq!(
            ready.data.pointer("/capabilities/chat"),
            Some(&json!("unknown"))
        );
        Ok(())
    }

    #[test]
    fn quantized_record_refuses_bad_claims() -> super::Result<()> {
        let mut parent = Manifest::read(fixture().to_string().as_bytes())?;
        let facts = rlq_model::Facts {
            tensors: 1,
            quantization_version: Some(2),
            ..Default::default()
        };
        let digest = digest(b"new");
        let record = || DerivedRecord {
            build: "b1",
            executable: &digest,
            target: 3,
            bytes: 3,
            sha256: &digest,
            index: &digest,
            parity: &digest,
            facts: &facts,
        };
        parent.quantized_record(record())?;
        for bad in [
            DerivedRecord {
                build: "b01",
                ..record()
            },
            DerivedRecord {
                executable: "/tool",
                ..record()
            },
            DerivedRecord {
                bytes: 0,
                ..record()
            },
            DerivedRecord {
                bytes: 4,
                ..record()
            },
            DerivedRecord {
                parity: "invalid",
                ..record()
            },
            DerivedRecord {
                index: "missing",
                ..record()
            },
            DerivedRecord {
                sha256: "not-a-hash",
                ..record()
            },
            DerivedRecord {
                facts: &rlq_model::Facts::default(),
                ..record()
            },
        ] {
            assert!(parent.quantized_record(bad).is_err());
        }
        *parent.data.pointer_mut("/licence").ok_or(Fault::Invalid)? =
            json!({"id":"/private/terms","file":null,"gated":true,"allows_sharing":false});
        assert!(parent.quantized_record(record()).is_err());
        Ok(())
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
