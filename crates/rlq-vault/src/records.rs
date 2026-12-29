//! Parse bounded JSON before interpreting any record. Never re-encode sealed bytes.
mod derived;
use crate::paths;
use base64::prelude::*;
#[cfg(any(target_os = "macos", test))]
pub(crate) use derived::DerivedRecord;
pub use derived::QuantizationEvidence;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{
    Deserialize, Deserializer,
    de::{Error as _, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::fmt::{self, Write};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Invalid,
    Incompatible,
    Authentication,
    Conflict,
    Overflow,
    Unconfirmed,
}
type Result<T> = std::result::Result<T, Fault>;
fn require(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(Fault::Invalid) }
}

struct Strict(Value);
impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Json;
        impl<'de> Visitor<'de> for Json {
            type Value = Strict;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("record")
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut input: A,
            ) -> std::result::Result<Strict, A::Error> {
                let mut data = Map::new();
                while let Some(name) = input.next_key::<String>()? {
                    if data.contains_key(&name) {
                        return Err(A::Error::custom("duplicate"));
                    }
                    data.insert(name, input.next_value::<Strict>()?.0);
                }
                Ok(Strict(data.into()))
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut input: A,
            ) -> std::result::Result<Strict, A::Error> {
                let mut data = Vec::new();
                while let Some(value) = input.next_element::<Strict>()? {
                    data.push(value.0)
                }
                Ok(Strict(data.into()))
            }
            fn visit_str<E>(self, v: &str) -> std::result::Result<Strict, E> {
                Ok(Strict(v.into()))
            }
            fn visit_bool<E>(self, v: bool) -> std::result::Result<Strict, E> {
                Ok(Strict(v.into()))
            }
            fn visit_unit<E>(self) -> std::result::Result<Strict, E> {
                Ok(Strict(Value::Null))
            }
            fn visit_u64<E>(self, v: u64) -> std::result::Result<Strict, E> {
                Ok(Strict(v.into()))
            }
            fn visit_i64<E>(self, v: i64) -> std::result::Result<Strict, E> {
                Ok(Strict(v.into()))
            }
            fn visit_f64<E>(self, v: f64) -> std::result::Result<Strict, E> {
                Ok(Strict(v.into()))
            }
        }
        d.deserialize_any(Json)
    }
}

pub fn parse(bytes: &[u8]) -> Result<Value> {
    require(
        bytes.len() <= 16 * 1024 * 1024
            && bytes
                .iter()
                .filter(|&&b| matches!(b, b',' | b'{' | b'['))
                .count()
                <= 1_000_000,
    )?;
    let Strict(data) = serde_json::from_slice(bytes).map_err(|_| Fault::Invalid)?;
    require(data.is_object())?;
    Ok(data)
}

pub fn digest(bytes: &[u8]) -> String {
    hex_digest(digest_bytes(bytes))
}
pub fn digest_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}
pub fn hex_digest(hash: [u8; 32]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in hash {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}
pub(crate) fn hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
pub fn id(s: &str) -> Result<Uuid> {
    let value = Uuid::parse_str(s).map_err(|_| Fault::Invalid)?;
    require(
        value.get_version_num() == 7
            && value.get_variant() == uuid::Variant::RFC4122
            && value.to_string() == s,
    )?;
    Ok(value)
}
fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v.get(key).and_then(Value::as_str).ok_or(Fault::Invalid)
}
fn number(v: &Value, key: &str) -> Result<u64> {
    v.get(key).and_then(Value::as_u64).ok_or(Fault::Invalid)
}
fn version(v: &Value) -> Result<()> {
    if number(v, "format")? != 1 || (v.get("min_reader").is_some() && number(v, "min_reader")? > 1)
    {
        return Err(Fault::Incompatible);
    }
    Ok(())
}
fn time(v: &str) -> Result<()> {
    require(v.ends_with('Z') && v.contains('T') && v.parse::<jiff::Timestamp>().is_ok())
}

pub fn public(s: &str) -> Result<VerifyingKey> {
    let raw: [u8; 32] = BASE64_STANDARD
        .decode(s.strip_prefix("ed25519:").ok_or(Fault::Invalid)?)
        .map_err(|_| Fault::Invalid)?
        .try_into()
        .map_err(|_| Fault::Invalid)?;
    let key = VerifyingKey::from_bytes(&raw).map_err(|_| Fault::Invalid)?;
    require(!key.is_weak())?;
    Ok(key)
}
pub fn vault(bytes: &[u8]) -> Result<Value> {
    let data = parse(bytes)?;
    version(&data)?;
    id(string(&data, "vault_id")?)?;
    time(string(&data, "created_at")?)?;
    require(!string(&data, "name")?.is_empty() && number(&data, "min_reader")? == 1)?;
    public(string(&data, "public_key")?)?;
    require(data.get("also_trusted").is_some_and(Value::is_array))?;
    Ok(data)
}

#[derive(Debug)]
pub struct Manifest {
    pub data: Value,
    pub sums: String,
    pub layout: rlq_repair::Layout,
}
/// Save-time claims from a record. No current file inspection or trust decision.
#[derive(PartialEq, Eq)]
pub struct FileSummary {
    pub files: usize,
    pub matched: usize,
    pub purpose: String,
    pub missing: usize,
    pub incomplete_chat: bool,
}
impl Manifest {
    pub fn file_summary(&self) -> Result<FileSummary> {
        let array = |key: &str| {
            self.data
                .get(key)
                .and_then(Value::as_array)
                .ok_or(Fault::Invalid)
        };
        let files = array("files")?;
        Ok(FileSummary {
            files: files.len(),
            matched: files
                .iter()
                .filter(|v| v.get("matched_publisher").and_then(Value::as_bool) == Some(true))
                .count(),
            purpose: string(self.data.get("variant").ok_or(Fault::Invalid)?, "purpose")?.into(),
            missing: array("missing")?.len(),
            incomplete_chat: self
                .data
                .pointer("/capabilities/chat")
                .and_then(Value::as_str)
                == Some("incomplete"),
        })
    }

    pub fn read(bytes: &[u8]) -> Result<Self> {
        let data = parse(bytes)?;
        version(&data)?;
        id(string(&data, "id")?)?;
        let slug = string(&data, "slug")?;
        require(
            paths::component(slug)
                && slug.len() <= 64
                && slug
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b)),
        )?;
        for key in ["name", "made_by"] {
            require(!string(&data, key)?.is_empty())?;
        }
        for k in ["publisher", "original_publisher"] {
            require(data.get(k).is_some_and(|v| v.is_null() || v.is_string()))?;
        }
        let source = data.get("source").ok_or(Fault::Invalid)?;
        time(string(source, "saved_at")?)?;
        let kind = string(source, "kind")?;
        require(matches!(
            kind,
            "huggingface" | "web" | "folder" | "ollama" | "lmstudio" | "hf_cache" | "derived"
        ))?;
        if kind == "huggingface" {
            require(hex(string(source, "revision")?, 40))?;
        }
        let variant = data.get("variant").ok_or(Fault::Invalid)?;
        require(matches!(
            string(variant, "purpose")?,
            "ready" | "original" | "archive"
        ))?;
        string(variant, "label")?;
        let licence = data.get("licence").ok_or(Fault::Invalid)?;
        require(
            licence.is_object()
                && data.get("model").is_some_and(Value::is_object)
                && data.get("capabilities").is_some_and(Value::is_object)
                && data.get("missing").is_some_and(Value::is_array),
        )?;
        let repair = data.get("repair").ok_or(Fault::Invalid)?;
        require(
            string(repair, "format")? == "rlq-rs-1"
                && hex(string(repair, "index_sha256")?, 64)
                && hex(string(repair, "recovery_sha256")?, 64),
        )?;
        let files = data
            .get("files")
            .and_then(Value::as_array)
            .ok_or(Fault::Invalid)?;
        let mut paths = std::collections::BTreeSet::new();
        let mut lengths = Vec::new();
        let mut sums = String::new();
        let mut total = 0u64;
        for file in files {
            let path = string(file, "path")?;
            let hash = string(file, "sha256")?;
            require(
                path.starts_with("files/")
                    && paths.last().is_none_or(|last| *last < path)
                    && paths.insert(path)
                    && hex(hash, 64),
            )?;
            let size = number(file, "size")?;
            string(file, "role")?;
            let matched = file
                .get("matched_publisher")
                .and_then(Value::as_bool)
                .ok_or(Fault::Invalid)?;
            let evidence = file.get("publisher_hash").ok_or(Fault::Invalid)?;
            if evidence.is_null() {
                require(!matched)?;
            } else {
                let value = string(evidence, "value")?;
                match string(evidence, "algorithm")? {
                    "sha256" => require(value == hash)?,
                    "git-blob-sha1" => require(hex(value, 40))?,
                    "git-blob-sha256" => require(hex(value, 64))?,
                    _ => return Err(Fault::Invalid),
                }
                require(matched)?;
            }
            total = total.checked_add(size).ok_or(Fault::Overflow)?;
            lengths.push(size);
            writeln!(sums, "{hash}  {path}").map_err(|_| Fault::Invalid)?;
        }
        require(
            paths::distinct(paths.iter().copied())
                && total == number(&data, "total_bytes")?
                && digest(sums.as_bytes()) == string(&data, "content_id")?,
        )?;
        for (obj, key) in [
            (variant, "entry"),
            (variant, "projector"),
            (licence, "file"),
        ] {
            let v = obj.get(key).ok_or(Fault::Invalid)?;
            require(v.is_null() || v.as_str().is_some_and(|name| paths.contains(name)))?;
        }
        if kind == "derived" {
            derived::validate(&data, source, variant, licence, files)?;
        }
        let layout = rlq_repair::Layout::new(&lengths).map_err(|_| Fault::Overflow)?;
        Ok(Self { data, sums, layout })
    }
}

pub struct Identity(pub(crate) SigningKey);
impl Identity {
    pub fn public_key(&self) -> String {
        format!(
            "ed25519:{}",
            BASE64_STANDARD.encode(self.0.verifying_key().as_bytes())
        )
    }
    pub fn sign(&self, record: &[u8]) -> Result<String> {
        Manifest::read(record)?;
        Ok(BASE64_STANDARD.encode(self.0.sign(record).to_bytes()))
    }
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct Pin {
    pub vault: Uuid,
    pub model: Uuid,
    pub fingerprint: String,
    pub record: String,
    pub content: String,
}
pub fn authenticate(vault: Uuid, key: &VerifyingKey, bytes: &[u8], signature: &str) -> Result<Pin> {
    require(signature.len() == 88 && bytes.len() <= 16 * 1024 * 1024)?;
    let raw = BASE64_STANDARD
        .decode(signature)
        .map_err(|_| Fault::Authentication)?;
    let sig = Signature::from_slice(&raw).map_err(|_| Fault::Authentication)?;
    key.verify_strict(bytes, &sig)
        .map_err(|_| Fault::Authentication)?;
    let record = Manifest::read(bytes)?;
    Ok(Pin {
        vault,
        model: id(string(&record.data, "id")?)?,
        fingerprint: digest(key.as_bytes()),
        record: digest(bytes),
        content: string(&record.data, "content_id")?.into(),
    })
}
impl Pin {
    pub fn compare(&self, independent: Option<&Pin>) -> Result<()> {
        match independent {
            None => Err(Fault::Unconfirmed),
            Some(pin) if pin == self => Ok(()),
            _ => Err(Fault::Conflict),
        }
    }
}

/// Verify exact canonical text including the last LF. No lossy path decoding.
pub fn validate_sums(bytes: &[u8]) -> Result<usize> {
    require(bytes.len() <= 16 * 1024 * 1024 && (bytes.is_empty() || bytes.last() == Some(&b'\n')))?;
    let mut names = Vec::new();
    for line in std::str::from_utf8(bytes)
        .map_err(|_| Fault::Invalid)?
        .split_terminator('\n')
    {
        let (hash, path) = line.split_once("  ").ok_or(Fault::Invalid)?;
        require(
            hex(hash, 64)
                && path.starts_with("files/")
                && names.last().is_none_or(|prev| *prev < path),
        )?;
        names.push(path)
    }
    require(paths::distinct(names.iter().copied()))?;
    Ok(names.len())
}

#[cfg(unix)]
impl Identity {
    pub(crate) fn acceptance(&self, pin: &Pin, source_key: &str) -> Result<Vec<u8>> {
        let fields = acceptance_statement(pin);
        let bytes = serde_json::to_vec(&fields).map_err(|_| Fault::Authentication)?;
        let signature = BASE64_STANDARD.encode(self.0.sign(&bytes).to_bytes());
        serde_json::to_vec(
            &serde_json::json!({"statement":fields,"signature":signature,"source_key":source_key}),
        )
        .map_err(|_| Fault::Authentication)
    }
}

#[cfg(any(unix, windows))]
fn acceptance_statement(pin: &Pin) -> Value {
    serde_json::json!([
        "rlq-accept-v1",
        pin.vault,
        pin.model,
        pin.record,
        pin.content,
        pin.fingerprint
    ])
}
#[cfg(any(unix, windows))]
pub(crate) fn verify_acceptance(
    raw: &[u8],
    pin: &Pin,
    source_key: &str,
    destination_key: &str,
) -> Result<()> {
    let doc = parse(raw)?;
    let fields = acceptance_statement(pin);
    require(
        doc.get("statement") == Some(&fields)
            && string(&doc, "source_key")? == source_key
            && digest(public(source_key)?.as_bytes()) == pin.fingerprint,
    )?;
    let signature = BASE64_STANDARD
        .decode(string(&doc, "signature")?)
        .map_err(|_| Fault::Authentication)?;
    let sig = Signature::from_slice(&signature).map_err(|_| Fault::Authentication)?;
    let bytes = serde_json::to_vec(&fields).map_err(|_| Fault::Invalid)?;
    public(destination_key)?
        .verify_strict(&bytes, &sig)
        .map_err(|_| Fault::Authentication)
}

/// Authenticate a conversion kit inventory independently of runtime and model signatures.
pub fn authenticate_conversion(key: &str, raw: &[u8], signature: &[u8]) -> Result<()> {
    verify_detached(b"Reliquary-ai conversion kit v1\n", key, raw, signature)
}

/// Authenticate only an engine inventory, with an independently supplied key.
/// The different signature domain prevents reusing a kit or model signature.
pub fn authenticate_runtime(key: &str, raw: &[u8], signature: &[u8]) -> Result<()> {
    verify_detached(b"Reliquary-ai runtime inventory v1\n", key, raw, signature)
}

#[cfg(unix)]
pub(crate) const GENERATION_DOMAIN: &[u8] = b"Reliquary-ai generated text v1\n";
#[cfg(unix)]
pub(crate) fn generation(key: &str, raw: &[u8], signature: &[u8]) -> Result<Value> {
    verify_detached(GENERATION_DOMAIN, key, raw, signature)?;
    let value = parse(raw)?;
    time(string(&value, "date")?)?;
    Ok(value)
}

/// Host evaluation records cannot substitute for runtime inventories.
pub fn authenticate_evaluation(key: &str, raw: &[u8], signature: &[u8]) -> Result<()> {
    verify_detached(b"Reliquary-ai helper evaluation v1\n", key, raw, signature)
}

fn verify_detached(domain: &[u8], key: &str, raw: &[u8], signature: &[u8]) -> Result<()> {
    require(raw.len() <= 4 << 20 && signature.len() == 88)?;
    let decoded = BASE64_STANDARD
        .decode(signature)
        .map_err(|_| Fault::Authentication)?;
    let sig = Signature::from_slice(&decoded).map_err(|_| Fault::Authentication)?;
    let message = [domain, raw].concat();
    public(key)?
        .verify_strict(&message, &sig)
        .map_err(|_| Fault::Authentication)
}
