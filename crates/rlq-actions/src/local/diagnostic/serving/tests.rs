use super::*;

#[test]
fn serving_rejects_untrusted_callers_before_inspecting_storage() -> Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?
        .join(Uuid::now_v7().to_string());
    for (caller, offline) in [
        ("cli", false),
        ("agent", true),
        ("mcp", true),
        ("script", true),
    ] {
        let mut cx = Context::new(root.join("home"), root.join("drive"), offline)?;
        cx.caller = caller.into();
        let selection = ServingSelection {
            client: Client::ClaudeCode,
            version: "bad".into(),
            verification_key: "bad".into(),
            port: None,
            context: 0,
        };
        assert!(matches!(
            cx.review_serving("bad", "bad", selection),
            Err(Fault::Restricted)
        ));
    }
    assert!(!root.exists());
    Ok(())
}

#[cfg(any(
    target_arch = "aarch64",
    all(target_os = "linux", target_arch = "x86_64")
))]
pub(in crate::local::diagnostic) fn signed_scope(
    cx: &Context,
    model: &Model,
    key: &str,
    diagnostic: &Consent,
) -> Result<()> {
    let plan = &diagnostic.plan;
    let vault = cx.open()?;
    let local = cx.local(false)?.ok_or(Fault::Missing)?;
    let original = local.entries()?;
    let scope = Scope::capture(cx, model, None, plan.runtime.session_peak_bytes)?;
    let other = Scope::capture(cx, model, Some(scope.port), plan.runtime.session_peak_bytes)?;
    let mut changed_idle = Scope::capture(cx, model, None, plan.runtime.session_peak_bytes)?;
    assert_eq!(changed_idle.idle_minutes, 10);
    changed_idle.idle_minutes = 1;
    assert_eq!(changed_idle.verify(cx), Err(Fault::Changed));
    let now = Timestamp::now().as_second();
    let id = Uuid::now_v7().to_string();
    let consent = |s: &Scope, client| {
        let view = presentation(cx, s, &plan.vault_id, client, &plan.inputs, &plan.runtime)?;
        Approval::create(s, &diagnostic.observed, id.clone(), now, view)
    };
    for client in [Client::ClaudeCode, Client::Codex] {
        let make = || ServingSelection {
            client,
            version: plan.runtime.version.clone(),
            verification_key: key.into(),
            port: None,
            context: plan.inputs.context,
        };
        for c in [
            Context::new(cx.home.clone(), cx.vault.clone(), true)?,
            Context::desktop(cx.home.clone(), cx.vault.clone())?,
        ] {
            assert!(matches!(
                c.review_serving(&plan.vault_id, &model.id, make()),
                Err(Fault::Restricted)
            ));
        }
        let approved = consent(&scope, client)?;
        let hash = &approved.hash;
        assert_eq!(&consent(&scope, client)?.hash, hash);
        assert_ne!(&consent(&other, client)?.hash, hash);
        assert_ne!(&consent(&changed_idle, client)?.hash, hash);
        assert_ne!(&plan.plan_hash, hash);
        assert_eq!(approved.confirm(hash, false, now), Err(Fault::Cancelled));
        assert_eq!(approved.confirm(hash, true, now - 1), Err(Fault::Expired));
        assert_eq!(
            approved.confirm(hash, true, now + LIFETIME),
            Err(Fault::Expired)
        );
        approved.confirm(hash, true, now)?;
        let text = approved.view.to_string();
        assert!(!text.contains(key) && !text.contains(cx.home.to_str().ok_or(Fault::Invalid)?));
        let different = if client == Client::Codex {
            Client::ClaudeCode
        } else {
            Client::Codex
        };
        assert_eq!(
            consent(&scope, different)?.confirm(hash, true, now),
            Err(Fault::Changed)
        );
    }
    assert_eq!(original, local.entries()?);
    let grant = consent(&scope, Client::Codex)?;
    let secret = records::digest(b"disposable serving test");
    let mut file = local.gateway_file(&vault.root, vault.id, &secret)?;
    let ready = || Ready {
        hash: grant.hash.clone(),
        port: scope.port,
        file: file.name().into(),
        fingerprint: records::digest_bytes(secret.as_bytes()),
    };
    let reject = |r: Ready| {
        r.use_client(cx, &scope, &grant.hash, &|| true, |_, _| {
            panic!("invalid handoff")
        })
    };
    let mut wrong = ready();
    wrong.port = 0;
    assert_eq!(reject(wrong), Err(Fault::Changed));
    let mut wrong = ready();
    wrong.fingerprint = [0; 32];
    assert_eq!(reject(wrong), Err(Fault::Changed));
    let mut wrong = ready();
    wrong.hash = plan.plan_hash.clone();
    assert_eq!(reject(wrong), Err(Fault::Changed));
    let mut wrong = ready();
    wrong.file = "identity.key".into();
    assert!(reject(wrong).is_err());
    let active = ready();
    let receipt = serde_json::to_string(&active).map_err(|_| Fault::Invalid)?;
    assert!(!receipt.contains(&secret));
    let result = active.use_client(cx, &scope, &grant.hash, &|| true, |received, current| {
        assert!(received == secret && current());
        file.remove()?;
        assert!(!current());
        Ok(())
    });
    assert_eq!(result, Err(Fault::Cancelled));
    assert_eq!(original, local.entries()?);
    Ok(())
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "tests/contracts/serving.py supplies an ephemeral synthetic gateway"]
fn signed_client_launch() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::{io::Read, os::unix::net::UnixStream};
    let stream = UnixStream::connect(std::env::var_os("RLQ_CLIENT_CHANNEL").ok_or("channel")?)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut data = String::new();
    stream.take(96).read_to_string(&mut data)?;
    let mut words = data.split_ascii_whitespace();
    let client = match words.next() {
        Some("codex") => Client::Codex,
        Some("claude") => Client::ClaudeCode,
        _ => return Err("unknown fixture".into()),
    };
    let port = words.next().ok_or("port")?.parse()?;
    let key = words.next().ok_or("key")?;
    assert!(words.next().is_none());
    let answer = launch(
        client,
        "sample",
        port,
        4096,
        "Return the fixture marker.",
        key,
        &|| true,
    )
    .map_err(|_| "launch failed")?;
    assert!(answer == "synthetic-route-ok");
    Ok(())
}
