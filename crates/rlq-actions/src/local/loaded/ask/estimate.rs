//! Bind one cached, still-pending signed estimate to one gallery inquiry.
//! No live Hub access, refreshed plan, or authority to approve a request.
use super::*;

pub(super) fn selected(scope: &str) -> Option<&str> {
    let (id, binding) = scope.strip_prefix("estimate:")?.split_once(':')?;
    records::id(id).ok()?;
    crate::catalogue::hex(binding, 64).then_some(id)
}

fn stamps(cx: &Context, id: &str) -> Result<[Stamp; 3]> {
    let home = cx.local(false)?.ok_or(Fault::Changed)?;
    let stamp = |name: &str| -> Result<Stamp> {
        home.require_private_data(name)?;
        Ok(Stamp::read(&home.read(name)?)?)
    };
    Ok([
        stamp("host.id")?,
        stamp("agent-signing.key")?,
        stamp(&format!("agent-{id}.request"))?,
    ])
}

fn row(cx: &Context, inquiry: &str, id: &str, look: &Look) -> Result<Value> {
    if !cx.offline_desktop() || records::id(id).is_err() {
        return Err(Fault::Restricted);
    }
    let specs = look.helper_specs();
    let [spec] = specs.as_slice() else {
        return Err(Fault::Restricted);
    };
    if spec.name != "plan_save" {
        return Err(Fault::Restricted);
    }
    let before = stamps(cx, id)?;
    let cached = look.cached_preview(id)?;
    let repo = cached
        .get("repo")
        .and_then(Value::as_str)
        .ok_or(Fault::Damage)?;
    let revision = cached
        .get("revision")
        .and_then(Value::as_str)
        .ok_or(Fault::Damage)?;
    if spec
        .schema
        .pointer("/properties/repo/const")
        .and_then(Value::as_str)
        != Some(repo)
    {
        return Err(Fault::Changed);
    }
    let pending = Review::pending_estimate(cx.home.clone(), id)?;
    let size = pending
        .pointer("/estimate/download_bytes")
        .and_then(Value::as_u64)
        .ok_or(Fault::Damage)?;
    let expires = pending
        .pointer("/summary/expires_at")
        .and_then(Value::as_i64)
        .ok_or(Fault::Damage)?;
    // Reuse the owner review's authenticated ticket binding, never its
    // mutation method. Compare it under the same private file identities.
    let signed = Review::review_decline(cx.home.clone(), id)?;
    if pending.get("summary") != Some(&signed.summary())
        || cached.get("download_bytes").and_then(Value::as_u64) != Some(size)
        || stamps(cx, id)? != before
    {
        return Err(Fault::Changed);
    }
    let scope = bind(inquiry, id, signed.binding(), &pending, &before)?;
    if expires <= Timestamp::now().as_second() {
        return Err(Fault::Expired);
    }
    Ok(
        json!({"plan_id":id,"repo":repo,"revision":revision,"expires_at":expires,
        "download_bytes":size,"scope":scope}),
    )
}

fn bind(
    inquiry: &str,
    id: &str,
    ticket: &str,
    pending: &Value,
    identities: &[Stamp; 3],
) -> Result<String> {
    let binding = digest(&(
        "gallery-pending-estimate-v1",
        inquiry,
        id,
        identities,
        ticket,
        pending,
    ))?;
    Ok(format!("estimate:{id}:{binding}"))
}

pub(super) fn verify(cx: &Context, inquiry: &str, scope: &str, look: &Look) -> Result<()> {
    look.verify_scope()?;
    if let Some(id) = selected(scope)
        && row(cx, inquiry, id, look)?
            .get("scope")
            .and_then(Value::as_str)
            != Some(scope)
    {
        return Err(Fault::Changed);
    }
    Ok(())
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl DesktopLoaded {
    pub fn ask_estimates(
        &self,
        cx: &Context,
        selection: (&str, &str, &str),
        engine: &str,
        offset: usize,
    ) -> Result<Value> {
        if !offset.is_multiple_of(32) || offset.checked_add(32).is_none() {
            return Err(Fault::Invalid);
        }
        self.verify_preview(cx, selection, engine)?;
        let (id, drive, model) = selection;
        let page = Review::list_approvals(cx.home.clone(), offset)?;
        let rows = page
            .get("approvals")
            .and_then(Value::as_array)
            .ok_or(Fault::Damage)?;
        let mut candidates = Vec::new();
        for candidate in rows {
            rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
            if candidate.get("action").and_then(Value::as_str) != Some("save") {
                continue;
            }
            let plan = candidate
                .get("plan_id")
                .and_then(Value::as_str)
                .ok_or(Fault::Damage)?;
            // Requests from other drives or no longer available do not
            // contribute even a name to this page.
            if let Ok(look) = Look::cached_only(cx.home.clone(), cx.vault.clone(), plan)
                && let Ok(estimate) = row(cx, id, plan, &look)
            {
                candidates.push((plan, estimate));
            }
        }
        // A later candidate may take time to read. Discard earlier rows
        // if their signed requests or pending status changed meanwhile.
        let mut estimates = Vec::new();
        for (plan, estimate) in candidates {
            rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
            if let Ok(look) = Look::cached_only(cx.home.clone(), cx.vault.clone(), plan)
                && row(cx, id, plan, &look).as_ref() == Ok(&estimate)
            {
                estimates.push(estimate);
            }
        }
        self.verify_preview(cx, selection, engine)?;
        let now = Timestamp::now().as_second();
        estimates.retain(|v| {
            v.get("expires_at")
                .and_then(Value::as_i64)
                .is_some_and(|expires| expires > now)
        });
        let next = page.get("next_offset").ok_or(Fault::Damage)?;
        Ok(
            json!({"id":id,"drive":drive,"model":model,"engine":engine,"offset":offset,
                  "estimates":estimates,"next_offset":next}),
        )
    }
}

#[test]
fn one_estimate_requires_a_canonical_bound_scope_and_separate_consent() {
    let id = Uuid::now_v7().to_string();
    let hash = "ab".repeat(32);
    let scope = format!("estimate:{id}:{hash}");
    assert_eq!(selected(&scope), Some(id.as_str()));
    assert!(permits(&scope, "plan_save"));
    assert!(terminal_prompt("test", &scope).is_err());
    for tool in [
        "list_models",
        "list_drives",
        "check_fit",
        "get_job",
        "apply_plan",
        "plan_set",
        "plan_add",
    ] {
        assert!(!permits(&scope, tool));
    }
    for addr in ["127.0.0.1:11434", "127.0.0.1:1234"] {
        let phrase = format!("ESTIMATE {addr}");
        assert_eq!(validate("test", &scope, &phrase, addr), Ok(true));
        assert!(validate("test", "inventory", &phrase, addr).is_err());
        assert!(validate("test", &scope, &format!("INVENTORY {addr}"), addr).is_err());
        assert!(validate("test", &scope, &phrase, "other").is_err());
        for bad in [
            "estimate".into(),
            format!("estimate:{id}"),
            format!("estimate:{id}:{}", hash.to_uppercase()),
            format!("estimate:{id}:{hash}:"),
            format!("estimate:{id}:abc"),
            format!("estimate:{}:{hash}", Uuid::nil()),
            format!("estimate:{}:{hash}", id.replace('-', "")),
        ] {
            assert!(!permits(&bad, "plan_save"));
            assert!(validate("test", &bad, &phrase, addr).is_err());
        }
    }
}

#[test]
fn token_changes_with_inquiry_ticket_estimate_and_file_identity() -> Result<()> {
    let first = Uuid::now_v7().to_string();
    let second = Uuid::now_v7().to_string();
    let plan = Uuid::now_v7().to_string();
    let ticket = "a".repeat(64);
    let private = json!({"estimate":{"download_bytes":123},"summary":{"expires_at":456}});
    let stamp = Stamp {
        device: 1,
        inode: 2,
        len: 3,
        modified: (4, 0),
        changed: (5, 0),
    };
    let stamps = [stamp; 3];
    let scope = bind(&first, &plan, &ticket, &private, &stamps)?;
    assert_eq!(selected(&scope), Some(plan.as_str()));
    assert_ne!(scope, bind(&second, &plan, &ticket, &private, &stamps)?);
    assert_ne!(
        scope,
        bind(&first, &plan, &"b".repeat(64), &private, &stamps)?
    );
    assert_ne!(scope, bind(&first, &plan, &ticket, &json!({}), &stamps)?);
    for i in 0..3 {
        let mut replaced = stamps;
        replaced.get_mut(i).ok_or(Fault::Invalid)?.inode += 1;
        assert_ne!(scope, bind(&first, &plan, &ticket, &private, &replaced)?);
    }
    Ok(())
}
