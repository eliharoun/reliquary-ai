use super::*;
use serde_json::{Value, json};
/// Embedded metadata never authorises installation or execution. Match locally
/// by verified bytes only, without exposing model names or private locations.
impl Context {
    pub fn helper_preview(&self) -> Result<Value> {
        let mut plan = records::parse(include_bytes!("../../../../data/helpers.json"))
            .map_err(|_| Fault::Invalid)?;
        let candidates = plan
            .get_mut("candidates")
            .and_then(Value::as_array_mut)
            .ok_or(Fault::Invalid)?;
        let v = self.open()?;
        let mut checked = std::collections::BTreeSet::new();
        for model in self.list()?.into_iter().filter(|m| m.confirmed) {
            let (a, b) = model.location.split_once('/').ok_or(Fault::Damage)?;
            let dir = v.models.child(a)?.child(b)?;
            let (r, _) = disk::metadata(&v, &dir)?;
            let files = r
                .manifest()
                .data
                .get("files")
                .and_then(Value::as_array)
                .ok_or(Fault::Damage)?;
            for item in files {
                let hash = item
                    .get("sha256")
                    .and_then(Value::as_str)
                    .ok_or(Fault::Damage)?;
                if candidates.iter().any(|c| {
                    c.get("sha256").and_then(Value::as_str) == Some(hash)
                        && c.get("weight_bytes") == item.get("size")
                }) {
                    let (_, _, m, scan) = self.scan(&model.id)?;
                    if m.confirmed && scan.intact() && r.pin() == &scan.pin {
                        checked.insert(hash.to_owned());
                    }
                }
            }
        }
        v.unchanged()?;
        for c in candidates {
            let hash = c
                .get("sha256")
                .and_then(Value::as_str)
                .ok_or(Fault::Invalid)?;
            let present = checked.contains(hash);
            let n = c
                .get("weight_bytes")
                .and_then(Value::as_u64)
                .ok_or(Fault::Invalid)?;
            let (recovery, index) = disk::protection(&[n])?;
            let fields = c.as_object_mut().ok_or(Fault::Invalid)?;
            fields.insert(
                "minimum_repair_bytes".into(),
                json!(recovery.checked_add(index).ok_or(Fault::Invalid)?),
            );
            fields.insert("weight_verified_locally".into(), json!(present));
            fields.insert("qualified".into(), json!(false));
        }
        Ok(
            json!({"inventory":plan,"suite_sha256":records::digest(include_bytes!("../../../../evals/ask/v1.yaml")),"required_consecutive_cpu_runs":3,"refresh_required":true,"selected":null}),
        )
    }
}
