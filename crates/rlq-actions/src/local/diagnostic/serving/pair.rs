//! A pair is approved as a single ordered comparison. The two child plans
//! cannot authorize a comparison independently, even if both are current.
use super::*;
use rlq_engine::gateway::TurnKey;

pub(super) type Fingerprints = [[u8; 32]; 2];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) enum SessionRequest {
    Single(Box<Request>),
    Pair {
        targets: Box<[Request; 2]>,
        fingerprints: Fingerprints,
    },
}

pub struct ServingPair {
    pub(super) targets: [ServingReview; 2],
    pub(super) hash: String,
    view: Value,
}

fn compatible(a: &Request, b: &Request) -> Result<()> {
    if a.parent != b.parent
        || a.home != b.home
        || a.vault != b.vault
        || a.vault_id != b.vault_id
        || a.model_id == b.model_id
        || a.client != b.client
        || a.port != b.port
        || a.context != b.context
        || a.version != b.version
        || a.key != b.key
        || a.id == b.id
        || a.hash.is_empty()
        || b.hash.is_empty()
        || a.hash == b.hash
    {
        return Err(Fault::Changed);
    }
    Ok(())
}

fn pair_hash(a: &Request, b: &Request) -> Result<String> {
    compatible(a, b)?;
    digest(&("offline-client-pair-v1", [&a.hash, &b.hash]))
}

fn binding(hash: &str, keys: Fingerprints) -> Result<String> {
    let [a, b] = keys;
    if a == b {
        return Err(Fault::Changed);
    }
    digest(&("offline-client-pair-handoff-v1", hash, keys))
}

impl Context {
    pub fn review_serving_pair(
        self,
        vault_id: &str,
        first: &str,
        second: &str,
        selection: ServingSelection,
    ) -> Result<ServingPair> {
        if first == second || records::id(second).is_err() {
            return Err(Fault::Invalid);
        }
        let a = self.review_serving(vault_id, first, selection.clone())?;
        let b = review_context(&a.request, a.cx.caller == "desktop")?
            .review_serving(vault_id, second, selection)?;
        ServingPair::new([a, b])
    }
}

impl ServingPair {
    pub(super) fn new(targets: [ServingReview; 2]) -> Result<Self> {
        let [a, b] = &targets;
        let hash = pair_hash(&a.request, &b.request)?;
        if a.scope.model.name == b.scope.model.name
            || a.scope.model.content_id == b.scope.model.content_id
            || a.scope.port != b.scope.port
            || a.scope.idle_minutes != b.scope.idle_minutes
            || a.scope.generation != b.scope.generation
            || a.cx.caller != b.cx.caller
            || a.signer != b.signer
            || a.review.candidate().manifest_sha256 != b.review.candidate().manifest_sha256
        {
            return Err(Fault::Changed);
        }
        let view = json!({"action":"serve.pair-v1","version":1,"targets":[a.plan(),b.plan()],"plan_hash":hash,"turns":2});
        let pair = Self {
            targets,
            hash,
            view,
        };
        pair.confirm(&pair.hash, true)?;
        Ok(pair)
    }

    pub fn plan(&self) -> &Value {
        &self.view
    }

    fn confirm(&self, displayed: &str, allow: bool) -> Result<()> {
        if !allow {
            return Err(Fault::Cancelled);
        }
        if displayed != self.hash {
            return Err(Fault::Changed);
        }
        let [a, b] = &self.targets;
        // Both watchers can be resident. Account for simultaneous usage on
        // shared filesystems before signing or accepting a new session.
        let local = a.cx.local(false)?.ok_or(Fault::Changed)?;
        let (_, available) = local.available()?;
        let (temp, unit, free) = DiagnosticSession::storage()?;
        let profile = a
            .scope
            .profile_bytes
            .checked_add(b.scope.profile_bytes)
            .ok_or(Fault::Invalid)?;
        let workspace = a
            .scope
            .workspace_bytes
            .max(b.scope.workspace_bytes)
            .checked_add(unit)
            .ok_or(Fault::Invalid)?;
        combined_space([
            (local.identity().device, profile, available),
            (temp.device, workspace, free),
        ])?;
        for item in &self.targets {
            item.scope.verify(&item.cx)?;
            item.review.verify().map_err(|_| Fault::Changed)?;
        }
        for item in &self.targets {
            item.approval
                .confirm(&item.request.hash, true, Timestamp::now().as_second())?;
        }
        Ok(())
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(in crate::local::diagnostic) fn is_desktop_review(&self) -> bool {
        self.targets.iter().all(ServingReview::is_desktop_review)
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(in crate::local::diagnostic) fn expired(&self) -> bool {
        self.targets.iter().any(ServingReview::expired)
    }
    pub fn approve_prompt(
        self,
        displayed: &str,
        allow: bool,
        live: &(dyn Fn() -> bool + Sync),
        prompt: &str,
    ) -> Result<[String; 2]> {
        if self.targets.iter().any(|s| s.cx.caller != "cli") {
            return Err(Fault::Restricted);
        }
        self.run_approved(displayed, allow, live, prompt)
    }

    pub(in crate::local::diagnostic) fn run_approved(
        self,
        displayed: &str,
        allow: bool,
        live: &(dyn Fn() -> bool + Sync),
        prompt: &str,
    ) -> Result<[String; 2]> {
        validate_prompt(prompt)?;
        let confirm = || self.confirm(displayed, allow);
        confirm()?;
        let [a, b] = &self.targets;
        let client = Client::parse(&a.request.client)?;
        let first = TurnKey::generate().map_err(|_| Fault::Restricted)?;
        let second = TurnKey::generate().map_err(|_| Fault::Restricted)?;
        let fingerprints = [first.fingerprint(), second.fingerprint()];
        let proof = binding(displayed, fingerprints)?;
        let request = SessionRequest::Pair {
            targets: Box::new([a.request.clone(), b.request.clone()]),
            fingerprints,
        };
        let mut replies = None;
        handoff::serve(
            &a.cx,
            &a.signer,
            &proof,
            &request,
            live,
            confirm,
            |ready: Ready, current| {
                // The file remains the revocation channel. Never give either
                // client its contents or the other client's turn token.
                ready.use_client(&a.cx, &a.scope, displayed, current, |_, active| {
                    let ask = |s: &ServingReview, token: &TurnKey| {
                        if !active() {
                            return Err(Fault::Cancelled);
                        }
                        for target in &self.targets {
                            target.scope.verify(&target.cx)?;
                            target.review.verify().map_err(|_| Fault::Changed)?;
                            target.approval.confirm(
                                &target.request.hash,
                                true,
                                Timestamp::now().as_second(),
                            )?;
                        }
                        launch(
                            client,
                            &s.scope.model.name,
                            s.scope.port,
                            s.request.context,
                            prompt,
                            token.as_str(),
                            active,
                        )
                    };
                    let left = ask(a, &first)?;
                    let right = ask(b, &second)?;
                    b.scope.verify(&b.cx)?;
                    replies = Some([left, right]);
                    Ok(())
                })
            },
        )?;
        replies.ok_or(Fault::Changed)
    }
}

pub(super) fn worker(
    socket: std::os::unix::net::UnixStream,
    requests: [Request; 2],
    fingerprints: Fingerprints,
    desktop: bool,
) -> Result<()> {
    let [a, b] = requests;
    let hash = pair_hash(&a, &b)?;
    let proof = binding(&hash, fingerprints)?;
    let owner = a.parent;
    let prepare = |request: Request| review_context(&request, desktop)?.prepare_serving(request);
    let pair = ServingPair::new([prepare(a)?, prepare(b)?])?;
    let [first, _] = &pair.targets;
    let watcher = handoff::serving_authenticate(socket, &first.cx, &first.signer, owner, &proof)?;
    scheduled::execute_pair(pair, fingerprints, watcher)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordered_approval_cannot_be_reused_for_another_session() -> Result<()> {
        let a = Request {
            parent: 33,
            home: "/profile".into(),
            vault: "/drive".into(),
            vault_id: "vault".into(),
            model_id: "a".into(),
            client: "codex".into(),
            port: None,
            context: 512,
            version: "v1".into(),
            key: "key".into(),
            id: "planA".into(),
            issued: 12,
            hash: records::digest(b"a"),
        };
        let b = Request {
            model_id: "b".into(),
            id: "planB".into(),
            hash: records::digest(b"b"),
            ..a.clone()
        };
        let hash = pair_hash(&a, &b)?;
        assert_ne!(hash, a.hash);
        assert_ne!(hash, b.hash);
        assert_ne!(hash, pair_hash(&b, &a)?);
        for bad in [
            a.clone(),
            Request {
                parent: 34,
                ..b.clone()
            },
            Request {
                home: "/other".into(),
                ..b.clone()
            },
            Request {
                vault: "/other".into(),
                ..b.clone()
            },
            Request {
                model_id: a.model_id.clone(),
                ..b.clone()
            },
            Request {
                client: "claude-code".into(),
                ..b.clone()
            },
            Request {
                context: 1024,
                ..b.clone()
            },
            Request {
                port: Some(1234),
                ..b.clone()
            },
            Request {
                key: "other".into(),
                ..b.clone()
            },
            Request {
                hash: a.hash.clone(),
                ..b.clone()
            },
        ] {
            assert_eq!(pair_hash(&a, &bad), Err(Fault::Changed));
        }
        let x = records::digest_bytes(b"x");
        let y = records::digest_bytes(b"y");
        assert_ne!(binding(&hash, [x, y])?, binding(&hash, [y, x])?);
        assert_ne!(binding(&hash, [x, y])?, binding(&a.hash, [x, y])?);
        assert!(binding(&hash, [x, x]).is_err());
        let frame = json!({"Pair":{"targets":[a,b],"fingerprints":[x,y]}});
        assert!(serde_json::from_value::<SessionRequest>(frame.clone()).is_ok());
        for wrong in [json!([a]), json!([a, b, a])] {
            let mut bad = frame.clone();
            *bad.pointer_mut("/Pair/targets").ok_or(Fault::Invalid)? = wrong;
            assert!(serde_json::from_value::<SessionRequest>(bad).is_err());
        }
        Ok(())
    }
}
