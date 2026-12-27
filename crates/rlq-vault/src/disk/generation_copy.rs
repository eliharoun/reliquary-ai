//! Only authenticated, fixed-shape generation evidence may cross vaults.
//! Never forward the source state object, a transcript or a caller path.
use super::*;
use serde_json::Value;

const LIMIT: u64 = 1 << 20;
mod record;
#[cfg(test)]
mod tests;
pub use record::{GenerationBinding, MeasuredRun, ModelTrust};
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationEvidence {
    pin: Pin,
    pub date: String,
    pub version: String,
    pub target: String,
    pub backend: String,
    pub memory_class_gib: u64,
    pub inputs_sha256: String,
    pub template_sha256: String,
    pub context: u32,
    test: String,
    outcome: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_passed: Option<bool>,
    pub visible_tokens: u32,
    pub measured_millitokens_per_second: u64,
    pub server_sha256: String,
    pub manifest_sha256: String,
    pub source_manifest_sha256: String,
    pub signer: String,
}

type Entry = (GenerationEvidence, Value);

fn entries(v: &Vault, local: &Directory, model: Uuid) -> Result<Vec<Entry>> {
    let Some(bytes) = limited(&v.state, &format!("{model}.json"), LIMIT)? else {
        return Ok(vec![]);
    };
    verified(v, local, model, &bytes)
}
fn verified(v: &Vault, local: &Directory, model: Uuid, bytes: &[u8]) -> Result<Vec<Entry>> {
    let Ok(state) = records::parse(bytes) else {
        return Ok(vec![]);
    };
    let Some(rows) = state
        .get("generations")
        .and_then(Value::as_array)
        .filter(|a| a.len() <= 256)
    else {
        return Ok(vec![]);
    };
    let pin = local.pin(v.id, model)?.ok_or(BAD)?;
    let public = records::public(&v.public_key).map_err(|_| BAD)?;
    if records::digest(public.as_bytes()) != pin.fingerprint {
        return Ok(vec![]);
    }
    let acceptance = limited(&v.state, &format!("{model}.acceptance.json"), 4096)?;
    let accepted = acceptance.is_some_and(|a| {
        records::verify_acceptance(&a, &pin, &v.public_key, &v.public_key).is_ok()
    });
    let verified = rows
        .iter()
        .filter_map(|row| {
            let record = row.get("record")?.as_str()?;
            if record.len() > 4096 {
                return None;
            }
            let signature = row.get("signature")?.as_str()?;
            let proof =
                records::generation(&v.public_key, record.as_bytes(), signature.as_bytes()).ok()?;
            let vault = records::id(proof.pointer("/pin/vault")?.as_str()?).ok()?;
            // Only the original vault identifier may differ on an accepted copy.
            let expected = Pin {
                vault,
                ..pin.clone()
            };
            if (vault != v.id && !accepted) || proof.get("pin") != Some(&json!(expected)) {
                return None;
            }
            let proof = serde_json::from_value::<GenerationEvidence>(proof).ok()?;
            if proof.pin != expected || !proof.portable() {
                return None;
            }
            Some((proof, json!({"record":record,"signature":signature})))
        })
        .collect();
    v.state.verify()?;
    Ok(verified)
}

fn witness(
    v: &Vault,
    local: &Directory,
    model: Uuid,
    bytes: Option<&[u8]>,
) -> Result<Option<Stamp>> {
    local.require_local_write()?;
    let name = format!("{}-{model}.runs", v.id);
    let Some(file) = maybe(local.read(&name))? else {
        return Ok(None);
    };
    let stamp = Stamp::read(&file)?;
    local.require_private_data(&name)?;
    ensure(
        limited(local, &name, 64)?.as_deref()
            == Some(records::digest(bytes.ok_or(BAD)?).as_bytes()),
    )?;
    local.same(&name, &file)?;
    ensure(Stamp::read(&file)? == stamp)?;
    Ok(Some(stamp))
}

pub(super) fn protects(v: &Vault, local: &Directory, model: Uuid, version: &str) -> Result<bool> {
    let bytes = limited(&v.state, &format!("{model}.json"), LIMIT)?.ok_or(BAD)?;
    ensure(witness(v, local, model, Some(&bytes))?.is_some())?;
    let entries = verified(v, local, model, &bytes)?;
    ensure(!entries.is_empty())?;
    let rows = entries.iter().map(|(_, row)| row).collect::<Vec<_>>();
    ensure(serde_json::to_vec(&json!({"generations":rows})).map_err(|_| BAD)? == bytes)?;
    Ok(entries.iter().any(|(proof, _)| proof.version == version))
}

pub fn generations(v: &Vault, local: &Directory, model: Uuid) -> Result<Vec<GenerationEvidence>> {
    Ok(entries(v, local, model)?
        .into_iter()
        .rev()
        .map(|(proof, _)| proof)
        .collect())
}

impl GenerationEvidence {
    fn portable(&self) -> bool {
        let Some(version) = self.version.strip_prefix('v') else {
            return false;
        };
        version.split('.').count() == 3
            && version
                .split('.')
                .all(|p| p.parse::<u32>().is_ok_and(|n| n.to_string() == p))
            && matches!(
                (self.target.as_str(), self.backend.as_str()),
                ("macos-arm64-metal", "metal") | ("linux-x64-cpu" | "linux-arm64-cpu", "cpu")
            )
            && self.test == "chat-v1"
            && self.outcome == "generated_text"
            && self
                .date
                .bytes()
                .all(|b| b.is_ascii_digit() || b"-T:.Z".contains(&b))
            && self
                .date
                .parse::<jiff::Timestamp>()
                .is_ok_and(|t| t <= jiff::Timestamp::now())
            && self.memory_class_gib.is_power_of_two()
            && (8..=64).contains(&self.visible_tokens)
            && self.context > 0
            && self.measured_millitokens_per_second > 0
            && [
                &self.server_sha256,
                &self.manifest_sha256,
                &self.source_manifest_sha256,
                &self.signer,
                &self.inputs_sha256,
                &self.template_sha256,
            ]
            .iter()
            .all(|hash| {
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
    }
}

pub struct GenerationCopy {
    data: Vec<u8>,
    count: usize,
    pin: Pin,
    destination: Uuid,
}
impl GenerationCopy {
    pub fn review(src: &Vault, dst: &Vault, local: &Directory, pin: &Pin) -> Result<Option<Self>> {
        ensure(src.id == pin.vault && src.id != dst.id && src.public_key == dst.public_key)?;
        let name = format!("{}.json", pin.model);
        if maybe(dst.state.read(&name))?.is_some() {
            return Ok(None);
        }
        Ok(
            Self::portable_data(src, local, pin)?.map(|(count, data)| Self {
                data,
                count,
                pin: pin.clone(),
                destination: dst.id,
            }),
        )
    }
    /// The signed history that would accompany a copy to an empty vault.
    pub fn source_summary(
        src: &Vault,
        local: &Directory,
        pin: &Pin,
    ) -> Result<Option<(u64, String)>> {
        Ok(Self::portable_data(src, local, pin)?
            .map(|(_, data)| (data.len() as u64, records::digest(&data))))
    }
    fn portable_data(
        src: &Vault,
        local: &Directory,
        pin: &Pin,
    ) -> Result<Option<(usize, Vec<u8>)>> {
        ensure(src.id == pin.vault)?;
        let rows = entries(src, local, pin.model)?
            .into_iter()
            .map(|(_, row)| row)
            .collect::<Vec<_>>();
        if rows.is_empty() {
            return Ok(None);
        }
        ensure(local.pin(src.id, pin.model)?.as_ref() == Some(pin))?;
        let data = serde_json::to_vec(&json!({"generations":rows})).map_err(|_| BAD)?;
        ensure(data.len() as u64 <= LIMIT)?;
        Ok(Some((rows.len(), data)))
    }
    pub fn summary(&self) -> (usize, u64, String) {
        (
            self.count,
            self.data.len() as u64,
            records::digest(&self.data),
        )
    }
    pub(super) fn install(
        &self,
        src: &Vault,
        tx: &crate::layout::Transaction<'_>,
        local: &Directory,
        pin: &Pin,
    ) -> Result<()> {
        let dst = tx.vault();
        ensure(&self.pin == pin && self.destination == dst.id)?;
        let fresh = Self::review(src, dst, local, pin)?.ok_or(BAD)?;
        ensure(fresh.data == self.data)?;
        let name = format!("{}.json", pin.model);
        tx.verify()?;
        dst.state.put_new(&name, &self.data)?;
        let verify = || {
            tx.verify()?;
            ensure(limited(&dst.state, &name, LIMIT)?.as_ref() == Some(&self.data))
        };
        verify()?;
        // Only an exact copy of an independently witnessed history can narrow retention.
        if matches!(
            witness(src, local, pin.model, Some(&self.data)),
            Ok(Some(_))
        ) && matches!(witness(dst, local, pin.model, None), Ok(None))
        {
            verify()?;
            local.save_witness(
                dst.id,
                pin.model,
                None,
                records::digest(&self.data).as_bytes(),
                verify,
            )?;
            ensure(witness(dst, local, pin.model, Some(&self.data))?.is_some())?;
        }
        verify()
    }
}
