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
#[derive(serde::Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Grant {
    hash: String,
    excess: Option<Excess>,
    target: Option<String>,
}
pub struct Review {
    request: Ticket,
    context: Context,
    id: Uuid,
}

/// An owner can refuse a pending request without rebuilding the plan,
/// disclosing its inputs, or contacting the requested source.
pub struct DeclineReview {
    home: PathBuf,
    id: Uuid,
    local: Directory,
    host: Uuid,
    stamps: [Stamp; 3],
    binding: String,
    summary: Value,
}

impl DeclineReview {
    pub fn binding(&self) -> &str {
        &self.binding
    }
    pub fn summary(&self) -> Value {
        self.summary.clone()
    }
    fn stamps(local: &Directory, id: Uuid) -> Result<[Stamp; 3]> {
        let stamp = |name: &str| -> Result<Stamp> {
            local.require_private_data(name)?;
            Ok(Stamp::read(&local.read(name)?)?)
        };
        Ok([
            stamp("host.id")?,
            stamp("agent-signing.key")?,
            stamp(&format!("agent-{id}.request"))?,
        ])
    }
    fn current(&self) -> Result<()> {
        self.local.require_local_write()?;
        if Directory::absolute(&self.home)?.identity() != self.local.identity()
            || self.local.local_id(false)? != self.host
            || Self::stamps(&self.local, self.id)? != self.stamps
        {
            return Err(Fault::Changed);
        }
        if !awaiting(&self.local.entries()?, self.id) {
            return Err(Fault::Replay);
        }
        Ok(())
    }
    pub fn decline(self, typed: &str) -> Result<()> {
        if typed != self.id.to_string() {
            return Err(Fault::Cancelled);
        }
        self.current()?;
        let lock = self.local.lock(self.host)?;
        let (binding, summary) =
            Review::pending_request(&self.home, &self.local, self.id)?.ok_or(Fault::Expired)?;
        if binding != self.binding || summary != self.summary {
            return Err(Fault::Changed);
        }
        self.current()?;
        lock.verify()?;
        if Timestamp::now().as_second()
            >= summary
                .get("expires_at")
                .and_then(Value::as_i64)
                .ok_or(Fault::Invalid)?
        {
            return Err(Fault::Expired);
        }
        self.local
            .agent_put(self.id, AgentRecord::Declined, binding.as_bytes())?;
        lock.verify()?;
        if self.local.agent_read(self.id, AgentRecord::Declined)? != binding.as_bytes() {
            return Err(Fault::Changed);
        }
        Ok(())
    }
}

// Do not require a signing key before publication of the very first request.
// An unreadable or invalid refusal must never enable a grant.
fn not_declined(local: &Directory, id: Uuid) -> Result<()> {
    if optional(local.read(&format!("agent-{id}.declined")))?.is_some() {
        local.agent_read(id, AgentRecord::Declined)?;
        return Err(Fault::Replay);
    }
    Ok(())
}

// Directory::entries is sorted. Any companion record (including a claim
// without its grant) or receipt can suppress a row, never create one.
fn awaiting(entries: &[(String, bool)], id: Uuid) -> bool {
    let prefix = format!("agent-{id}.");
    let receipt = format!("{id}.receipt");
    if entries
        .binary_search_by(|(name, _)| name.cmp(&receipt))
        .is_ok()
    {
        return false;
    }
    let start = entries.partition_point(|(name, _)| name < &prefix);
    let mut records = entries
        .iter()
        .skip(start)
        .take_while(|(name, _)| name.starts_with(&prefix));
    matches!(records.next(), Some((name, false)) if name.strip_prefix(&prefix) == Some("request"))
        && records.next().is_none()
}

fn supported(plan: &Plan) -> bool {
    if plan.network || !plan.offline {
        return online::pinned(plan);
    }
    if let Input::Destroy { model } = &plan.input {
        return plan.caller.starts_with("mcp.full.")
            && plan.permanent
            && plan.effect == Effect::Permanent
            && matches!(plan.deletions.as_slice(),[one] if &one.model.id==model);
    }
    if plan.permanent || !plan.deletions.is_empty() {
        return false;
    }
    matches!(plan.input,Input::Add{ref kind,item:None,..} if kind=="folder")
        || matches!(
            plan.input,
            Input::Check { .. } | Input::Remove { .. } | Input::Copy { .. }
        )
}
impl Review {
    pub fn review_decline(home: PathBuf, id: &str) -> Result<DeclineReview> {
        let id = records::id(id).map_err(|_| Fault::Invalid)?;
        let home = host_path(home)?;
        let local = Directory::absolute(&home)?;
        let host = local.local_id(false)?;
        let stamps = DeclineReview::stamps(&local, id)?;
        if !awaiting(&local.entries()?, id) {
            return Err(Fault::Replay);
        }
        let (binding, summary) = Self::pending_request(&home, &local, id)?.ok_or(Fault::Expired)?;
        let review = DeclineReview {
            home,
            id,
            local,
            host,
            stamps,
            binding,
            summary,
        };
        review.current()?;
        Ok(review)
    }
    pub fn plan(&self) -> &Plan {
        &self.request.plan
    }
    pub fn vault(&self) -> &Path {
        &self.request.vault
    }
    pub fn load(home: PathBuf, id: &str, offline: bool) -> Result<Self> {
        let review = Self::read_request(home, id)?;
        if offline && review.plan().network {
            return Err(Fault::Offline);
        }
        review.validate()?;
        Ok(review)
    }
    fn read_request(home: PathBuf, id: &str) -> Result<Self> {
        let id = records::id(id).map_err(|_| Fault::Invalid)?;
        let local = Directory::absolute(&host_path(home.clone())?)?;
        Self::read_request_at(home, &local, id)
    }
    fn read_request_at(home: PathBuf, local: &Directory, id: Uuid) -> Result<Self> {
        let raw = local.agent_read(id, AgentRecord::Request)?;
        let request: Ticket =
            serde_json::from_value(records::parse(&raw).map_err(|_| Fault::Damage)?)
                .map_err(|_| Fault::Damage)?;
        let mut context = Context::new(home, request.vault.clone(), !request.plan.network)?;
        let caller = &request.plan.caller;
        records::id(
            caller
                .strip_prefix("mcp.save.")
                .or_else(|| caller.strip_prefix("mcp.full."))
                .ok_or(Fault::Restricted)?,
        )
        .map_err(|_| Fault::Restricted)?;
        context.caller = caller.clone();
        let review = Self {
            request,
            context,
            id,
        };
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
            || p.trust_change
            || p.execution
            || p.disclosure
            || p.plan_hash != p.digest()?
            || self.request.scope != self.context.scope()?
        {
            return Err(Fault::Restricted);
        }
        let local = self.context.local(false)?.ok_or(Fault::Missing)?;
        not_declined(&local, self.id)?;
        let current = self.context.build(
            p.input.clone(),
            self.id,
            p.created_at,
            Some((p, &p.private_context)),
        )?;
        not_declined(&local, self.id)?;
        if current.plan_hash != p.plan_hash {
            return Err(Fault::Changed);
        }
        Ok(())
    }
    fn budget_at(&self, local: &Directory) -> Result<Option<Excess>> {
        if self.plan().copy_bytes == 0 {
            return Ok(None);
        }
        read_ledger(local)?.0.excess(allowance(self.plan())?)
    }
    pub fn budget(&self) -> Result<Option<Excess>> {
        let local = self.context.local(false)?.ok_or(Fault::Missing)?;
        let _lock = local.lock(local.local_id(false)?)?;
        not_declined(&local, self.id)?;
        self.budget_at(&local)
    }
    pub fn approve(
        self,
        typed: &str,
        excess: Option<Excess>,
        confirmation: Option<&str>,
        target: Option<String>,
    ) -> Result<()> {
        if excess.as_ref().map(|x| x.total.to_string()).as_deref() != confirmation {
            return Err(Fault::Cancelled);
        }

        if self
            .plan()
            .permanent
            .then(|| self.plan().confirmation())
            .transpose()?
            != target.as_deref()
        {
            return Err(Fault::Cancelled);
        }
        if typed != self.plan().plan_id {
            return Err(Fault::Cancelled);
        }
        let local = self.context.local(false)?.ok_or(Fault::Missing)?;
        let lock = local.lock(local.local_id(false)?)?;
        not_declined(&local, self.id)?;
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
        if self.budget_at(&local)? != excess {
            return Err(Fault::Changed);
        }
        if self.context.scope_at(Some(&local))? != self.request.scope {
            return Err(Fault::Changed);
        }
        let grant = Grant {
            hash: self.plan().plan_hash.clone(),
            excess,
            target,
        };
        lock.verify()?;
        not_declined(&local, self.id)?;
        local.agent_put(
            self.id,
            AgentRecord::Approved,
            &serde_json::to_vec(&grant).map_err(|_| Fault::Invalid)?,
        )?;
        Ok(())
    }
}
pub(super) struct Plans(Mutex<BTreeMap<String, Plan>>);
impl Look {
    pub fn delegated(mut self, full: bool) -> Result<Self> {
        if !self.inventory || self.plans.is_some() {
            return Err(Fault::Restricted);
        }
        let level = if full { "full" } else { "save" };
        self.context.caller = format!("mcp.{level}.{}", Uuid::now_v7());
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
        let context = self.review_context(&request.plan)?;
        let review = Review {
            request,
            context,
            id,
        };
        let local = self.context.local(false)?.ok_or(Fault::Missing)?;
        let _lock = local.lock(local.local_id(false)?)?;
        review.validate()?;
        let raw = serde_json::to_vec(&review.request).map_err(|_| Fault::Invalid)?;
        if self.context.scope_at(Some(&local))? != self.identity {
            return Err(Fault::Changed);
        }
        local.agent_put(id, AgentRecord::Request, &raw)?;
        Ok(json!({"plan_id":args.plan_id,"status":"awaiting_human"}))
    }
}

impl Review {
    fn authorised(&self, local: &Directory) -> Result<Grant> {
        not_declined(local, self.id)?;
        let plan = self.plan();
        let now = Timestamp::now().as_second();
        if now < plan.created_at || now >= plan.expires_at {
            return Err(Fault::Expired);
        }
        if self.context.scope_at(Some(local))? != self.request.scope {
            return Err(Fault::Changed);
        }
        let raw = local.agent_read(self.id, AgentRecord::Approved)?;
        let grant: Grant = serde_json::from_slice(&raw).map_err(|_| Fault::Damage)?;
        if grant.target.as_deref() != plan.permanent.then(|| plan.confirmation()).transpose()?
            || grant.hash != plan.plan_hash
            || local.agent_read(self.id, AgentRecord::Request)?
                != serde_json::to_vec(&self.request).map_err(|_| Fault::Damage)?
            || optional(local.read(&format!("{}.receipt", self.id)))?.is_some()
        {
            return Err(Fault::Restricted);
        }
        Ok(grant)
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct JobId {
    job_id: String,
}

#[derive(serde::Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Claim {
    job_id: String,
    caller: String,
    hash: String,
    total: u64,
    launch_by: i64,
}
impl Claim {
    fn read(local: &Directory, id: Uuid) -> Result<Self> {
        let data = local.agent_read(id, AgentRecord::Claimed)?;
        serde_json::from_slice(&data).map_err(|_| Fault::Damage)
    }
    fn check(&self, review: &Review) -> Result<()> {
        let p = review.plan();
        if self.hash != p.plan_hash
            || self.caller != p.caller
            || self.total != allowance(p)?
            || self.launch_by > p.expires_at
        {
            return Err(Fault::Changed);
        }
        Ok(())
    }
    fn snapshot(&self, local: &Directory, id: Uuid, cancel: bool) -> Result<Value> {
        use AgentRecord::*;
        if *self != Self::read(local, id)? {
            return Err(Fault::Changed);
        }
        // The first writer wins the same exclusive name, including when
        // cancellation races the last preflight before the operation receipt.
        let read = |kind| optional(local.agent_read(id, kind));
        if cancel {
            let state = if read(Decision)?.is_none()
                && local.agent_put(id, Decision, b"cancelled").is_ok()
            {
                "cancelled"
            } else {
                if self.total == 0
                    || read(Decision)?.as_deref() != Some(b"applying")
                    || !local.worker_running(id)?
                    || read(Outcome)?.is_some()
                {
                    return Err(Fault::Restricted);
                }
                local.agent_put(id, TransferGate, b"stop")?;
                "cancelling"
            };
            // Acknowledgement is final once the exclusive record is synced.
            // A concurrently replaced progress sample cannot invalidate it.
            return Ok(json!({"job_id":self.job_id,"state":state}));
        }
        // Read the irreversible decision after checking liveness, so a
        // worker that exited during observation cannot mask its outcome.
        let started = local.worker_started(id)?;
        let late = Timestamp::now().as_second() > self.launch_by;
        let interrupted = (started || late) && !local.worker_running(id)?;
        let decision = read(Decision)?;
        let (state, phase) = match decision.as_deref() {
            Some(b"cancelled") => ("cancelled", None),
            Some(b"failed") => ("failed", None),
            Some(b"applying") => {
                let running = local.worker_running(id)?;
                match read(Outcome)?.as_deref() {
                    Some(b"cancelled") => ("cancelled", None),
                    Some(b"succeeded") => ("succeeded", Some("finished")),
                    Some(b"needs_review") => ("needs_review", None),
                    None if !running => ("needs_review", None),
                    None if read(TransferGate)?.as_deref() == Some(b"stop") => {
                        ("cancelling", Some("copying"))
                    }
                    None => {
                        let phase = if read(Repairing)?.is_some() {
                            "repairing"
                        } else if read(Checking)?.is_some() {
                            "checking"
                        } else if self.total > 0 {
                            if read(TransferGate)?.is_some() {
                                "sealing"
                            } else {
                                "copying"
                            }
                        } else {
                            "started"
                        };
                        ("applying", Some(phase))
                    }
                    _ => return Err(Fault::Damage),
                }
            }
            None if interrupted => ("needs_review", None),
            None => ("preflight", None),
            _ => return Err(Fault::Damage),
        };
        let measured = read(Measured)?;
        let bytes = if let Some(value) = measured {
            Some(amount(&value, self.total)?)
        } else if state == "applying" || state == "cancelling" {
            // Atomic progress replacement can race descriptor validation.
            // Reopen and verify a fresh signed sample once on that race.
            read(Progress)
                .or_else(|_| read(Progress))?
                .map(|v| amount(&v, self.total))
                .transpose()?
        } else {
            None
        };
        Ok(json!({"job_id":self.job_id,"state":state,"phase":phase,
            "completed_bytes":bytes,"total_bytes":self.total}))
    }
}

#[derive(Default)]
pub(super) struct Jobs(Mutex<BTreeMap<String, (Uuid, Claim)>>);
impl Jobs {
    pub(super) fn status(&self, context: &Context, args: JobId, cancel: bool) -> Result<Value> {
        let jobs = self.0.lock().map_err(|_| Fault::Busy)?;
        let (id, claim) = jobs.get(&args.job_id).ok_or(Fault::Restricted)?;
        if claim.caller != context.caller {
            return Err(Fault::Restricted);
        }
        claim.snapshot(&context.local(false)?.ok_or(Fault::Missing)?, *id, cancel)
    }
}

impl Review {
    fn verify_job_scope(&self, local: &Directory) -> Result<()> {
        if self.plan().plan_id != self.id.to_string()
            || self.request.scope != self.context.scope_at(Some(local))?
        {
            return Err(Fault::Changed);
        }
        local.verify()?;
        Ok(())
    }
    // A claim authenticates a worker, but only the signed request binds it
    // to the original profile and vault. Do not rebuild the plan here:
    // inspecting a detached job must remain offline after approval expires.
    fn owner_job(home: &Path, local: &Directory, id: Uuid) -> Result<(Self, Claim)> {
        let claim = Claim::read(local, id)?;
        records::id(&claim.job_id).map_err(|_| Fault::Damage)?;
        let review = Self::read_request_at(home.to_owned(), local, id)?;
        claim.check(&review)?;
        if review.plan().digest()? != claim.hash {
            return Err(Fault::Changed);
        }
        review.verify_job_scope(local)?;
        Ok((review, claim))
    }
    fn job_status(home: &Path, local: &Directory, id: Uuid) -> Result<(Self, Value)> {
        let (review, claim) = Self::owner_job(home, local, id)?;
        let status = claim.snapshot(local, id, false)?;
        review.verify_job_scope(local)?;
        Ok((review, status))
    }
    fn job_summary(home: &Path, local: &Directory, id: Uuid) -> Result<Value> {
        let (review, status) = Self::job_status(home, local, id)?;
        let job_id = status
            .get("job_id")
            .and_then(Value::as_str)
            .ok_or(Fault::Damage)?;
        let state = status
            .get("state")
            .and_then(Value::as_str)
            .ok_or(Fault::Damage)?;
        Ok(json!({"plan_id":id.to_string(),"job_id":job_id,
            "action":review.plan().input.id(),"state":state}))
    }
    /// Owner-only discovery of requests. Never call load/validate here:
    /// rebuilding a Hub plan can contact the source. Only the trusted
    /// terminal can revalidate costs, show private details and grant approval.
    pub fn list_approvals(home: PathBuf, offset: usize) -> Result<Value> {
        Self::approval_page(home, offset, || Ok(()))
    }

    fn approval_page(
        home: PathBuf,
        offset: usize,
        before_recheck: impl FnOnce() -> Result<()>,
    ) -> Result<Value> {
        const PAGE: usize = 32;
        let home = host_path(home)?;
        let Some(local) = optional(Directory::absolute(&home))? else {
            return Ok(json!({"approvals":[],"unavailable":0,"next_offset":null}));
        };
        local.require_local_write()?;
        let entries = local.entries()?;
        let mut ids = entries
            .iter()
            .rev()
            .filter_map(|(name, dir)| {
                if *dir {
                    return None;
                }
                records::id(name.strip_prefix("agent-")?.strip_suffix(".request")?).ok()
            })
            .skip(offset);
        let mut candidates = Vec::new();
        let mut unavailable = 0;
        for id in ids.by_ref().take(PAGE) {
            if !awaiting(&entries, id) {
                continue;
            }
            match Self::pending_request(&home, &local, id) {
                Ok(Some((binding, _))) => candidates.push((id, binding)),
                Ok(None) => (),
                Err(_) => unavailable += 1,
            }
        }
        let next = ids.next().and_then(|_| offset.checked_add(PAGE));
        before_recheck()?;
        let mut checked = Vec::new();
        for (id, binding) in candidates {
            match Self::pending_request(&home, &local, id) {
                Ok(Some((current, row))) if current == binding => checked.push((id, row)),
                Ok(None) => (),
                _ => unavailable += 1,
            }
        }
        let current = local.entries()?;
        local.require_local_write()?;
        local.verify()?;
        let now = Timestamp::now().as_second();
        let approvals = checked
            .into_iter()
            .filter_map(|(id, row)| {
                (awaiting(&current, id) && row.get("expires_at")?.as_i64()? > now).then_some(row)
            })
            .collect::<Vec<_>>();
        Ok(json!({"approvals":approvals,"unavailable":unavailable,"next_offset":next}))
    }

    fn pending_request(
        home: &Path,
        local: &Directory,
        id: Uuid,
    ) -> Result<Option<(String, Value)>> {
        Self::read_request_at(home.to_owned(), local, id)?.pending_row(local)
    }

    fn pending_row(&self, local: &Directory) -> Result<Option<(String, Value)>> {
        let p = self.plan();
        let now = Timestamp::now().as_second();
        if p.expires_at <= now {
            return Ok(None);
        }
        if p.created_at > now
            || !supported(p)
            || p.trust_change
            || p.execution
            || p.disclosure
            || p.digest()? != p.plan_hash
        {
            return Err(Fault::Restricted);
        }
        self.verify_job_scope(local)?;
        Ok(Some((
            digest(&self.request)?,
            json!({
                "plan_id":p.plan_id, "action":p.input.id(), "effect":p.effect,
                "network":p.network, "expires_at":p.expires_at
            }),
        )))
    }

    /// Owner-only historical costs. Never rebuild, refresh or grant a request.
    pub fn pending_estimate(home: PathBuf, id: &str) -> Result<Value> {
        Self::estimate_checked(home, id, || Ok(()))
    }

    fn estimate_checked(
        home: PathBuf,
        id: &str,
        before_recheck: impl FnOnce() -> Result<()>,
    ) -> Result<Value> {
        let held = Self::review_decline(home, id)?;
        let review = Self::read_request_at(held.home.clone(), &held.local, held.id)?;
        let plan = review.plan();
        if !online::pinned(plan) {
            return Err(Fault::Restricted);
        }
        let vault = review.context.open()?;
        let generation = vault.generation(review.vault())?;
        if plan.vault_id != Some(vault.id.to_string()) {
            return Err(Fault::Changed);
        }
        let remote = plan.remote.as_ref().ok_or(Fault::Damage)?;
        let estimate = json!({
            "created_at":plan.created_at,"files":remote.selected.len(),
            "missing_count":remote.missing.len(),"download_bytes":plan.download_bytes,
            "peak_bytes":plan.peak_bytes,"recovery_bytes":remote.recovery_bytes,
            "index_bytes":remote.index_bytes,
        });
        before_recheck()?;
        generation
            .verify_vault(&vault, review.vault())
            .map_err(|_| Fault::Changed)?;
        let (binding, summary) = review.pending_row(&held.local)?.ok_or(Fault::Expired)?;
        if binding != held.binding || summary != held.summary {
            return Err(Fault::Changed);
        }
        held.current()?;
        if Timestamp::now().as_second() >= plan.expires_at {
            return Err(Fault::Expired);
        }
        Ok(json!({"summary":summary,"estimate":estimate}))
    }

    /// Owner-only discovery. Never pass file names or unverified IDs to the
    /// caller. Count inaccessible jobs toward the page limit to bound work.
    pub fn list_jobs(home: PathBuf, offset: usize) -> Result<Value> {
        const PAGE: usize = 32;
        let home = host_path(home)?;
        let Some(local) = optional(Directory::absolute(&home))? else {
            return Ok(json!({"jobs":[],"unavailable":0,"next_offset":null}));
        };
        local.require_local_write()?;
        let entries = local.entries()?;
        let mut ids = entries
            .iter()
            .rev()
            .filter_map(|(name, dir)| {
                if *dir {
                    return None;
                }
                records::id(name.strip_prefix("agent-")?.strip_suffix(".claimed")?).ok()
            })
            .skip(offset);
        let mut jobs = Vec::new();
        let mut unavailable = 0;
        for id in ids.by_ref().take(PAGE) {
            match Self::job_summary(&home, &local, id) {
                Ok(job) => jobs.push(job),
                Err(_) => unavailable += 1,
            }
        }
        let next = ids.next().and_then(|_| offset.checked_add(PAGE));
        local.require_local_write()?;
        local.verify()?;
        Ok(json!({"jobs":jobs,"unavailable":unavailable,"next_offset":next}))
    }
    fn read_status(home: PathBuf, id: &str) -> Result<(Self, Value)> {
        let id = records::id(id).map_err(|_| Fault::Invalid)?;
        let home = host_path(home)?;
        let local = Directory::absolute(&home)?;
        local.require_local_write()?;
        Self::job_status(&home, &local, id)
    }
    pub fn inspect_job(home: PathBuf, id: &str) -> Result<Value> {
        Self::read_status(home, id).map(|(_, status)| status)
    }
    /// Only the owner's explicit detail view needs the caller to confirm a
    /// stop. Do not include it in summaries, protocol replies or helper data.
    pub fn desktop_job(home: PathBuf, id: &str) -> Result<Value> {
        let (review, mut status) = Self::read_status(home, id)?;
        let fields = status.as_object_mut().ok_or(Fault::Damage)?;
        let plan = review.plan();
        fields.insert("plan_id".into(), json!(plan.plan_id));
        fields.insert("caller".into(), json!(plan.caller));
        fields.insert("action".into(), json!(plan.input.id()));
        Ok(status)
    }
    /// A detached job may outlive its plan. Stopping it requires no new
    /// network probe or approval and must never renew the original grant.
    pub fn cancel_job(
        home: PathBuf,
        id: &str,
        confirm: impl FnOnce(&str, &str) -> Result<String>,
    ) -> Result<Value> {
        let id = records::id(id).map_err(|_| Fault::Invalid)?;
        let home = host_path(home)?;
        let local = Directory::absolute(&home)?;
        local.require_local_write()?;
        let (review, claim) = Self::owner_job(&home, &local, id)?;
        let read = |kind| optional(local.agent_read(review.id, kind));
        match read(AgentRecord::Decision)?.as_deref() {
            None if Timestamp::now().as_second() <= claim.launch_by
                || local.worker_running(review.id)? => {}
            Some(b"applying")
                if claim.total > 0
                    && local.worker_running(review.id)?
                    && read(AgentRecord::TransferGate)?.is_none()
                    && read(AgentRecord::Outcome)?.is_none() => {}
            _ => return Err(Fault::Restricted),
        }
        if confirm(&claim.caller, &claim.job_id)? != claim.job_id {
            return Err(Fault::Cancelled);
        }
        if Self::owner_job(&home, &local, id)?.1 != claim {
            return Err(Fault::Changed);
        }
        claim.snapshot(&local, review.id, true)
    }
    pub fn worker(home: PathBuf, input: impl Read) -> Result<()> {
        let mut input = input.take(101);
        let mut id = [0; 36];
        let mut proof = [0; 64];
        input.read_exact(&mut id).map_err(|_| Fault::Invalid)?;
        input.read_exact(&mut proof).map_err(|_| Fault::Invalid)?;
        if input.read(&mut [0]).map_err(|_| Fault::Invalid)? != 0 {
            return Err(Fault::Invalid);
        }
        let key = std::str::from_utf8(&id).map_err(|_| Fault::Invalid)?;
        let id = records::id(key).map_err(|_| Fault::Invalid)?;
        let local = Directory::absolute(&host_path(home.clone())?)?;
        let lease = local.worker_lease(id, proof)?;
        let mut committing = false;
        let result = (|| {
            let claim = Claim::read(&local, id)?;
            if Timestamp::now().as_second() > claim.launch_by {
                return Err(Fault::Expired);
            }
            let review = Self::read_request(home, key)?;
            claim.check(&review)?;
            #[cfg(feature = "https")]
            if review.plan().network {
                return std::thread::scope(|scope| {
                    let (finish, watch) = std::sync::mpsc::channel::<()>();
                    let signal = rlq_source::hub::cancellation();
                    let dir = &local;
                    let held = &lease;
                    // Do not wait for the next payload chunk to notice a stop
                    // while the transport is stalled or backing off.
                    let monitor = std::thread::Builder::new()
                        .spawn_scoped(scope, move || -> Result<()> {
                            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                                watch.recv_timeout(std::time::Duration::from_millis(120))
                            {
                                let stop = || -> Result<bool> {
                                    held.verify(dir)?;
                                    match optional(dir.agent_read(id, AgentRecord::Decision))?
                                        .as_deref()
                                    {
                                        None => Ok(false),
                                        Some(b"applying") => Ok(optional(
                                            dir.agent_read(id, AgentRecord::TransferGate),
                                        )?
                                        .as_deref()
                                            == Some(b"stop")),
                                        _ => Ok(true),
                                    }
                                };
                                let stopped = stop();
                                if stopped != Ok(false) {
                                    signal.store(true, std::sync::atomic::Ordering::SeqCst);
                                    stopped?;
                                    break;
                                }
                            }
                            Ok(())
                        })
                        .map_err(|_| Fault::Busy)?;
                    let outcome = review.run_job(&local, &lease, &claim, &mut committing);
                    drop(finish);
                    monitor.join().map_err(|_| Fault::Storage)??;
                    outcome
                });
            }
            review.run_job(&local, &lease, &claim, &mut committing)
        })();
        lease.verify(&local)?;
        if committing {
            let state: &[u8] = if matches!(result, Err(Fault::Cancelled)) {
                b"cancelled"
            } else if result.is_ok() {
                b"succeeded"
            } else {
                b"needs_review"
            };
            local.agent_put(id, AgentRecord::Outcome, state)?;
        } else if optional(local.agent_read(id, AgentRecord::Decision))?.is_none() {
            local.agent_put(id, AgentRecord::Decision, b"failed")?;
        }
        result
    }
    fn run_job(
        &self,
        local: &Directory,
        lease: &rlq_vault::fsx::WorkerLease,
        claim: &Claim,
        committing: &mut bool,
    ) -> Result<()> {
        use AgentRecord::*;
        let active = || -> Result<()> {
            lease.verify(local)?;
            if optional(local.agent_read(self.id, Decision))?.is_some() {
                return Err(Fault::Cancelled);
            }
            Ok(())
        };
        active()?;
        let host = local.local_id(false)?;
        let grant = self.authorised(local)?;
        self.validate()?;
        active()?;
        let p = self.plan();
        let maximum = allowance(p)?;
        let reservation = (maximum > 0)
            .then(|| {
                self.context.reserve_with_id(
                    self.id,
                    maximum,
                    grant.excess.as_ref(),
                    Some((local, host)),
                )
            })
            .transpose()?;
        let meter = Meter {
            local,
            lease,
            id: self.id,
            total: maximum,
            done: Default::default(),
            stopped: Default::default(),
        };
        let result = self.context.apply_guarded(
            &p.input,
            p,
            Approval::delegated(p, grant.target.as_deref())?,
            |e| {
                let record = match e.phase.as_str() {
                    "checking" => Checking,
                    "repairing" => Repairing,
                    _ => return,
                };
                // Progress is advisory. Never abort a write to publish a phase.
                let _ = local.agent_put(self.id, record, e.phase.as_bytes());
            },
            |current| {
                if self.authorised(current)? != grant {
                    return Err(Fault::Changed);
                }
                if current.identity() != local.identity()
                    || Claim::read(current, self.id)? != *claim
                    || self.context.scope()? != self.request.scope
                {
                    return Err(Fault::Changed);
                }
                lease.begin_apply(current)?;
                *committing = true;
                Ok(())
            },
            &|step| meter.step(step),
        );
        if let Some(r) = reservation {
            lease.verify(local)?;
            let actual = meter.done.get();
            local.agent_put(self.id, Measured, &actual.to_be_bytes())?;
            r.settle(actual)?;
            if meter.stopped.get() {
                return Err(Fault::Cancelled);
            }
        }
        result.map(|_| ())
    }
}

#[cfg(target_os = "linux")]
fn executable() -> Result<PathBuf> {
    Ok("/proc/self/exe".into())
}
#[cfg(target_os = "macos")]
fn executable() -> Result<PathBuf> {
    Ok(rlq_vault::fsx::trusted_worker_path()?)
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn executable() -> Result<PathBuf> {
    Err(Fault::Unsupported)
}

impl Look {
    pub(super) fn submit(&self, args: PlanId) -> Result<Value> {
        use std::{
            io::Write,
            os::unix::process::CommandExt,
            process::{Command, Stdio},
        };
        let store = self.plans.as_ref().ok_or(Fault::Restricted)?;
        let id = records::id(&args.plan_id).map_err(|_| Fault::Invalid)?;
        let mut plans = store.0.lock().map_err(|_| Fault::Busy)?;
        let plan = plans.get(&args.plan_id).cloned().ok_or(Fault::Restricted)?;
        let mut jobs = self.jobs.0.lock().map_err(|_| Fault::Busy)?;
        if jobs.len() >= 128 {
            return Err(Fault::Busy);
        }
        let context = self.review_context(&plan)?;
        let job_id = Uuid::now_v7().to_string();
        let claim = Claim {
            job_id: job_id.clone(),
            caller: plan.caller.clone(),
            hash: plan.plan_hash.clone(),
            total: allowance(&plan)?,
            launch_by: (Timestamp::now().as_second() + 30).min(plan.expires_at),
        };
        let review = Review {
            id,
            request: Ticket {
                plan,
                vault: context.vault.clone(),
                scope: self.identity.clone(),
            },
            context,
        };
        let exe = executable()?;
        let local = self.context.local(false)?.ok_or(Fault::Missing)?;
        let proof = {
            let _lock = local.lock(local.local_id(false)?)?;
            review.authorised(&local)?;
            local.agent_put(
                id,
                AgentRecord::Claimed,
                &serde_json::to_vec(&claim).map_err(|_| Fault::Invalid)?,
            )?;
            local.launch_proof(id)?
        };
        plans.remove(&args.plan_id);
        let mut command = Command::new(exe);
        command
            .arg("--agent-worker")
            .env_clear()
            .env("RELIQUARY_HOME", &self.context.home);
        if review.plan().network {
            if std::env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1") {
                return Err(Fault::Offline);
            }
            #[cfg(feature = "https")]
            rlq_source::hub::configure_worker(&mut command);
        } else {
            command.env("RELIQUARY_OFFLINE", "1");
        }
        let mut child = command
            .current_dir("/")
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| Fault::Storage)?;
        let mut pipe = child.stdin.take().ok_or(Fault::Storage)?;
        std::thread::Builder::new()
            .spawn(move || {
                let _ = child.wait();
            })
            .map_err(|_| Fault::Busy)?;
        pipe.write_all(args.plan_id.as_bytes())
            .and_then(|()| pipe.write_all(&proof))
            .map_err(|_| Fault::Storage)?;
        drop(pipe);
        jobs.insert(job_id.clone(), (id, claim));
        Ok(json!({"job_id":job_id}))
    }
}

fn amount(raw: &[u8], max: u64) -> Result<u64> {
    let n = u64::from_be_bytes(raw.try_into().map_err(|_| Fault::Damage)?);
    if n > max {
        return Err(Fault::Damage);
    }
    Ok(n)
}
pub(super) fn interrupted_charge(local: &Directory, id: Uuid, max: u64) -> Result<u64> {
    use AgentRecord::*;
    if Claim::read(local, id)?.total != max {
        return Err(Fault::Damage);
    }
    if let Some(raw) = optional(local.agent_read(id, Measured))? {
        return amount(&raw, max);
    }
    // Once a transfer could have started, its last reported progress is
    // only a lower bound. Account for the full possible amount on a crash.
    // A deleted applying record can be followed by a fresh cancellation.
    // Only a signed measurement proves a smaller charge for a reservation.
    Ok(max)
}
struct Meter<'a> {
    lease: &'a rlq_vault::fsx::WorkerLease,
    local: &'a Directory,
    id: Uuid,
    total: u64,
    done: std::cell::Cell<u64>,
    stopped: std::cell::Cell<bool>,
}
impl Meter<'_> {
    fn step(&self, step: disk::TransferStep) -> std::result::Result<(), Failure> {
        use AgentRecord::*;
        self.lease.verify(self.local)?;
        if self.total == 0 {
            return match step {
                disk::TransferStep::Publish => Ok(()),
                _ => Err(Failure::io(ErrorKind::InvalidData)),
            };
        }
        match step {
            disk::TransferStep::Payload(n) => {
                let prior = self.done.get();
                let next = prior
                    .checked_add(n)
                    .filter(|v| *v <= self.total)
                    .ok_or(Failure::io(ErrorKind::InvalidData))?;
                self.done.set(next);
                if prior != 0 && (prior >> 23) == (next >> 23) {
                    return Ok(());
                }
                self.local
                    .agent_put(self.id, Progress, &next.to_be_bytes())?;
                match self.local.agent_read(self.id, TransferGate) {
                    Err(Failure(ErrorKind::NotFound, ..)) => return Ok(()),
                    Err(e) => return Err(e),
                    Ok(value) if value != b"stop" => {
                        return Err(Failure::io(ErrorKind::InvalidData));
                    }
                    _ => {}
                }
            }
            disk::TransferStep::Publish => {
                if let Err(e) = self.local.agent_put(self.id, TransferGate, b"seal") {
                    if self.local.agent_read(self.id, TransferGate)? != b"stop" {
                        return Err(e);
                    }
                } else {
                    return Ok(());
                }
            }
        }
        self.stopped.set(true);
        Err(Failure::io(ErrorKind::Interrupted))
    }
}

impl Look {
    // An operator can select one signed local job. No job or approval
    // identifier is shared with the model, even in the tool's schema.
    #[cfg(feature = "https")]
    pub(in crate::local) fn select_job(mut self, key: Option<&str>) -> Result<Self> {
        if let Some(id) = key {
            self.job_preview(id)?;
            self.selected_job = Some(id.into());
        }
        Ok(self)
    }
    pub(super) fn job_preview(&self, key: &str) -> Result<Value> {
        if !self.inventory || self.plans.is_some() || self.context.scope()? != self.identity {
            return Err(Fault::Restricted);
        }
        let review = Review::read_request(self.context.home.clone(), key)?;
        let plan = review.plan();
        let selected = self.context.open()?;
        if review.vault() != self.context.vault
            // Backup plans store the destination in vault_id. The signed
            // ticket binds the source descriptor, device and directory.
            || review.request.scope!=self.identity
            || plan.plan_id != key
            || plan.digest()? != plan.plan_hash
        {
            return Err(Fault::Restricted);
        }
        let local = self.context.local(false)?.ok_or(Fault::Missing)?;
        let claim = Claim::read(&local, review.id)?;
        claim.check(&review)?;
        let mut snapshot = claim.snapshot(&local, review.id, false)?;
        snapshot
            .as_object_mut()
            .ok_or(Fault::Invalid)?
            .remove("job_id");
        selected.unchanged()?;
        Ok(snapshot)
    }
}

impl Look {
    #[cfg(feature = "https")]
    pub(in crate::local) fn select_save(mut self, key: Option<&str>) -> Result<Self> {
        if let Some(id) = key {
            self.cached_save = Some((id.into(), self.cached_preview(id)?))
        }
        Ok(self)
    }

    pub(in crate::local) fn cached_preview(&self, key: &str) -> Result<Value> {
        if !self.inventory
            || self.plans.is_some()
            || self.save.is_some()
            || self.context.scope()? != self.identity
        {
            return Err(Fault::Restricted);
        }
        let review = Review::read_request(self.context.home.clone(), key)?;
        let p = review.plan();
        if review.vault() != self.context.vault
            || review.request.scope != self.identity
            || p.plan_id != key
            || p.digest()? != p.plan_hash
            || !online::pinned(p)
        {
            return Err(Fault::Restricted);
        }
        let Input::Hub { repo, .. } = &p.input else {
            return Err(Fault::Invalid);
        };
        let remote = p.remote.as_ref().ok_or(Fault::Invalid)?;
        // Historical costs only. No fetch, new approval or reusable plan.
        Ok(
            json!({"action":"save","cached":true,"preview_only":true,"refresh_required":true,
            "requires_approval":true,"network":false,"execution":false,"created_at":p.created_at,
            "repo":repo,"revision":remote.revision,"variant":"archive","files":remote.selected.len(),
            "download_bytes":p.download_bytes,"peak_bytes":p.peak_bytes,
            "recovery_bytes":remote.recovery_bytes,"index_bytes":remote.index_bytes,
            "missing_count":remote.missing.len(),"warnings":["cached_estimate","untrusted_source"]}),
        )
    }
}

#[test]
fn owner_declines_are_redacted_one_use_and_exclusive_with_approval() -> Result<()> {
    let tmp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = format!("rlq-decline-{}", Uuid::now_v7());
    let root = Directory::absolute(&tmp)?.mkdir(&name)?;
    root.mkdir("source")?.put_new("private.bin", b"inert")?;
    let path = tmp.join(name);
    let home = path.join("home");
    let vault = path.join("vault");
    let cx = Context::new(home.clone(), vault.clone(), true)?;
    let create = cx.plan(Input::Create {
        name: "demo".into(),
    })?;
    cx.apply(&create.input, &create, Approval::script(&create), |_| {})?;
    let local = Directory::absolute(&home)?;
    let look = Look::new(home.clone(), vault.clone(), true)?
        .with_previews(
            false,
            None,
            Some(path.join("source").to_str().ok_or(Fault::Invalid)?),
        )?
        .delegated(false)?;
    let request = || -> Result<String> {
        let preview = look.call("plan_add", json!({}))?;
        let id = preview
            .get("plan_id")
            .and_then(Value::as_str)
            .ok_or(Fault::Invalid)?;
        look.call("request_approval", json!({"plan_id":id}))?;
        Ok(id.to_owned())
    };
    let id = request()?;
    let uuid = records::id(&id).map_err(|_| Fault::Invalid)?;
    let inspect = || Review::review_decline(home.clone(), &id);
    let grant = Review::load(home.clone(), &id, true)?;
    let ready = inspect()?;
    let duplicate = inspect()?;
    assert_eq!(
        Review::pending_estimate(home.clone(), &id),
        Err(Fault::Restricted)
    );
    let binding = ready.binding().to_owned();
    assert_eq!(
        binding,
        records::digest(&local.agent_read(uuid, AgentRecord::Request)?)
    );
    assert_eq!(
        ready.summary(),
        json!({"plan_id":id,"action":"add","effect":"costly",
        "network":false,"expires_at":grant.plan().expires_at})
    );
    assert_eq!(inspect()?.decline(&binding), Err(Fault::Cancelled));
    // No competing decision can cross the writer lock.
    let held = local.lock(local.local_id(false)?)?;
    assert!(inspect()?.decline(&id).is_err());
    drop(held);
    // The pending plan cannot be rebuilt without its source. Refusal must
    // still work without using a source or establishing a job.
    std::fs::rename(path.join("source"), path.join("held")).map_err(|_| Fault::Storage)?;
    let generation = cx.open()?.generation(&vault)?;
    ready.decline(&id)?;
    assert_eq!(
        local.agent_read(uuid, AgentRecord::Declined)?,
        binding.as_bytes()
    );
    assert_eq!(duplicate.decline(&id), Err(Fault::Replay));
    assert!(matches!(inspect(), Err(Fault::Replay)));
    assert!(matches!(
        Review::load(home.clone(), &id, true),
        Err(Fault::Replay)
    ));
    assert!(matches!(grant.authorised(&local), Err(Fault::Replay)));
    assert_eq!(grant.approve(&id, None, None, None), Err(Fault::Replay));
    assert!(
        look.call("request_approval", json!({"plan_id":id}))
            .is_err()
    );
    assert!(look.call("apply_plan", json!({"plan_id":id})).is_err());
    assert!(optional(local.agent_read(uuid, AgentRecord::Approved))?.is_none());
    assert!(optional(local.agent_read(uuid, AgentRecord::Claimed))?.is_none());
    assert_eq!(
        Review::list_approvals(home.clone(), 0)?,
        json!({"approvals":[],"unavailable":0,"next_offset":null})
    );
    generation.verify()?;
    std::fs::rename(path.join("held"), path.join("source")).map_err(|_| Fault::Storage)?;

    // Reverse the interleaving: approval takes precedence over a prior preview.
    let second = request()?;
    let stale = Review::review_decline(home.clone(), &second)?;
    Review::load(home.clone(), &second, true)?.approve(&second, None, None, None)?;
    assert_eq!(stale.decline(&second), Err(Fault::Replay));
    Review::read_request(home.clone(), &second)?.authorised(&local)?;

    // Even a byte-identical replacement requires a new review.
    let third = request()?;
    let stale = Review::review_decline(home.clone(), &third)?;
    let name = format!("agent-{third}.request");
    let bytes = std::fs::read(home.join(&name)).map_err(|_| Fault::Storage)?;
    std::fs::rename(home.join(&name), home.join("old")).map_err(|_| Fault::Storage)?;
    local.put_new(&name, &bytes)?;
    assert_eq!(stale.decline(&third), Err(Fault::Changed));
    Review::review_decline(home, &third)?.decline(&third)?;
    std::fs::remove_dir_all(path).map_err(|_| Fault::Storage)
}

#[test]
fn owner_approvals_are_offline_redacted_and_rechecked() -> Result<()> {
    let tmp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = format!("rlq-requests-{}", Uuid::now_v7());
    let root = Directory::absolute(&tmp)?.mkdir(&name)?;
    root.mkdir("source")?.put_new("private.bin", b"inert")?;
    let path = tmp.join(name);
    let home = path.join("home");
    let vault = path.join("vault");
    let empty = json!({"approvals":[],"unavailable":0,"next_offset":null});
    let list = || Review::list_approvals(home.clone(), 0);
    assert_eq!(list()?, empty);
    assert!(!home.exists());
    let cx = Context::new(home.clone(), vault.clone(), true)?;
    let create = cx.plan(Input::Create {
        name: "demo".into(),
    })?;
    cx.apply(&create.input, &create, Approval::script(&create), |_| {})?;
    let look = Look::new(home.clone(), vault.clone(), true)?
        .with_previews(
            false,
            None,
            Some(path.join("source").to_str().ok_or(Fault::Invalid)?),
        )?
        .delegated(false)?;
    let preview = look.call("plan_add", json!({}))?;
    let id = preview
        .get("plan_id")
        .and_then(Value::as_str)
        .ok_or(Fault::Invalid)?;
    assert_eq!(list()?, empty);
    look.call("request_approval", json!({"plan_id":id}))?;
    let local = Directory::absolute(&home)?;
    let review = Review::read_request(home.clone(), id)?;
    let expected = json!({"approvals":[{
        "plan_id":id,"action":"add","effect":"costly","network":false,
        "expires_at":review.plan().expires_at
    }],"unavailable":0,"next_offset":null});
    let before = local.entries()?;
    let generation = cx.open()?.generation(&vault)?;
    // A missing import folder would fail a plan rebuild. Discovery reports
    // only the signed request, never a current determination of eligibility.
    let source = path.join("source");
    let held = path.join("held");
    std::fs::rename(&source, &held).map_err(|_| Fault::Storage)?;
    assert_eq!(list()?, expected);
    std::fs::rename(&held, &source).map_err(|_| Fault::Storage)?;
    assert_eq!(before, local.entries()?);
    generation.verify()?;
    let removed = Review::approval_page(home.clone(), 0, || {
        std::fs::rename(&vault, &held).map_err(|_| Fault::Storage)
    })?;
    assert_eq!(
        removed,
        json!({"approvals":[],"unavailable":1,"next_offset":null})
    );
    std::fs::rename(&held, &vault).map_err(|_| Fault::Storage)?;
    assert_eq!(list()?, expected);
    let granted = Review::approval_page(home.clone(), 0, || {
        Review::load(home.clone(), id, true)?.approve(id, None, None, None)
    })?;
    assert_eq!(granted, empty);
    assert_eq!(list()?, empty);

    let mut ticket = review.request;
    let expired = Uuid::now_v7();
    ticket.plan.plan_id = expired.to_string();
    ticket.plan.expires_at = Timestamp::now().as_second() - 1;
    ticket.plan.created_at = ticket.plan.expires_at - 1800;
    ticket.plan.plan_hash = ticket.plan.digest()?;
    local.agent_put(
        expired,
        AgentRecord::Request,
        &serde_json::to_vec(&ticket).map_err(|_| Fault::Invalid)?,
    )?;
    assert_eq!(list()?, empty);
    // Failed signature checks take a slot, without returning untrusted IDs.
    for _ in 0..32 {
        local.put_new(&format!("agent-{}.request", Uuid::now_v7()), b"invalid")?;
    }
    assert_eq!(
        list()?,
        json!({"approvals":[],"unavailable":32,"next_offset":32})
    );
    assert_eq!(Review::list_approvals(home, 32)?, empty);
    std::fs::remove_dir_all(path).map_err(|_| Fault::Storage)
}

#[test]
fn owner_job_detail_and_stop_require_the_original_ticket() -> Result<()> {
    let tmp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = format!("rlq-owner-{}", Uuid::now_v7());
    let root = Directory::absolute(&tmp)?.mkdir(&name)?;
    root.mkdir("source")?.put_new("private.bin", b"inert")?;
    let path = tmp.join(name);
    let home = path.join("home");
    let vault = path.join("vault");
    let cx = Context::new(home.clone(), vault.clone(), true)?;
    let create = cx.plan(Input::Create {
        name: "demo".into(),
    })?;
    cx.apply(&create.input, &create, Approval::script(&create), |_| {})?;
    let look = Look::new(home.clone(), vault, true)?
        .with_previews(
            false,
            None,
            Some(path.join("source").to_str().ok_or(Fault::Invalid)?),
        )?
        .delegated(false)?;
    let preview = look.call("plan_add", json!({}))?;
    let id = preview
        .get("plan_id")
        .and_then(Value::as_str)
        .ok_or(Fault::Invalid)?;
    look.call("request_approval", json!({"plan_id":id}))?;
    Review::load(home.clone(), id, true)?.approve(id, None, None, None)?;
    // Hold the fixture at preflight without spawning a separate worker.
    let local = Directory::absolute(&home)?;
    let review = Review::read_request(home.clone(), id)?;
    review.authorised(&local)?;
    let claim = Claim {
        job_id: Uuid::now_v7().to_string(),
        caller: review.plan().caller.clone(),
        hash: review.plan().plan_hash.clone(),
        total: allowance(review.plan())?,
        launch_by: review.plan().expires_at,
    };
    local.agent_put(
        review.id,
        AgentRecord::Claimed,
        &serde_json::to_vec(&claim).map_err(|_| Fault::Invalid)?,
    )?;
    let cli = Review::inspect_job(home.clone(), id)?;
    assert!(cli.get("caller").is_none());
    assert!(
        Review::list_jobs(home.clone(), 0)?
            .pointer("/jobs/0/caller")
            .is_none()
    );
    let mut detail = Review::desktop_job(home.clone(), id)?;
    let fields = detail.as_object_mut().ok_or(Fault::Invalid)?;
    assert_eq!(fields.remove("caller"), Some(json!(claim.caller)));
    assert_eq!(fields.remove("action"), Some(json!("add")));
    assert_eq!(fields.remove("plan_id"), Some(json!(id)));
    assert_eq!(detail, cli);
    let ticket = home.join(format!("agent-{id}.request"));
    let held = path.join("held");
    let stop = Review::cancel_job(home.clone(), id, |caller, job| {
        assert_eq!(caller, claim.caller);
        assert_eq!(job, claim.job_id);
        std::fs::rename(&ticket, &held).map_err(|_| Fault::Storage)?;
        Ok(job.into())
    });
    assert!(stop.is_err() && Review::desktop_job(home.clone(), id).is_err());
    assert!(optional(local.agent_read(review.id, AgentRecord::Decision))?.is_none());
    std::fs::rename(held, ticket).map_err(|_| Fault::Storage)?;
    Review::cancel_job(home.clone(), id, |_, job| Ok(job.into()))?;
    assert_eq!(
        Review::desktop_job(home, id)?.get("state"),
        Some(&json!("cancelled"))
    );
    std::fs::remove_dir_all(path).map_err(|_| Fault::Storage)
}

#[test]
fn late_cancellation_cannot_erase_unmeasured_bytes() -> Result<()> {
    use AgentRecord::*;
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let id = Uuid::now_v7();
    let name = format!("rlq-charge-{id}");
    let dir = Directory::absolute(&root)?.mkdir(&name)?;
    let home = root.join(&name);
    let cx = Context::new(home.clone(), root.join("unused-vault"), true)?;
    let _reservation = cx.reserve_with_id(id, 75, None, None)?;
    let initial = Stamp::read(&dir.read("usage.json")?)?;
    let usage = |charged, reserved| -> Result<()> {
        let state = Review::transfer_usage(home.clone())?;
        assert_eq!(state.get("charged_bytes"), Some(&json!(charged)));
        assert_eq!(state.get("reserved_bytes"), Some(&json!(reserved)));
        assert_eq!(Stamp::read(&dir.read("usage.json")?)?, initial);
        Ok(())
    };
    dir.agent_put(id, Request, b"fixture")?;
    let claim = Claim {
        job_id: Uuid::now_v7().to_string(),
        caller: "test".into(),
        hash: "a".repeat(64),
        total: 75,
        launch_by: 1,
    };
    dir.agent_put(
        id,
        Claimed,
        &serde_json::to_vec(&claim).map_err(|_| Fault::Invalid)?,
    )?;
    let lease = dir.worker_lease(id, dir.launch_proof(id)?)?;
    lease.begin_apply(&dir)?;
    usage(0, 75)?;
    std::fs::remove_file(root.join(&name).join(format!("agent-{id}.decision")))
        .map_err(|_| Fault::Storage)?;
    dir.agent_put(id, Decision, b"cancelled")?;
    assert!(lease.verify(&dir).is_err());
    drop(lease);
    assert_eq!(interrupted_charge(&dir, id, 75)?, 75);
    usage(75, 0)?;
    dir.agent_put(id, Measured, &13u64.to_be_bytes())?;
    assert_eq!(interrupted_charge(&dir, id, 75)?, 13);
    usage(13, 0)?;
    std::fs::remove_dir_all(root.join(name)).map_err(|_| Fault::Storage)?;
    Ok(())
}

#[cfg(all(test, feature = "https"))]
#[test]
fn cached_only_restricts_schema_dispatch_and_lifetime() -> Result<()> {
    let tmp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = format!("rlq-cached-{}", Uuid::now_v7());
    Directory::absolute(&tmp)?.mkdir(&name)?;
    let path = tmp.join(name);
    let home = path.join("home");
    let vault = path.join("vault");
    let cx = Context::new(home.clone(), vault.clone(), true)?;
    let mut plan = cx.plan(Input::Create {
        name: "demo".into(),
    })?;
    cx.apply(&plan.input, &plan, Approval::script(&plan), |_| {})?;
    let id = Uuid::now_v7();
    let select = || Look::cached_only(home.clone(), vault.clone(), &id.to_string());
    assert!(select().is_err());
    // A synthetic signed historical estimate, never presented for approval.
    let revision = "a".repeat(40);
    plan.plan_id = id.to_string();
    plan.vault_id = Some(cx.open()?.id.to_string());
    plan.caller = format!("mcp.save.{}", Uuid::now_v7());
    plan.input = Input::Hub {
        repo: "maker/demo".into(),
        revision: revision.clone(),
        name: "demo".into(),
        variant: Some("archive".into()),
        expected: vec![],
        use_hf_token: false,
        cached_token: false,
        include: vec![],
        exclude: vec![],
        limit: None,
        between: None,
    };
    plan.network = true;
    plan.offline = false;
    plan.effect = Effect::Costly;
    plan.trust_change = false;
    plan.copy_bytes = 42;
    plan.download_bytes = 42;
    plan.peak_bytes = 106;
    plan.remote = Some(crate::RemotePlan {
        source_url: format!("https://huggingface.co/maker/demo/tree/{revision}"),
        revision,
        uploader: "maker".into(),
        creator: None,
        variant: "archive".into(),
        licence: None,
        licence_review: crate::licences::review(None)?,
        bytes: 42,
        selected: vec![crate::RemoteItem {
            role: "weights".into(),
            path: "private.gguf".into(),
            size: 42,
            algorithm: "sha256".into(),
            hash: "b".repeat(64),
        }],
        excluded: vec![],
        missing: vec![],
        reuse: None,
        protected_bytes: 0,
        recovery_bytes: 40,
        index_bytes: 24,
        retry_allowance_bytes: 42,
    });
    plan.plan_hash = plan.digest()?;
    let ticket = Ticket {
        plan,
        vault: vault.clone(),
        scope: cx.scope()?,
    };
    let local = Directory::absolute(&home)?;
    local.agent_put(
        id,
        AgentRecord::Request,
        &serde_json::to_vec(&ticket).map_err(|_| Fault::Invalid)?,
    )?;
    let key = id.to_string();
    let estimate = || Review::pending_estimate(home.clone(), &key);
    let before = local.entries()?;
    let generation = cx.open()?.generation(&vault)?;
    assert_eq!(
        estimate()?,
        json!({
            "summary":{"plan_id":key,"action":"save","effect":"costly","network":true,
                "expires_at":ticket.plan.expires_at},
            "estimate":{"created_at":ticket.plan.created_at,"files":1,"missing_count":0,
                "download_bytes":42,"peak_bytes":106,"recovery_bytes":40,"index_bytes":24}
        })
    );
    assert_eq!(before, local.entries()?);
    generation.verify()?;
    let detached = path.join("detached");
    let moved = Review::estimate_checked(home.clone(), &key, || {
        std::fs::rename(&vault, &detached).map_err(|_| Fault::Storage)
    });
    assert_eq!(moved, Err(Fault::Changed));
    std::fs::rename(&detached, &vault).map_err(|_| Fault::Storage)?;
    let refused = Review::estimate_checked(home.clone(), &key, || {
        Review::review_decline(home.clone(), &key)?.decline(&key)
    });
    assert_eq!(refused, Err(Fault::Replay));
    assert_eq!(estimate(), Err(Fault::Replay));
    // Declining approval retains the original signed historical estimate.
    let look = select()?;
    let specs = look.helper_specs();
    let [spec] = specs.as_slice() else {
        return Err(Fault::Invalid);
    };
    assert_eq!(spec.name, "plan_save");
    assert!(!look.external(spec));
    assert_eq!(
        spec.schema.pointer("/properties/repo/const"),
        Some(&json!("maker/demo"))
    );
    for action in [
        "list_models",
        "list_drives",
        "plan_check",
        "search_models",
        "get_log",
        "get_job",
        "request_approval",
        "apply_plan",
    ] {
        assert_eq!(look.helper_call(action, json!({})), Err(Fault::Restricted));
        assert_eq!(look.call(action, json!({})), Err(Fault::Restricted));
    }
    for args in [
        json!({"repo":"other/demo"}),
        json!({"repo":"maker/demo","variant":"gguf"}),
        json!({"repo":"maker/demo","revision":"main"}),
    ] {
        assert_eq!(look.helper_call("plan_save", args), Err(Fault::Restricted));
    }
    let args = json!({"repo":"maker/demo"});
    let preview = look.helper_call("plan_save", args.clone())?;
    assert_eq!(preview.get("download_bytes"), Some(&json!(42)));
    assert_eq!(preview.get("network"), Some(&json!(false)));
    assert!(!preview.to_string().contains(&id.to_string()));
    let verify = look.dialogue_guard()?;
    std::fs::rename(
        home.join(format!("agent-{id}.request")),
        path.join("withheld"),
    )
    .map_err(|_| Fault::Storage)?;
    assert!(verify().is_err());
    assert!(look.helper_call("plan_save", args).is_err());
    std::fs::remove_dir_all(path).map_err(|_| Fault::Storage)?;
    Ok(())
}
