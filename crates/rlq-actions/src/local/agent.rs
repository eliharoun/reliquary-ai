//! A look session owns one fixed offline context. No tool takes paths,
//! credentials, caller identity, policy flags or commands.
use super::*;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Selected {
    model_id: String,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Fit {
    model_id: String,
    on: String,
    context: Option<u64>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Set {
    size: String,
    uses: String,
}
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: Value,
}
pub struct Look {
    context: Context,
    identity: String,
    inventory: bool,
}
impl Look {
    pub fn new(home: PathBuf, vault: PathBuf, inventory: bool) -> Result<Self> {
        let context = Context::new(home, vault, true)?;
        let identity = context.scope()?;
        Ok(Self {
            context,
            identity,
            inventory,
        })
    }
    pub fn tools(&self) -> Vec<ToolSpec> {
        if !self.inventory {
            return vec![];
        }
        vec![
            ToolSpec {
                name: "list_models",
                description: "agent-models",
                schema: json!(schemars::schema_for!(Empty)),
            },
            ToolSpec {
                name: "list_drives",
                description: "agent-drive",
                schema: json!(schemars::schema_for!(Empty)),
            },
            ToolSpec {
                name: "check_fit",
                description: "agent-fit",
                schema: json!(schemars::schema_for!(Fit)),
            },
            ToolSpec {
                name: "plan_check",
                description: "agent-check",
                schema: json!(schemars::schema_for!(Selected)),
            },
            ToolSpec {
                name: "plan_remove",
                description: "agent-remove",
                schema: json!(schemars::schema_for!(Selected)),
            },
            ToolSpec {
                name: "plan_set",
                description: "agent-plan",
                schema: json!(schemars::schema_for!(Set)),
            },
        ]
    }
    // Neither selectors by name nor a serialised CLI plan cross this boundary.
    // The preview ID is ephemeral. No receipt or approval is created.
    fn preview(&self, name: &str, selected: Selected) -> Result<Value> {
        let id = selected.model_id;
        records::id(&id).map_err(|_| Fault::Invalid)?;
        let before = self.context.resolve(&id)?.2;
        if before.id != id || !before.confirmed {
            return Err(Fault::Restricted);
        }
        let input = match name {
            "plan_check" => Input::Check { model: id.clone() },
            "plan_remove" => Input::Remove { model: id.clone() },
            _ => return Err(Fault::Restricted),
        };
        let plan = self.context.plan(input)?;
        if plan.permanent
            || plan.execution
            || plan.disclosure
            || plan.network
            || plan.trust_change
            || !plan.offline
            || plan.download_bytes != 0
            || !plan.deletions.is_empty()
        {
            return Err(Fault::Restricted);
        }
        let after = self.context.resolve(&id)?.2;
        if !after.confirmed
            || after.id != id
            || after.content_id != before.content_id
            || after.total_bytes != before.total_bytes
        {
            return Err(Fault::Changed);
        }
        let mut warnings = Vec::new();
        if name == "plan_remove" {
            let protection = plan.removal.as_ref().ok_or(Fault::Changed)?;
            if protection.content_id != before.content_id {
                return Err(Fault::Changed);
            }
            if protection.independent_backups_confirmed == 0 {
                warnings.push("independent_copy_unconfirmed");
            }
        } else if plan.peak_bytes > 0 {
            warnings.push("repair_space_required");
        }
        Ok(json!({
            "action":plan.input.id(),"model_id":id,"model_bytes":before.total_bytes,
            "plan_id":plan.plan_id,"created_at":plan.created_at,"expires_at":plan.expires_at,
            "effect":plan.effect,"peak_bytes":plan.peak_bytes,"permanent":plan.permanent,
            "warnings":warnings,"requires_approval":true,"preview_only":true
        }))
    }
    pub fn call(&self, name: &str, args: Value) -> Result<Value> {
        if !self.inventory
            || args.to_string().len() > 4096
            || !args.is_object()
            || self.context.scope()? != self.identity
        {
            return Err(Fault::Restricted);
        }
        let result = match name {
            "list_models" => {
                let _: Empty = serde_json::from_value(args).map_err(|_| Fault::Invalid)?;
                let models = self.context.list()?;
                if models.len() > 512 {
                    return Err(Fault::Unsupported);
                }
                json!({"models":models.into_iter().filter(|m|m.confirmed).map(|m|json!({"model_id":m.id,"bytes":m.total_bytes})).collect::<Vec<_>>()})
            }
            "list_drives" => {
                let _: Empty = serde_json::from_value(args).map_err(|_| Fault::Invalid)?;
                json!({"drives":[{"scope":"selected","free_bytes":self.context.free_space()?}]})
            }
            "check_fit" => {
                let f: Fit = serde_json::from_value(args).map_err(|_| Fault::Invalid)?;
                records::id(&f.model_id).map_err(|_| Fault::Invalid)?;
                if !self
                    .context
                    .list()?
                    .iter()
                    .any(|m| m.id == f.model_id && m.confirmed)
                {
                    return Err(Fault::Restricted);
                }
                let fit = self
                    .context
                    .fit(Some(&f.model_id), Some(&f.on), f.context)?;
                json!({"measured":false,"estimates":fit.estimates.into_iter().map(|e|e.estimate).collect::<Vec<_>>()})
            }
            "plan_check" | "plan_remove" => self.preview(
                name,
                serde_json::from_value(args).map_err(|_| Fault::Invalid)?,
            )?,
            "plan_set" => {
                let s: Set = serde_json::from_value(args).map_err(|_| Fault::Invalid)?;
                let p = self.context.space_plan(&s.size, &s.uses, false)?;
                json!({"capacity_bytes":p.capacity_bytes,"extra_device_bytes":p.extra_device_bytes,"reserve_bytes":p.reserve_bytes,"refresh_required":true})
            }
            _ => return Err(Fault::Restricted),
        };
        if self.context.scope()? != self.identity || result.to_string().len() > 131072 {
            return Err(Fault::Changed);
        }
        Ok(result)
    }
}
impl Context {
    fn scope(&self) -> Result<String> {
        let v = self.open()?;
        let root = v.root.identity();
        digest(&(v.id, v.descriptor_digest(), root.device, root.inode))
    }
}

const DAILY: u64 = 50_000_000_000;
#[derive(Default, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    day: i64,
    spent: u64,
    outstanding: std::collections::BTreeMap<String, u64>,
}
impl Ledger {
    fn advance(&mut self, day: i64) -> Result<()> {
        if day < self.day {
            return Err(Fault::Changed);
        }
        if day > self.day {
            self.day = day;
            self.spent = 0
        }
        Ok(())
    }
    fn reserve(&mut self, id: &str, n: u64) -> Result<()> {
        if n == 0 || self.outstanding.len() >= 4096 || self.outstanding.contains_key(id) {
            return Err(Fault::Invalid);
        }
        let total = self
            .outstanding
            .values()
            .try_fold(self.spent, |a, b| a.checked_add(*b))
            .and_then(|a| a.checked_add(n))
            .ok_or(Fault::Restricted)?;
        if total > DAILY {
            return Err(Fault::Restricted);
        }
        self.outstanding.insert(id.into(), n);
        Ok(())
    }
    fn settle(&mut self, id: &str, actual: u64) -> Result<()> {
        let limit = self.outstanding.get(id).ok_or(Fault::Replay)?;
        if actual > *limit {
            return Err(Fault::Restricted);
        }
        self.spent = self.spent.checked_add(actual).ok_or(Fault::Restricted)?;
        self.outstanding.remove(id);
        Ok(())
    }
}
/// Not serialisable or accessible to a tool. Each attempt, including retries,
/// must reserve before transferring. Dropped receipts keep their full charge.
pub struct Reservation {
    home: PathBuf,
    id: String,
}
fn accounting(home: &Path, op: impl FnOnce(&mut Ledger) -> Result<()>) -> Result<()> {
    let local = Directory::absolute(home)?;
    local.require_local_write()?;
    let lock = local.lock(local.local_id(true)?)?;
    let mut ledger: Ledger = if let Some(file) = optional(local.read("usage.json"))? {
        let mut data = Vec::new();
        file.take(1_048_577)
            .read_to_end(&mut data)
            .map_err(|_| Fault::Storage)?;
        if data.len() > 1_048_576 {
            return Err(Fault::Damage);
        }
        serde_json::from_value(records::parse(&data).map_err(|_| Fault::Damage)?)
            .map_err(|_| Fault::Damage)?
    } else {
        Ledger::default()
    };
    ledger.advance(Timestamp::now().as_second().div_euclid(86400))?;
    op(&mut ledger)?;
    lock.save_usage(&serde_json::to_vec(&ledger).map_err(|_| Fault::Storage)?)?;
    Ok(())
}
impl Context {
    pub fn reserve_transfer(&self, max_bytes: u64) -> Result<Reservation> {
        let id = Uuid::now_v7().to_string();
        accounting(&self.home, |ledger| ledger.reserve(&id, max_bytes))?;
        Ok(Reservation {
            home: self.home.clone(),
            id,
        })
    }
}
impl Reservation {
    pub fn settle(self, actual: u64) -> Result<()> {
        accounting(&self.home, |ledger| ledger.settle(&self.id, actual))
    }
}
#[test]
fn quota_midnight_and_replay() -> Result<()> {
    let mut ledger = Ledger::default();
    ledger.advance(1)?;
    ledger.reserve("a", DAILY - 1)?;
    assert!(ledger.reserve("b", 2).is_err());
    ledger.advance(2)?;
    assert!(ledger.reserve("b", 2).is_err());
    ledger.settle("a", 10)?;
    assert!(ledger.settle("a", 0).is_err());
    assert!(ledger.advance(1).is_err());
    ledger.reserve("b", DAILY - 10)?;
    assert!(ledger.reserve("c", 1).is_err());
    Ok(())
}
