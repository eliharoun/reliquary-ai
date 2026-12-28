//! The watcher supplies measured fields only after an authenticated probe.
//! The binding comes from the sealed chat selection, never an action report.
use super::*;
use crate::layout::Transaction;
use base64::prelude::*;
use ed25519_dalek::Signer;

/// Read-only evidence for the lifetime of one supervised job. Holding
/// a directory handle alone would not detect replacement of its path.
pub struct ModelTrust {
    path: std::path::PathBuf,
    profile: crate::fsx::Object,
    pin: Pin,
    stamp: Stamp,
}

impl ModelTrust {
    fn stamp(local: &Directory, pin: &Pin) -> Result<Stamp> {
        Stamp::read(&local.read(&format!("{}-{}.pin", pin.vault, pin.model))?)
    }
    pub fn verify(&self) -> Result<()> {
        let local = Directory::absolute(&self.path)?;
        ensure(
            local.identity() == self.profile
                && Self::stamp(&local, &self.pin)? == self.stamp
                && local.pin(self.pin.vault, self.pin.model)?.as_ref() == Some(&self.pin)
                && Self::stamp(&local, &self.pin)? == self.stamp
                && Directory::absolute(&self.path)?.identity() == self.profile,
        )
    }
}

pub struct GenerationBinding {
    pub(super) profile: crate::fsx::Object,
    pub(super) pin: Pin,
    pub(super) snapshot: String,
    pub(super) inputs: String,
    pub(super) template: String,
    pub(super) limit: Option<u64>,
}

pub struct MeasuredRun<'a> {
    pub version: &'a str,
    pub target: &'a str,
    pub signer: &'a str,
    pub server: &'a str,
    pub manifest: &'a str,
    pub source: &'a str,
    pub context: u32,
    pub total_memory: u64,
    pub visible: u32,
    pub speed: u64,
    pub correct: bool,
}

impl GenerationBinding {
    pub fn content_id(&self) -> &str {
        &self.pin.content
    }

    pub(in crate::disk) fn new(
        check: &Check,
        local: &Directory,
        files: &[(String, u64, String)],
        template: &str,
        limit: Option<u64>,
    ) -> Result<Self> {
        Ok(Self {
            profile: local.identity(),
            pin: check.pin.clone(),
            snapshot: check.snapshot.clone(),
            inputs: records::digest(&serde_json::to_vec(files).map_err(|_| BAD)?),
            template: template.into(),
            limit,
        })
    }
    pub fn watch_pin(&self, path: &std::path::Path) -> Result<ModelTrust> {
        let local = Directory::absolute(path)?;
        ensure(local.identity() == self.profile)?;
        let trust = ModelTrust {
            path: path.into(),
            profile: self.profile,
            pin: self.pin.clone(),
            stamp: ModelTrust::stamp(&local, &self.pin)?,
        };
        trust.verify()?;
        Ok(trust)
    }

    /// Repeat the seal and snapshot checks without claiming a writer.
    /// Weight content is independently hashed by the watcher.
    pub fn verify_selection(&self, v: &Vault, local: &Directory, dir: &Directory) -> Result<()> {
        let verify = || -> Result<()> {
            v.unchanged()?;
            dir.belongs_to(&v.models)?;
            local.verify()?;
            ensure(
                local.identity() == self.profile
                    && v.id == self.pin.vault
                    && local.pin(v.id, self.pin.model)?.as_ref() == Some(&self.pin),
            )
        };
        verify()?;
        let tree = Tree::open(dir)?;
        let meta = observations(dir)?;
        ensure(stamp_digest(dir, &meta, &tree)? == self.snapshot)?;
        let (reference, replicas) = auth(v, dir, Some(&self.pin))?;
        ensure(replicas == [Replica::Valid; 4] && reference.pin() == &self.pin)?;
        tree.stable()?;
        ensure(meta == observations(dir)?)?;
        verify()
    }

    pub fn record(
        self,
        tx: &Transaction<'_>,
        local: &Directory,
        dir: &Directory,
        run: MeasuredRun<'_>,
    ) -> Result<()> {
        let v = tx.vault();
        let verify = || -> Result<()> {
            tx.verify()?;
            self.verify_selection(v, local, dir)?;
            v.state.verify()
        };
        verify()?;
        let key = local.identity_key(false)?;
        ensure(
            key.public_key() == v.public_key
                && records::digest(records::public(&v.public_key).map_err(|_| BAD)?.as_bytes())
                    == self.pin.fingerprint,
        )?;
        ensure(self.limit.is_none_or(|n| u64::from(run.context) <= n))?;
        let proof = GenerationEvidence {
            pin: self.pin.clone(),
            date: jiff::Timestamp::now().to_string(),
            version: run.version.into(),
            target: run.target.into(),
            backend: run.target.rsplit('-').next().ok_or(BAD)?.into(),
            memory_class_gib: 1u64 << (run.total_memory >> 30).checked_ilog2().ok_or(BAD)?,
            inputs_sha256: self.inputs.clone(),
            template_sha256: self.template.clone(),
            context: run.context,
            test: "chat-v1".into(),
            outcome: "generated_text".into(),
            visible_tokens: run.visible,
            measured_millitokens_per_second: run.speed,
            chat_passed: Some(run.correct),
            server_sha256: run.server.into(),
            manifest_sha256: run.manifest.into(),
            source_manifest_sha256: run.source.into(),
            signer: run.signer.into(),
        };
        ensure(proof.portable())?;
        let record = serde_json::to_string(&proof).map_err(|_| BAD)?;
        ensure(record.len() <= 4096)?;
        let signature = BASE64_STANDARD.encode(
            key.0
                .sign(&[records::GENERATION_DOMAIN, record.as_bytes()].concat())
                .to_bytes(),
        );
        let row = json!({"record":record,"signature":signature});
        let name = format!("{}.json", self.pin.model);
        let old = maybe(v.state.read(&name))?
            .as_ref()
            .map(Stamp::read)
            .transpose()?;
        let previous = limited(&v.state, &name, LIMIT)?;
        ensure(previous.is_some() == old.is_some())?;
        let anchor = witness(v, local, self.pin.model, previous.as_deref())?;
        let mut state = match old {
            Some(_) => records::parse(previous.as_deref().ok_or(BAD)?).map_err(|_| BAD)?,
            None => json!({}),
        };
        for field in ["format", "min_reader"] {
            ensure(state.get(field).is_none_or(|n| n.as_u64() == Some(1)))?;
        }
        let rows = state
            .as_object_mut()
            .ok_or(BAD)?
            .entry("generations")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or(BAD)?;
        ensure(rows.len() < 256)?;
        rows.push(row.clone());
        let bytes = serde_json::to_vec(&state).map_err(|_| BAD)?;
        ensure(bytes.len() as u64 <= LIMIT && records::parse(&bytes).map_err(|_| BAD)? == state)?;
        let operation = Uuid::now_v7();
        tx.record(operation, Phase::Intent, "generated_text")?;
        v.state.save_run(self.pin.model, old, &bytes, verify)?;
        verify()?;
        ensure(limited(&v.state, &name, LIMIT)?.as_ref() == Some(&bytes))?;
        ensure(
            entries(v, local, self.pin.model)?
                .last()
                .is_some_and(|(_, saved)| saved == &row),
        )?;
        // Never bless an existing unwitnessed prefix on append.
        if old.is_none() || anchor.is_some() {
            local.save_witness(
                v.id,
                self.pin.model,
                anchor,
                records::digest(&bytes).as_bytes(),
                || {
                    verify()?;
                    ensure(limited(&v.state, &name, LIMIT)?.as_ref() == Some(&bytes))
                },
            )?;
            ensure(witness(v, local, self.pin.model, Some(&bytes))?.is_some())?;
        }
        tx.record(operation, Phase::Completed, "generated_text")
    }
}
