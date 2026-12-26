//! An MCP preview is pure. Only an explicit request may publish an
//! authenticated review in the private home for a separate human terminal.
use super::*;
use rlq_vault::fsx::AgentRecord;
use std::{collections::BTreeMap, sync::Mutex};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct PlanId {
    pub(super) plan_id: String,
}

#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ticket {
    plan: Plan,
    vault: PathBuf,
    scope: String,
}
pub struct Review {
    request: Ticket,
    context: Context,
    id: Uuid,
}
fn supported(plan: &Plan) -> bool {
    matches!(plan.input,Input::Add{ref kind,item:None,..} if kind=="folder")
        || matches!(
            plan.input,
            Input::Check { .. } | Input::Remove { .. } | Input::Copy { .. }
        )
}
impl Review {
    pub fn plan(&self) -> &Plan {
        &self.request.plan
    }
    pub fn vault(&self) -> &Path {
        &self.request.vault
    }
    pub fn load(home: PathBuf, id: &str) -> Result<Self> {
        let id = records::id(id).map_err(|_| Fault::Invalid)?;
        let local = Directory::absolute(&host_path(home.clone())?)?;
        let raw = local.agent_read(id, AgentRecord::Request)?;
        let request: Ticket =
            serde_json::from_value(records::parse(&raw).map_err(|_| Fault::Damage)?)
                .map_err(|_| Fault::Damage)?;
        let mut context = Context::new(home, request.vault.clone(), true)?;
        let caller = &request.plan.caller;
        records::id(caller.strip_prefix("mcp.save.").ok_or(Fault::Restricted)?)
            .map_err(|_| Fault::Restricted)?;
        context.caller = caller.clone();
        let review = Self {
            request,
            context,
            id,
        };
        review.validate()?;
        Ok(review)
    }
    fn validate(&self) -> Result<()> {
        let p = self.plan();
        let now = Timestamp::now().as_second();
        if now < p.created_at || now >= p.expires_at {
            return Err(Fault::Expired);
        }
        if !supported(p)
            || p.plan_id != self.id.to_string()
            || p.caller != self.context.caller
            || p.permanent
            || p.trust_change
            || p.execution
            || p.network
            || p.disclosure
            || !p.offline
            || p.plan_hash != p.digest()?
            || self.request.scope != self.context.scope()?
        {
            return Err(Fault::Restricted);
        }
        let current = self.context.build(p.input.clone(), self.id, p.created_at)?;
        if current.plan_hash != p.plan_hash {
            return Err(Fault::Changed);
        }
        Ok(())
    }
    pub fn approve(self, typed: &str) -> Result<()> {
        if typed != self.plan().plan_id {
            return Err(Fault::Cancelled);
        }
        let local = self.context.local(false)?.ok_or(Fault::Missing)?;
        let _lock = local.lock(local.local_id(false)?)?;
        self.validate()?;
        if optional(local.agent_read(self.id, AgentRecord::Approved))?.is_some()
            || optional(local.read(&format!("{}.receipt", self.id)))?.is_some()
        {
            return Err(Fault::Replay);
        }
        let expected = serde_json::to_vec(&self.request).map_err(|_| Fault::Invalid)?;
        if local.agent_read(self.id, AgentRecord::Request)? != expected {
            return Err(Fault::Changed);
        }
        if Timestamp::now().as_second() >= self.plan().expires_at {
            return Err(Fault::Expired);
        }
        local.agent_put(
            self.id,
            AgentRecord::Approved,
            self.plan().plan_hash.as_bytes(),
        )?;
        Ok(())
    }
}
pub(super) struct Plans(Mutex<BTreeMap<String, Plan>>);
impl Look {
    pub fn delegated(mut self) -> Result<Self> {
        if !self.inventory || self.plans.is_some() {
            return Err(Fault::Restricted);
        }
        self.context.caller = format!("mcp.save.{}", Uuid::now_v7());
        self.plans = Some(Plans(Mutex::new(BTreeMap::new())));
        Ok(self)
    }
    pub(super) fn retain(&self, p: &Plan) -> Result<()> {
        if let Some(store) = &self.plans {
            let mut plans = store.0.lock().map_err(|_| Fault::Busy)?;
            plans.retain(|_, p| p.expires_at > Timestamp::now().as_second());
            if plans.len() >= 32
                || serde_json::to_vec(p).map_err(|_| Fault::Invalid)?.len() > 1 << 20
            {
                return Err(Fault::Busy);
            }
            plans.insert(p.plan_id.clone(), p.clone());
        }
        Ok(())
    }
    pub(super) fn request(&self, args: PlanId) -> Result<Value> {
        let store = self.plans.as_ref().ok_or(Fault::Restricted)?;
        let id = records::id(&args.plan_id).map_err(|_| Fault::Invalid)?;
        let plan = store
            .0
            .lock()
            .map_err(|_| Fault::Busy)?
            .get(&args.plan_id)
            .cloned()
            .ok_or(Fault::Restricted)?;
        let request = Ticket {
            plan,
            vault: self.context.vault.clone(),
            scope: self.identity.clone(),
        };
        let mut context =
            Context::new(self.context.home.clone(), self.context.vault.clone(), true)?;
        context.caller = self.context.caller.clone();
        let review = Review {
            request,
            context,
            id,
        };
        let local = self.context.local(false)?.ok_or(Fault::Missing)?;
        let _lock = local.lock(local.local_id(false)?)?;
        review.validate()?;
        let raw = serde_json::to_vec(&review.request).map_err(|_| Fault::Invalid)?;
        local.agent_put(id, AgentRecord::Request, &raw)?;
        Ok(json!({"plan_id":args.plan_id,"status":"awaiting_human"}))
    }
}
