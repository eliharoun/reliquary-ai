//! Signed history ranks otherwise eligible releases. It cannot validate bytes,
//! override a pin, authorize launch or satisfy a capability or isolation check.
use super::*;
use rlq_engine::release::Candidate as Runtime;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    #[serde(rename = "pin")]
    _pin: records::Pin,
    date: String,
    version: String,
    target: String,
    backend: String,
    memory_class_gib: u64,
    inputs_sha256: String,
    template_sha256: String,
    context: u32,
    test: String,
    outcome: String,
    visible_tokens: u32,
    measured_millitokens_per_second: u64,
    server_sha256: String,
    manifest_sha256: String,
    source_manifest_sha256: String,
    signer: String,
}

#[derive(Default)]
pub(super) struct Reviews(BTreeMap<Option<String>, Option<Runtime>>);
impl Reviews {
    pub(super) fn choose(
        &mut self,
        ctx: &Context,
        v: &Vault,
        key: &str,
        pin: Option<&str>,
        row: &RunCheck,
    ) -> Result<Option<Runtime>> {
        let mut lookup = |tag: Option<&str>| -> Result<Option<Runtime>> {
            let id = tag.map(str::to_owned);
            if let Some(found) = self.0.get(&id) {
                return Ok(found.clone());
            }
            let found = ctx.native_candidate(v, key, tag)?;
            self.0.insert(id, found.clone());
            Ok(found)
        };
        let Some((target, _)) = rlq_fit::native_runtime() else {
            return Ok(None);
        };
        let id = records::id(&row.model_id).map_err(|_| Fault::Damage)?;
        let local = ctx.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let inputs = row.inputs.as_ref().ok_or(Fault::Damage)?;
        let history = disk::generations(v, &local, id)?;
        if history.is_empty() {
            return lookup(pin);
        }
        let host = Hardware::detect().map_err(|_| Fault::Unsupported)?;
        let memory = (host.total_bytes >> 30).checked_ilog2().map(|e| 1u64 << e);
        let backend = target.rsplit('-').next().ok_or(Fault::Unsupported)?;
        let signer = records::digest(
            records::public(key)
                .map_err(|_| Fault::UnknownIdentity)?
                .as_bytes(),
        );
        let now = jiff::Timestamp::now();
        let mut valid = Vec::new();
        for raw in history {
            let Ok(item) = serde_json::from_value::<Evidence>(raw) else {
                continue;
            };
            let Ok(date) = item.date.parse::<jiff::Timestamp>() else {
                continue;
            };
            if date <= now
                && item.test == "chat-v1"
                && item.outcome == "generated_text"
                && item.visible_tokens >= 8
                && item.measured_millitokens_per_second > 0
                && item.context == inputs.context
                && item.template_sha256 == inputs.template_sha256
                && item.inputs_sha256 == inputs.inputs_sha256
                && item.signer == signer
                && item.backend == backend
                && item.target == target
                && memory == Some(item.memory_class_gib)
                && rlq_engine::release::stable_tag(&item.version)
                && pin.is_none_or(|p| p == item.version)
            {
                valid.push((date, item));
            }
        }
        valid.sort_by_key(|(date, _)| std::cmp::Reverse(*date));
        for (_, item) in valid {
            if let Some(mut found) = lookup(Some(&item.version))?
                && found.target == item.target
                && found.signer == item.signer
                && found.manifest_sha256 == item.manifest_sha256
                && found.source_manifest_sha256 == item.source_manifest_sha256
                && found.server_sha256 == item.server_sha256
            {
                found.generated_text = true;
                found.pinned = pin.is_some();
                return Ok(Some(found));
            }
        }
        lookup(pin)
    }
}
