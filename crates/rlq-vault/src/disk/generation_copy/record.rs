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

    #[cfg(test)]
    pub(super) fn record(
        self,
        tx: &Transaction<'_>,
        local: &Directory,
        dir: &Directory,
        run: MeasuredRun<'_>,
    ) -> Result<()> {
        self.record_guarded(tx, local, dir, run, || Ok(()), || Ok(()))
    }

    /// Keep the watcher's external authority live through publication. Once
    /// intent is durable, a refusal leaves the journal open for reconciliation.
    pub fn record_guarded(
        self,
        tx: &Transaction<'_>,
        local: &Directory,
        dir: &Directory,
        run: MeasuredRun<'_>,
        guard: impl Fn() -> Result<()>,
        baseline: impl Fn() -> Result<()>,
    ) -> Result<()> {
        let v = tx.vault();
        let verify = || -> Result<()> {
            guard()?;
            tx.verify()?;
            self.verify_selection(v, local, dir)?;
            v.state.verify()?;
            guard()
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
        guard()?;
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
        verify()?;
        // The original state and witness must still match after reading
        // both under the writer. Publication itself changes their stamps.
        baseline()?;
        tx.record(operation, Phase::Intent, "generated_text")?;
        guard()?;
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
            guard()?;
            local.save_witness(
                v.id,
                self.pin.model,
                anchor,
                records::digest(&bytes).as_bytes(),
                || {
                    verify()?;
                    ensure(limited(&v.state, &name, LIMIT)?.as_ref() == Some(&bytes))?;
                    guard()
                },
            )?;
            ensure(witness(v, local, self.pin.model, Some(&bytes))?.is_some())?;
        }
        verify()?;
        ensure(limited(&v.state, &name, LIMIT)?.as_ref() == Some(&bytes))?;
        guard()?;
        tx.record(operation, Phase::Completed, "generated_text")
    }
}

#[test]
fn recording_stops_at_revocation_without_publishing_a_witness() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let name = Uuid::now_v7().to_string();
    let base = Directory::absolute(&tmp)?.mkdir(&name)?;
    let local = base.mkdir("host")?;
    let v = Vault::create(
        &base,
        "vault",
        "test",
        &local.identity_key(true)?,
        b"fixture",
    )?;
    let host = local.local_id(true)?;
    let source = base.mkdir("input")?;
    source.put_new("data", b"inert")?;
    let seal = archive(
        &v,
        &local,
        host,
        &source,
        &Inventory::scan(&source)?,
        "demo",
    )?;
    let model = v.models.child("demo")?.child(&seal.leaf)?;
    let check = inspect(&v, &local, &model)?;
    let tx = v.writer(host)?;
    let state = format!("{}.json", check.pin.model);
    let anchor = format!("{}-{}.runs", v.id, check.pin.model);
    let journal = v.journal.journal_stamps()?;
    // Simulate revocation at filesystem boundaries, independent of the number
    // of times the watcher polls its owner while validating the selection.
    let attempt = |guard: &dyn Fn() -> Result<()>| -> Result<()> {
        let binding =
            GenerationBinding::new(&check, &local, &[], &records::digest(b"template"), None)?;
        let run = MeasuredRun {
            version: "v1.2.3",
            target: "linux-x64-cpu",
            signer: &check.pin.fingerprint,
            server: &check.pin.record,
            manifest: &check.pin.record,
            source: &check.pin.record,
            context: 2048,
            total_memory: 8 << 30,
            visible: 8,
            speed: 1234,
            correct: false,
        };
        binding.record_guarded(&tx, &local, &model, run, guard, || Ok(()))
    };
    let cancelled = || Err(Failure::io(io::ErrorKind::Interrupted));
    assert!(attempt(&cancelled).is_err_and(|e| e.0 == io::ErrorKind::Interrupted));
    assert_eq!(v.journal.journal_stamps()?, journal);
    let after_intent = || {
        if v.journal.journal_stamps()? == journal {
            Ok(())
        } else {
            cancelled()
        }
    };
    assert!(attempt(&after_intent).is_err_and(|e| e.0 == io::ErrorKind::Interrupted));
    assert!(maybe(v.state.read(&state))?.is_none());
    assert!(maybe(local.read(&anchor))?.is_none());
    let after_state = || {
        if maybe(v.state.read(&state))?.is_none() {
            Ok(())
        } else {
            cancelled()
        }
    };
    assert!(attempt(&after_state).is_err_and(|e| e.0 == io::ErrorKind::Interrupted));
    assert!(maybe(v.state.read(&state))?.is_some());
    assert!(maybe(local.read(&anchor))?.is_none());
    drop(tx);
    std::fs::remove_dir_all(tmp.join(name))?;
    Ok(())
}
