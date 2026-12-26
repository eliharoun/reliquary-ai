//! Only the operator selects the external recipient and exact public resource.
use super::*;

#[derive(Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Save {
    repo: String,
    revision: String,
}

impl Save {
    #[cfg(feature = "https")]
    fn parse(raw: &str) -> Result<Self> {
        let (repo, revision) = raw.split_once('@').ok_or(Fault::Invalid)?;
        if !rlq_source::hub::valid_repo(repo)
            || revision.len() != 40
            || !revision
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        {
            return Err(Fault::Invalid);
        }
        Ok(Self {
            repo: repo.into(),
            revision: revision.into(),
        })
    }
    fn input(&self) -> Result<Input> {
        let name = rlq_vault::paths::slug(self.repo.split_once('/').ok_or(Fault::Invalid)?.1);
        Ok(Input::Hub {
            repo: self.repo.clone(),
            revision: self.revision.clone(),
            name,
            variant: Some("archive".into()),
            expected: vec![],
            use_hf_token: false,
            cached_token: false,
            include: vec![],
            exclude: vec![],
            limit: None,
            between: None,
        })
    }
}
pub(super) fn pinned(p: &Plan) -> bool {
    #[cfg(feature = "https")]
    if let Input::Hub { repo, revision, .. } = &p.input
        && let Ok(scope) = Save::parse(&format!("{repo}@{revision}"))
        && let Some(remote) = &p.remote
    {
        return p.network
            && !p.offline
            && !p.execution
            && !p.permanent
            && !p.trust_change
            && !p.disclosure
            && p.deletions.is_empty()
            && p.effect == Effect::Costly
            && remote.revision == *revision
            && remote.variant == "archive"
            && remote.bytes > 0
            && remote.bytes == p.download_bytes
            && remote.bytes == p.copy_bytes
            && remote.retry_allowance_bytes == remote.bytes
            && scope.input().as_ref() == Ok(&p.input);
    }
    let _ = p;
    false
}
pub(in crate::local) fn allowance(p: &Plan) -> Result<u64> {
    if p.network {
        if !pinned(p) {
            return Err(Fault::Restricted);
        }
        p.download_bytes.checked_mul(2).ok_or(Fault::Invalid)
    } else {
        Ok(p.copy_bytes)
    }
}

impl Look {
    pub fn external(&self, spec: &ToolSpec) -> bool {
        spec.open_world() && (spec.name == "search_models" || self.save.is_some())
    }
    pub fn with_network(
        self,
        term: Option<&str>,
        save: Option<&str>,
        recipient: Option<&str>,
        offline: bool,
    ) -> Result<Self> {
        if term.is_none() && save.is_none() {
            return if recipient.is_none() {
                Ok(self)
            } else {
                Err(Fault::Restricted)
            };
        }
        if recipient != Some("huggingface.co") || save.is_some() && !self.inventory {
            return Err(Fault::Restricted);
        }
        if offline || std::env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1") {
            return Ok(self);
        }
        #[cfg(feature = "https")]
        {
            if term.is_some_and(|q| !rlq_source::hub::Hub::valid_search(q)) {
                return Err(Fault::Invalid);
            }
            let search = term.map(|q| SearchGrant {
                term: q.into(),
                result: Default::default(),
            });
            Ok(Self {
                search,
                save: save.map(Save::parse).transpose()?,
                ..self
            })
        }
        #[cfg(not(feature = "https"))]
        Err(Fault::Offline)
    }
    pub(super) fn review_context(&self, p: &Plan) -> Result<Context> {
        if p.network
            && (!pinned(p) || self.save.as_ref().ok_or(Fault::Restricted)?.input()? != p.input)
        {
            return Err(Fault::Restricted);
        }
        let mut cx = Context::new(
            self.context.home.clone(),
            self.context.vault.clone(),
            !p.network,
        )?;
        cx.caller = self.context.caller.clone();
        Ok(cx)
    }
    pub(super) fn preview_save(&self, args: Save) -> Result<Value> {
        if self.save.as_ref() != Some(&args) {
            return Err(Fault::Restricted);
        }
        let mut context =
            Context::new(self.context.home.clone(), self.context.vault.clone(), false)?;
        context.caller = self.context.caller.clone();
        // Look previews carry no apply authority, including for online plans.
        if self.plans.is_none() {
            context.caller = "mcp.look".into()
        }
        let plan = context.plan(args.input()?)?;
        let maximum = allowance(&plan)?;
        let remote = plan.remote.as_ref().ok_or(Fault::Changed)?;
        self.retain(&plan)?;
        Ok(
            json!({"action":"save","plan_id":plan.plan_id,"repo":args.repo,"revision":remote.revision,
            "created_at":plan.created_at,"expires_at":plan.expires_at,"network":true,"execution":false,
            "recipient":"huggingface.co","variant":"archive","files":remote.selected.len(),"download_bytes":plan.download_bytes,
            "reservation_bytes":maximum,"peak_bytes":plan.peak_bytes,"effect":plan.effect,"permanent":false,
            "destination":"selected","requires_approval":true,"preview_only":true,
            "warnings":["untrusted_source","anonymous_download","delivery_hosts","retry_allowance"]}),
        )
    }
}
