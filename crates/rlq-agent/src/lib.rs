#![forbid(unsafe_code)]
//! Shared helper protocol used by front ends through the action boundary.
#[cfg(test)]
use rlq_actions::Result;
pub use rlq_actions::brain::*;
#[cfg(all(test, unix))]
use rlq_actions::{Fault, Reply};
#[cfg(test)]
use serde_json::json;
#[test]
fn f30_local_request_contract() -> Result<()> {
    for p in [Provider::Ollama, Provider::LmStudio] {
        let r = p.request("demo", &json!({"request":"untrusted"}))?;
        assert!(r.endpoint.starts_with("http://127.0.0.1:"));
        assert_eq!(r.body.get("stream"), Some(&json!(false)));
        assert!(p.request("https://example.com", &json!({})).is_err());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn f30_bounded_retry_and_inspection() -> Result<()> {
    use rlq_actions::{Approval, Context, Input, Look};
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?
        .join(format!("rlq-ask-{}", std::process::id()));
    std::fs::create_dir(&root).map_err(|_| Fault::Storage)?;
    let home = root.join("home");
    let vault = root.join("drive");
    let cx = Context::new(home.clone(), vault.clone(), true)?;
    let input = Input::Create {
        name: "sample".into(),
    };
    let plan = cx.plan(input.clone())?;
    cx.apply(&input, &plan, Approval::script(&plan), |_| {})?;
    let look = Look::new(home, vault, true)?;
    let mut count = 0;
    let mut fake = |_: Request| -> Result<Vec<u8>> {
        count += 1;
        let reply = match count {
            1 => json!({"action":"apply_plan","input":{"approval":true}}),
            2 => json!({"action":"list_models","input":{}}),
            _ => json!({"answer":"ok"}),
        };
        Ok(
            json!({"model":"demo","done":true,"done_reason":"stop","message":{"role":"assistant","content":reply.to_string()}})
                .to_string()
                .into_bytes(),
        )
    };
    assert!(matches!(
        ask(&look, Provider::Ollama, "demo", "List models", &mut fake)?,
        Reply::Answer { .. }
    ));
    assert_eq!(count, 3);
    let mut n = 0;
    assert!(
        ask(&look, Provider::Ollama, "demo", "hello", |_| {
            n += 1;
            Ok(vec![])
        })
        .is_err()
    );
    assert_eq!(n, 1);
    n = 0;
    assert!(
        ask(&look, Provider::Ollama, "demo", "hello", |_| {
            n += 1;
            Ok(
                json!({"model":"demo","done":true,"done_reason":"stop","message":{"role":"assistant","content":"bad"}})
                    .to_string()
                    .into_bytes(),
            )
        })
        .is_err()
    );
    assert_eq!(n, 2);
    n = 0;
    assert!(ask(&look,Provider::LmStudio,"demo","List models",|_|{
    n+=1;
    Ok(json!({"model":"demo","choices":[{"finish_reason":"stop","message":{"role":"assistant","content":json!({"action":"list_models","input":{}}).to_string()}}]}).to_string().into_bytes())
 }).is_err());
    assert_eq!(n, 6);
    assert_eq!(cx.catalogue()?.history.len(), 1);
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)?;
    Ok(())
}
