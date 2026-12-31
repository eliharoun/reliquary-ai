//! Development probes only. Use the normal inventory dialogue without a
//! fixture binding. No expected field, category or pair ID reaches the model.
use super::*;
use crate::{Look, Reply, brain};

const PROMPTS: &[u8] = include_bytes!("../../../../../../tests/contracts/ask_pairs.json");

fn probe(
    scope: &Look,
    model: &str,
    mut review: Option<&mut Vec<Value>>,
    mut exchange: impl FnMut(Request) -> Result<Vec<u8>>,
) -> Result<Value> {
    let pairs: [[String; 2]; 12] = serde_json::from_slice(PROMPTS).map_err(|_| Fault::Invalid)?;
    let initial = crate::translate("ask-instruction-missing").ok_or(Fault::Invalid)?;
    let retry = crate::translate("ask-instruction-clarify").ok_or(Fault::Invalid)?;
    let mut counts = [(0u32, 0u32); 2];
    let mut exchanges = 0;
    let mut complete_pairs = 0;
    for [first, second] in pairs {
        let mut both = true;
        for (prompt, bucket, question) in [(&first, 0, true), (&second, 1, false)] {
            let mut turns = 0;
            let reply = brain::ask(scope, Provider::Ollama, model, prompt, |request| {
                let text = request
                    .body
                    .pointer("/messages/1/content")
                    .and_then(Value::as_str)
                    .ok_or(Fault::Invalid)?;
                let history = match turns {
                    0 => json!([]),
                    1 => json!([{"error":"INVALID_RESPONSE"}]),
                    _ => return Err(Fault::Restricted),
                };
                let instruction = if turns == 0 { &initial } else { &retry };
                if !request.withheld
                    || request
                        .body
                        .pointer("/messages/0/content")
                        .and_then(Value::as_str)
                        != Some(instruction.as_str())
                    || records::parse(text.as_bytes()).map_err(|_| Fault::Invalid)?
                        != json!({"request":prompt,"permitted":[],"observations":history})
                {
                    return Err(Fault::Restricted);
                }
                turns += 1;
                exchanges += 1;
                exchange(request)
            })?;
            let count = counts.get_mut(bucket).ok_or(Fault::Invalid)?;
            let asked = match reply {
                Reply::Question { .. } => {
                    count.0 += 1;
                    true
                }
                Reply::Answer { .. } => {
                    count.1 += 1;
                    false
                }
                Reply::Action { .. } => return Err(Fault::Restricted),
            };
            if let Some(rows) = &mut review {
                rows.push(json!({"request": prompt, "reply": reply}));
            }
            both &= asked == question;
        }
        complete_pairs += u32::from(both);
    }
    let [(vq, va), (oq, oa)] = counts;
    Ok(
        json!({"clarification":{"question":vq,"answer":va},"unrelated":{"question":oq,"answer":oa},
        "initial_sha256":records::digest(initial.as_bytes()),"retry_sha256":records::digest(retry.as_bytes()),
        "both_fields_matched":complete_pairs,"exchanges":exchanges,"prompts_sha256":records::digest(PROMPTS)}),
    )
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(super) fn live(
    root: &std::path::Path,
    cpu: &mut CpuOllama,
    verify: &dyn Fn() -> Result<()>,
) -> Result<()> {
    let dir = rlq_vault::fsx::Directory::absolute(root)?;
    dir.require_local_write()?;
    let scope = Look::new(root.join("state"), root.join("vault"), true)?;
    let guard = scope.dialogue_guard()?;
    let model = cpu.model().to_owned();
    let mut review = (std::env::var("RLQ_CPU_PAIR_REVIEW").as_deref() == Ok("1")).then(Vec::new);
    let report = probe(&scope, &model, review.as_mut(), |mut request| {
        cpu.prepare(&mut request)?;
        cpu.exchange_guarded(request, &|| {
            guard()?;
            verify()
        })
    })?;
    verify()?;
    guard()?;
    dir.put_new(
        "pair-shapes.json",
        &serde_json::to_vec(&report).map_err(|_| Fault::Invalid)?,
    )?;
    if let Some(rows) = review {
        guard()?;
        verify()?;
        dir.put_new(
            "pair-replies.json",
            &serde_json::to_vec(&json!({"summary":report, "rows":rows}))
                .map_err(|_| Fault::Invalid)?,
        )?;
    }
    dir.verify()?;
    Ok(())
}

#[test]
fn pairs_never_disclose_state_or_enable_inspections() -> Result<()> {
    use crate::{Approval, Context, Input};
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?
        .join(format!("rlq-pairs-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir(&root).map_err(|_| Fault::Storage)?;
    let home = root.join("state");
    let vault = root.join("vault");
    let cx = Context::new(home.clone(), vault.clone(), true)?;
    let input = Input::Create {
        name: "demo".into(),
    };
    let plan = cx.plan(input.clone())?;
    cx.apply(&input, &plan, Approval::script(&plan), |_| {})?;
    let scope = Look::new(home, vault, true)?;
    let mut n = 0;
    let mut review = Vec::new();
    let result = probe(&scope, "demo", Some(&mut review), |_| {
        n += 1;
        let reply = match n % 3 {
            1 => json!({"action":"list_models","input":{}}),
            2 => json!({"question":"Which model?"}),
            _ => json!({"answer":"Private sample response"}),
        };
        Ok(json!({"model":"demo","done":true,"done_reason":"stop",
            "message":{"role":"assistant","content":reply.to_string()}})
        .to_string()
        .into_bytes())
    })?;
    for (phase, key) in [
        ("initial_sha256", "ask-instruction-missing"),
        ("retry_sha256", "ask-instruction-clarify"),
    ] {
        let guide = crate::translate(key).ok_or(Fault::Invalid)?;
        assert_eq!(
            result.get(phase),
            Some(&json!(records::digest(guide.as_bytes())))
        );
    }
    assert_eq!(result.get("exchanges"), Some(&json!(36)));
    assert_eq!(result.get("both_fields_matched"), Some(&json!(12)));
    assert!(!result.to_string().contains("Private"));
    assert_eq!(review.len(), 24);
    assert_eq!(
        review.first().and_then(|r| r.get("reply")),
        Some(&json!({"question":"Which model?"}))
    );
    assert_eq!(
        review.last().and_then(|r| r.get("reply")),
        Some(&json!({"answer":"Private sample response"}))
    );
    let mut sent = 0;
    assert_eq!(
        probe(&scope, "demo", None, |_| {
            sent += 1;
            Err(Fault::Changed)
        }),
        Err(Fault::Changed)
    );
    assert_eq!(sent, 1);
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}
