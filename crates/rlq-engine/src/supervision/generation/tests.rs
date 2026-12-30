use super::*;
use serde_json::json;

pub(in crate::supervision) fn fixture() -> Value {
    let answer = "2 4 6 8 10 12 14 16 18 20";
    let tokens = answer
        .split_inclusive(' ')
        .map(|s| json!({"token":s,"bytes":s.as_bytes(),"logprob":-0.1}))
        .collect::<Vec<_>>();
    json!({"model":"demo","object":"chat.completion","choices":[{
        "index":0,"message":{"role":"assistant","content":answer},"finish_reason":"stop",
        "logprobs":{"content":tokens}
    }],"usage":{"completion_tokens":10}})
}

pub(in crate::supervision) fn set(data: &mut Value, path: &str, key: &str, value: Value) {
    let Some(object) = data.pointer_mut(path).and_then(Value::as_object_mut) else {
        panic!("missing fixture path {path}")
    };
    object.insert(key.to_owned(), value);
}

#[test]
fn generated_and_correct_are_separate() {
    let mut data = fixture();
    let measure = |v: &Value| assess(v, "demo", Duration::from_secs(2));
    let Some(hit) = measure(&data) else { panic!() };
    assert_eq!(hit.visible_tokens(), 10);
    assert_eq!(hit.millitokens_per_second(), 5000);
    assert!(hit.passed());
    assert!(assess(&data, "other", Duration::from_secs(1)).is_none());
    assert!(assess(&data, "demo", Duration::ZERO).is_none());
    set(
        &mut data,
        "/choices/0/message",
        "content",
        json!("3 4 6 8 10 12 14 16 18 20"),
    );
    set(
        &mut data,
        "/choices/0/logprobs/content/0",
        "token",
        json!("3 "),
    );
    set(
        &mut data,
        "/choices/0/logprobs/content/0",
        "bytes",
        json!([51, 32]),
    );
    assert!(measure(&data).is_some_and(|m| !m.passed()));
}

#[test]
fn no_credit_for_ambiguous_or_incomplete_tokens() {
    for (path, replacement) in [
        ("/choices/0/finish_reason", json!("length")),
        ("/choices/0/message/role", json!("user")),
        (
            "/choices/0/message/content",
            json!("<think>2 4 6 8 10 12 14 16 18 20</think>"),
        ),
        ("/choices/0/logprobs/content/0/bytes", json!([51, 32])),
        ("/choices/0/logprobs/content/0/token", json!("3 ")),
        ("/choices/0/logprobs/content/0/logprob", json!(0.8)),
        ("/usage/completion_tokens", json!(9)),
        ("/usage/completion_tokens", json!(65)),
        ("/choices/0/index", json!(1)),
    ] {
        let mut data = fixture();
        let Some(field) = data.pointer_mut(path) else {
            panic!()
        };
        *field = replacement;
        assert!(
            assess(&data, "demo", Duration::from_secs(1)).is_none(),
            "{path}"
        );
    }
    for field in [
        "reasoning_content",
        "reasoning",
        "tool_calls",
        "function_call",
        "refusal",
    ] {
        let mut data = fixture();
        set(&mut data, "/choices/0/message", field, json!("private"));
        assert!(assess(&data, "demo", Duration::from_secs(1)).is_none());
    }
    for details in [
        json!({"reasoning_tokens":1}),
        json!({"reasoning_tokens":"0"}),
        json!({"audio_tokens":1}),
        json!("invalid"),
    ] {
        let mut data = fixture();
        set(&mut data, "/usage", "completion_tokens_details", details);
        assert!(assess(&data, "demo", Duration::from_secs(1)).is_none());
    }
    for n in [7, 8] {
        let mut data = fixture();
        let text = "1".repeat(n);
        let mut tokens = vec![json!({"token":"1","bytes":[49],"logprob":-0.1}); n];
        tokens.extend(vec![json!({"token":" ","bytes":[32],"logprob":0}); 2]);
        set(&mut data, "/choices/0/logprobs", "content", json!(tokens));
        set(
            &mut data,
            "/choices/0/message",
            "content",
            json!(format!("{text}  ")),
        );
        set(
            &mut data,
            "/usage",
            "completion_tokens",
            json!(tokens.len()),
        );
        assert_eq!(
            assess(&data, "demo", Duration::from_secs(1)).is_some(),
            n == 8
        );
    }
}

#[cfg(any(
    target_arch = "aarch64",
    all(target_os = "linux", target_arch = "x86_64")
))]
#[test]
#[ignore = "requires disposable TLS Hub, fixture CLI, clang and either Node on Linux or cryptography on Mac"]
fn signed_generation_handoff() -> Result<(), Box<dyn std::error::Error>> {
    use crate::gateway::TextClient;
    use rlq_vault::{disk, layout::Vault};
    use std::{fs, path::Path};
    let (target, _) = owner_release::strict_target((std::env::consts::OS, std::env::consts::ARCH))
        .ok_or("unsupported handoff target")?;
    let host = sysinfo::System::os_version().map_err(|_| "missing host OS")?;
    let library = if cfg!(target_os = "linux") {
        "leaf.so"
    } else {
        "leaf.dylib"
    };
    // Session replacement uses rename, so both disposable trees must share a volume.
    let tmp = Path::new("/tmp").canonicalize()?;
    let name = format!(
        "rlq-generation-{}",
        crate::gateway::secret().map_err(|_| "nonce")?
    );
    let base = Directory::absolute(&tmp)?.mkdir(&name)?;
    let root = tmp.join(name);
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let result = Command::new("python3")
        .current_dir(&repo)
        .args([
            "-B",
            "-c",
            r#"
import sys
from pathlib import Path
sys.path.insert(0,"tests")
from provider_review import trial
key,cache=trial(Path(sys.argv[1]),generation=True)
print(key,cache)
"#,
        ])
        .arg(&root)
        .output()?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let output = String::from_utf8(result.stdout)?;
    let (key, cache) = output.trim().split_once(' ').ok_or("metadata")?;
    assert!(rlq_vault::paths::component(cache));
    let payload = root.join("state").join(cache).join("payload");
    let home = base.child("state")?;
    let path = root.join("vault");
    let vault = Vault::open(base.child("vault")?)?;
    let group = vault.models.child("sample")?;
    let entries = group.entries()?;
    let [(leaf, true)] = entries.as_slice() else {
        return Err("model".into());
    };
    let model = group.child(leaf)?;
    let checked = disk::inspect(&vault, &home, &model)?;
    let versions = vault.root.child("engines")?.child("llama.cpp")?;
    let model_path = path.join("models/sample").join(leaf);
    let select =
        || SelectedInputs::review(&checked, &vault, &home, &model, &model_path, 4096, &path);
    let (selected, _) = select()?;
    selected.recheck(&home)?;
    let pin = root
        .join("state")
        .join(format!("{}-{}.pin", vault.id, checked.pin.model));
    let active = selected.watch_pin(&payload)?.ok_or("missing watched pin")?;
    active.verify()?;
    let revoked = root.join("revoked");
    fs::rename(&pin, &revoked)?;
    assert!(selected.recheck(&home).is_err());
    assert!(active.verify().is_err());
    fs::rename(&revoked, &pin)?;
    selected.recheck(&home)?;
    let prepare = || -> Result<PendingChat, Box<dyn std::error::Error>> {
        let (inputs, _) = SelectedInputs::review(
            &checked,
            &vault,
            &home,
            &model,
            &path.join("models/sample").join(leaf),
            4096,
            &path,
        )?;
        let (candidate, mut code) = crate::archive::stored::selection::select_files(
            &versions, &home, target, &host, key, None,
        )
        .map_err(|_| "review")?
        .ok_or("runtime")?;
        assert!(!candidate.pinned);
        code.bind(&payload)?;
        let generation = inputs.generation.clone();
        let trust = inputs.profile_trust(&root.join("state"))?;
        let recording = Recording::take(inputs, code, payload.clone()).ok_or("binding")?;
        let mut reply = fixture();
        set(&mut reply, "", "model", json!("sample"));
        let measured = assess(&reply, "sample", Duration::from_secs(2)).ok_or("measurement")?;
        Ok(PendingChat {
            isolation: crate::isolation::Evidence::untested(true),
            trust,
            owner: Box::new(|| Ok(())),
            recording,
            generation,
            measured,
        })
    };
    // No execution. The reviewed private cache stays intact throughout.
    let reviewed = prepare()?;
    let issue = |target: &Path| -> Result<(), Box<dyn std::error::Error>> {
        let mut gateway = crate::gateway::Gateway::new(8642, "sample").map_err(|_| "gateway")?;
        let file = reviewed.recording.deliver(
            &mut gateway,
            target,
            &path,
            Vault::open(base.child("vault")?)?,
        )?;
        assert!(file.starts_with(target) && file.exists());
        gateway.revoke();
        assert!(!file.exists());
        Ok(())
    };
    let foreign = base.mkdir("foreign-profile")?;
    foreign.remember(&checked.pin)?;
    let before = foreign.entries()?;
    assert!(issue(&root.join("foreign-profile")).is_err());
    assert_eq!(foreign.entries()?, before);
    let state = root.join("state");
    issue(&state)?;
    fs::rename(&pin, &revoked)?;
    assert!(issue(&state).is_err());
    fs::rename(&revoked, &pin)?;
    issue(&state)?;
    let release = path.join("engines/llama.cpp/v1.10.0");
    let public = rlq_vault::records::public(key).map_err(|_| "fixture public key")?;
    let signer = rlq_vault::records::digest(public.as_bytes());
    let manifest = rlq_vault::records::digest(&fs::read(release.join(target).join("engine.json"))?);
    let source = rlq_vault::records::digest(&fs::read(release.join("source.json"))?);
    // Only the test supplies independent pins for the inert build. Production
    // must still refuse it even though the supplied signature verifies.
    let session_name = crate::gateway::secret().map_err(|_| "session")?;
    let session = tmp.join(&session_name);
    let version = "v1.10.0";
    assert!(ReviewedDiagnostic::review(select()?.0, &state, version, key).is_err());
    let approve = |digest: String| {
        owner_release::Approved::fixture_native(
            signer.clone(),
            manifest.clone(),
            source.clone(),
            digest,
            "a".repeat(40),
        )
    };
    let server = rlq_vault::records::digest(&fs::read(root.join("llama-server"))?);
    let request = |release| -> Result<ReviewedDiagnostic, Box<dyn std::error::Error>> {
        Ok(ReviewedDiagnostic::review_with(
            select()?.0,
            &state,
            version,
            key,
            target,
            release,
        )?)
    };
    assert!(request(approve("0".repeat(64))).is_err());
    let decision = request(approve(server.clone()))?;
    decision.verify()?;
    let candidate = decision.candidate();
    assert!(candidate.cache_verified && candidate.local_space_sufficient && candidate.pinned);
    assert_eq!(candidate.version, version);
    assert!(!session.try_exists()?);
    let session_dir = Directory::absolute(&tmp)?.mkdir(&session_name)?;
    session_dir.mkdir("work")?;
    session_dir.mkdir("keys")?;
    // Binding a client prepares one text route. It does not start a
    // listener, issue an access file or run any of the fixture programs.
    let before_clients = home.entries()?;
    let session_entries = session_dir.entries()?;
    // The inert build is signed but has no production comparison grant.
    assert!(ReviewedComparison::review(select()?.0, &state, version, key).is_err());
    let comparison = || -> Result<ReviewedComparison, Box<dyn std::error::Error>> {
        Ok(ReviewedComparison::fixture(request(approve(
            server.clone(),
        ))?))
    };
    let reviewed_comparison = comparison()?;
    reviewed_comparison.verify()?;
    assert_eq!(reviewed_comparison.candidate().manifest_sha256, manifest);
    let comparison_launch = reviewed_comparison.bind(&session)?.into_launch();
    assert!(comparison_launch.application_offline);
    assert_eq!(comparison_launch.routes, ["/v1/chat/completions"]);
    comparison_launch
        .prepared
        .as_ref()
        .ok_or("comparison preparation")?
        .verify(&comparison_launch)?;
    let stale_comparison = comparison()?;
    // An authenticated runtime and a comparison review are both insufficient
    // for an interactive chat grant. Bind only the in-test approval here.
    assert!(ReviewedChat::review(select()?.0, &state, version, key).is_err());
    let chat = || -> Result<ReviewedChat, Box<dyn std::error::Error>> {
        Ok(ReviewedChat::fixture(request(approve(server.clone()))?))
    };
    let reviewed_chat = chat()?;
    reviewed_chat.verify()?;
    assert_eq!(reviewed_chat.candidate().manifest_sha256, manifest);
    let chat_launch = reviewed_chat.bind(&session)?.into_launch();
    assert!(chat_launch.application_offline);
    assert_eq!(chat_launch.routes, ["/v1/chat/completions"]);
    assert_eq!(chat_launch.payload, payload);
    chat_launch
        .prepared
        .as_ref()
        .ok_or("chat preparation")?
        .verify(&chat_launch)?;
    let stale_chat = chat()?;
    assert_eq!(home.entries()?, before_clients);
    assert_eq!(session_dir.entries()?, session_entries);
    let mut stale_clients = Vec::new();
    for (protocol, route) in [
        (TextClient::Codex, "/v1/responses"),
        (TextClient::ClaudeCode, "/v1/messages"),
    ] {
        let port = 8642;
        assert!(ReviewedClient::review(select()?.0, &state, version, key, protocol, port).is_err());
        let client = |inputs, port, release| {
            ReviewedClient::fixture(inputs, &state, version, key, protocol, port, release)
        };
        assert!(client(select()?.0, 0, approve(server.clone())).is_err());
        assert!(client(select()?.0, port, approve("0".repeat(64))).is_err());
        let wrong_manifest = owner_release::Approved::fixture_native(
            signer.clone(),
            "0".repeat(64),
            source.clone(),
            server.clone(),
            "a".repeat(40),
        );
        assert!(client(select()?.0, port, wrong_manifest).is_err());
        let reviewed_client = client(select()?.0, port, approve(server.clone()))?;
        reviewed_client.verify()?;
        let runtime = reviewed_client.candidate();
        assert!(runtime.pinned && runtime.cache_verified && runtime.local_space_sufficient);
        assert_eq!(runtime.version, version);
        assert_eq!(runtime.signer, signer);
        assert_eq!(runtime.manifest_sha256, manifest);
        assert_eq!(runtime.source_manifest_sha256, source);
        assert_eq!(runtime.server_sha256, server);
        assert_eq!(home.entries()?, before_clients);
        let launch = reviewed_client.bind(&session)?.into_launch();
        assert!(launch.application_offline);
        assert_eq!(launch.routes, [route]);
        assert_eq!(launch.payload, payload);
        launch
            .prepared
            .as_ref()
            .ok_or("client preparation")?
            .verify(&launch)?;
        assert_eq!(home.entries()?, before_clients);
        assert_eq!(session_dir.entries()?, session_entries);
        for leaf in ["keys", "work"] {
            assert!(session_dir.child(leaf)?.entries()?.is_empty());
        }
        let pending = client(select()?.0, port, approve(server.clone()))?;
        pending.verify()?;
        stale_clients.push(pending);
    }
    let mut spec = decision.bind(&session)?.into_launch();
    assert!(spec.application_offline && spec.routes == [ROUTE]);
    #[cfg(target_os = "linux")]
    assert!(!spec.accepted_landlock && !spec.lifecycle_only);
    assert_eq!(spec.payload, payload);
    assert!(spec.code.program().path.is_relative());
    spec.code.bind(&spec.payload)?;
    assert_eq!(spec.code.program().path, payload.join("llama-server"));
    let binding = spec.prepared.as_ref().ok_or("missing preparation")?;
    binding.verify(&spec)?;
    for leaf in ["keys", "work"] {
        fs::rename(session.join(leaf), root.join("saved-dir"))?;
        session_dir.mkdir(leaf)?;
        assert!(binding.verify(&spec).is_err());
        fs::remove_dir(session.join(leaf))?;
        fs::rename(root.join("saved-dir"), session.join(leaf))?;
        binding.verify(&spec)?;
    }
    let code = &reviewed.recording.code;
    let called = std::cell::Cell::new(false);
    let preflight = |decision: io::Result<()>| {
        called.set(false);
        code.recheck_launch(&reviewed.generation, &payload, |current, local| {
            called.set(true);
            assert_eq!(local.identity(), home.identity());
            assert!(current.pinned && current.cache_verified);
            assert!(!current.launch_authorized && !current.loader_verified);
            assert_eq!(current.version, "v1.10.0");
            assert_eq!(current.target, target);
            assert_eq!(current.signer, signer);
            assert_eq!(current.manifest_sha256, manifest);
            assert_eq!(current.source_manifest_sha256, source);
            decision
        })
    };
    let before = home.entries()?;
    preflight(Ok(()))?;
    assert!(called.get());
    let denied = io::Error::new(io::ErrorKind::PermissionDenied, "fixture review denied");
    assert!(preflight(Err(denied)).is_err_and(|e| e.to_string() == "fixture review denied"));
    assert!(called.get());

    let trust = super::super::before_staging(&selected, code, &payload, |_| true)?
        .ok_or("missing preflight model trust")?;
    trust.verify()?;
    assert!(super::super::before_staging(&selected, code, &payload, |_| false).is_err());
    // The approval must not outlive even a byte-identical replacement of
    // the model pin while the owner is reviewing the verified candidate.
    let stale_review = request(approve(server.clone()))?;
    stale_review.verify()?;
    let replacement = root.join("replacement");
    fs::copy(&pin, &replacement)?;
    let mut swapped = None;
    let rejected = super::super::before_staging(&selected, code, &payload, |_| {
        swapped = Some(fs::rename(&pin, &revoked).and_then(|()| fs::rename(&replacement, &pin)));
        true
    });
    swapped.ok_or("approval callback skipped")??;
    assert!(rejected.is_err());
    assert!(trust.verify().is_err());
    assert!(binding.verify(&spec).is_err());
    assert!(stale_review.verify().is_err());
    assert!(stale_review.bind(&session).is_err());
    assert!(stale_comparison.verify().is_err());
    assert!(stale_comparison.bind(&session).is_err());
    assert!(stale_chat.verify().is_err());
    assert!(stale_chat.bind(&session).is_err());
    for client in stale_clients {
        assert!(client.verify().is_err());
        assert!(client.bind(&session).is_err());
    }
    assert_eq!(session_dir.entries()?, session_entries);
    assert!(session_dir.child("work")?.entries()?.is_empty());
    assert!(session_dir.child("keys")?.entries()?.is_empty());
    fs::remove_dir_all(&session)?;
    fs::rename(&revoked, &pin)?;
    selected.recheck(&home)?;
    assert_eq!(home.entries()?, before);
    code.verify_cache(&payload)?;
    for item in [
        "source.json.sig".to_owned(),
        format!("{target}/engine.json.sig"),
        format!("{target}/payload/{library}"),
    ] {
        let file = release.join(&item);
        let original = fs::read(&file)?;
        let mut changed = original.clone();
        *changed.first_mut().ok_or("empty file")? ^= 1;
        fs::write(&file, &changed)?;
        code.verify_cache(&payload)?;
        assert!(preflight(Ok(())).is_err(), "{item}");
        assert!(!called.get(), "unverified candidate reached review: {item}");
        fs::write(&file, original)?;
        preflight(Ok(()))?;
        assert!(called.get());
    }
    let old = path.join("engines/llama.cpp");
    let moved = path.join("engines/other");
    fs::rename(&old, &moved)?;
    fs::create_dir(&old)?;
    fs::rename(moved.join("v1.10.0"), &release)?;
    assert!(preflight(Ok(())).is_err());
    assert!(!called.get());
    fs::rename(&release, moved.join("v1.10.0"))?;
    fs::remove_dir(&old)?;
    fs::rename(&moved, &old)?;
    preflight(Ok(()))?;
    assert!(called.get());
    drop(vault.writer(home.local_id(false)?)?);
    assert!(preflight(Ok(())).is_err());
    assert!(!called.get());
    assert_eq!(home.entries()?, before);
    code.verify_cache(&payload)?;
    assert!(selected.recheck(&home).is_err());
    assert!(active.verify().is_err());
    let stale = prepare()?;
    drop(vault.writer(home.local_id(false)?)?);
    assert!(stale.save(&vault, &path, &home, 16 << 30).is_err());
    let mut cancelled = prepare()?;
    cancelled.owner = Box::new(|| Err(io::ErrorKind::Interrupted.into()));
    let before_cancel = vault.generation(&path)?;
    assert!(
        cancelled
            .save(&vault, &path, &home, 16 << 30)
            .is_err_and(|e| e.kind() == io::ErrorKind::Interrupted)
    );
    before_cancel.verify()?;
    let stale_pin = prepare()?;
    fs::copy(&pin, &replacement)?;
    fs::rename(&pin, &revoked)?;
    fs::rename(&replacement, &pin)?;
    assert!(stale_pin.save(&vault, &path, &home, 16 << 30).is_err());
    before_cancel.verify()?;
    fs::rename(&revoked, &pin)?;
    // A changed destination after writer acquisition must prevent intent.
    let attempts = std::cell::Cell::new(0);
    let before_journal = vault.journal.entries()?;
    let baseline = || {
        attempts.set(attempts.get() + 1);
        if attempts.get() == 1 {
            Ok(())
        } else {
            Err(io::ErrorKind::PermissionDenied.into())
        }
    };
    assert!(
        prepare()?
            .save_guarded(&vault, &path, &home, 16 << 30, || Ok(()), baseline)
            .is_err()
    );
    assert_eq!(attempts.get(), 2);
    assert_eq!(before_journal, vault.journal.entries()?);
    let cache_change = prepare()?;
    let stale_cache = request(approve(server.clone()))?;
    stale_cache.verify()?;
    let lib = payload.join(library);
    let bytes = fs::read(&lib)?;
    fs::write(&lib, &bytes)?;
    assert!(stale_cache.verify().is_err());
    assert!(cache_change.save(&vault, &path, &home, 16 << 30).is_err());
    assert!(disk::generations(&vault, &home, checked.pin.model)?.is_empty());
    assert!(prepare()?.save(&vault, &path, &home, 16 << 30)?.passed());
    let rows = disk::generations(&vault, &home, checked.pin.model)?;
    let [row] = rows.as_slice() else {
        return Err("missing history".into());
    };
    assert_eq!(row.chat_passed, Some(true));
    assert_eq!(row.version, "v1.10.0");
    assert_eq!(row.template_sha256, rlq_vault::records::digest(b"inert"));
    assert_eq!(row.memory_class_gib, 16);
    let preview = |version: &str, release: bool| {
        let mut command = Command::new(repo.join("target/debug/rlq"));
        command
            .env("HOME", &root)
            .env("RELIQUARY_HOME", root.join("state"))
            .env("RELIQUARY_OFFLINE", "1")
            .args(["--json", "--vault"])
            .arg(&path)
            .args([
                "engines",
                "remove",
                version,
                "--verify-key",
                key,
                "--dry-run",
            ]);
        if release {
            command.arg("--release-retention");
        }
        command.output()
    };
    let blocked = preview("v1.10.0", false)?;
    assert_eq!(blocked.status.code(), Some(4), "{blocked:?}");
    assert!(String::from_utf8_lossy(&blocked.stdout).contains("ENGINE_RETAINED"));
    for (version, release) in [("v1.10.0", true), ("v1.9.0", false)] {
        let plan = preview(version, release)?;
        assert!(plan.status.success(), "{plan:?}");
    }
    let (fresh, _) = select()?;
    fresh.recheck(&home)?;
    fs::write(model_path.join("repair/model.json.sig.copy"), b"changed")?;
    assert!(fresh.recheck(&home).is_err());
    fs::remove_dir_all(root)?;
    Ok(())
}
