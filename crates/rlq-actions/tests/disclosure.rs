#![forbid(unsafe_code)]
#![cfg(all(unix, feature = "https"))]
use rlq_actions::*;
use serde_json::{Value, json};
use std::{cell::Cell, fs};

fn scope(inventory: bool) -> AskScope<'static> {
    AskScope {
        inventory,
        log: false,
        job: None,
        cached_save: None,
        destination: None,
        source: None,
    }
}
fn target() -> ExternalTarget<'static> {
    ExternalTarget {
        client: Client::Codex,
        version: "0.138.0",
        model: "demo",
        recipient: "example.invalid",
        executable_sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    }
}

#[test]
fn review_every_external_payload() -> Result<()> {
    let path = std::env::temp_dir().join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&path).map_err(|_| Fault::Storage)?;
    let root = path.canonicalize().map_err(|_| Fault::Storage)?;
    let context = |offline| Context::new(root.join("home"), root.join("vault"), offline);
    let offline = context(true)?;
    let input = Input::Create {
        name: "Private".into(),
    };
    let plan = offline.plan(input.clone())?;
    offline.apply(&input, &plan, Approval::script(&plan), |_| {})?;
    let cx = context(false)?;
    let reject = |ctx: &Context, t: &ExternalTarget<'_>| {
        ctx.external_ask(
            t,
            scope(false),
            "question",
            |_| panic!("unexpected review"),
            |_, _| panic!("unexpected disclosure"),
        )
        .err()
    };
    assert_eq!(reject(&offline, &target()), Some(Fault::Offline));
    for bad in [
        // A newer registration contract alone cannot grant disclosure rights.
        ExternalTarget {
            client: Client::ClaudeCode,
            version: "2.1.358",
            ..target()
        },
        ExternalTarget {
            version: "other",
            ..target()
        },
        ExternalTarget {
            recipient: "https://other.invalid",
            ..target()
        },
        ExternalTarget {
            recipient: "x.invalid@other.invalid",
            ..target()
        },
        ExternalTarget {
            model: "--prompt",
            ..target()
        },
        ExternalTarget {
            executable_sha256: "abc",
            ..target()
        },
    ] {
        assert_eq!(reject(&cx, &bad), Some(Fault::Restricted));
    }

    let read = br#"{"action":"list_models","input":{}}"#;
    let approvals = Cell::new(0);
    let bytes = Cell::new(0);
    let mut challenges = std::collections::BTreeSet::new();
    let result = cx.external_ask(
        &target(),
        scope(true),
        "List my models.",
        |review| {
            assert_eq!(review.target.recipient, "example.invalid");
            assert_eq!(review.permitted, ["list_models", "list_drives"]);
            assert_eq!(review.turn, approvals.get() + 1);
            assert_eq!(
                review.inspections,
                if review.turn == 1 {
                    &[][..]
                } else {
                    &["list_models"][..]
                }
            );
            assert!(challenges.insert(review.challenge.clone()));
            approvals.set(review.turn);
            bytes.set(review.bytes);
            Ok(review.challenge.clone())
        },
        |t, raw| {
            assert_eq!(t.recipient, "example.invalid");
            assert_eq!(bytes.get(), raw.len());
            let doc: Value = serde_json::from_slice(raw).map_err(|_| Fault::Invalid)?;
            assert_eq!(
                doc.pointer("/context/request"),
                Some(&json!("List my models."))
            );
            assert_eq!(doc.get("temperature"), Some(&json!(0)));
            assert!(!doc.to_string().contains("plan_id") && !doc.to_string().contains("Private"));
            Ok(match approvals.get() {
                1 => read.to_vec(),
                2 => br#"{"action":"apply_plan","input":{}}"#.to_vec(),
                3 => br#"{"answer":"ok"}"#.to_vec(),
                _ => panic!("extra turn"),
            })
        },
    )?;
    assert_eq!(result.pointer("/reply/answer"), Some(&json!("ok")));
    assert_eq!(approvals.get(), 3);
    // Sanitising the request must not turn a vague or changed prompt into
    // an inventory lookup. Both consent and wire schema must reflect this.
    approvals.set(0);
    let withheld = cx.external_ask(
        &target(),
        scope(true),
        "ques\u{2028}tion\u{1b}\u{061c}\u{200f}",
        |review| {
            assert!(review.permitted.is_empty() && review.inspections.is_empty());
            approvals.set(review.turn);
            Ok(review.challenge.clone())
        },
        |_, raw| {
            let doc: Value = serde_json::from_slice(raw).map_err(|_| Fault::Invalid)?;
            assert_eq!(doc.pointer("/context/request"), Some(&json!("question")));
            assert_eq!(doc.pointer("/context/permitted"), Some(&json!([])));
            let choices = doc
                .pointer("/schema/anyOf")
                .and_then(Value::as_array)
                .ok_or(Fault::Invalid)?;
            assert_eq!(choices.len(), 2);
            assert!(
                choices
                    .iter()
                    .all(|v| v.pointer("/properties/action").is_none())
            );
            Ok(read.to_vec())
        },
    );
    assert_eq!(withheld.err(), Some(Fault::Restricted));
    assert_eq!(approvals.get(), 2);
    for (action, input, another_tool) in [
        ("plan_set", json!({"size":"3937GB","uses":"coding"}), false),
        (
            "plan_check",
            json!({"model_id":"rejected-model-placeholder"}),
            false,
        ),
        (
            "plan_remove",
            json!({"model_id":"rejected-model-placeholder"}),
            true,
        ),
    ] {
        approvals.set(0);
        let clarification = cx.external_ask(
            &target(),
            scope(true),
            "Suggest a coding collection for 10GB with 01930fff-aaa0-7000-8000-000000000001",
            |review| {
                assert_eq!(review.turn, approvals.get() + 1);
                if review.turn == 1 {
                    assert!(review.permitted.contains(&action));
                    assert!(review.permitted.contains(&"list_models"));
                } else {
                    assert!(review.permitted.is_empty() && review.inspections.is_empty());
                }
                assert!(challenges.insert(review.challenge.clone()));
                approvals.set(review.turn);
                Ok(review.challenge.clone())
            },
            |_, raw| match approvals.get() {
                1 => Ok(json!({"action":action,"input":input})
                    .to_string()
                    .into_bytes()),
                2 => {
                    let doc: Value = serde_json::from_slice(raw).map_err(|_| Fault::Invalid)?;
                    assert_eq!(
                        doc.pointer("/context/permitted").ok_or(Fault::Invalid)?,
                        &json!([])
                    );
                    assert_eq!(
                        doc.pointer("/context/observations").ok_or(Fault::Invalid)?,
                        &json!([{"error":"INVALID_RESPONSE"}])
                    );
                    for rejected in [
                        "3937GB",
                        "rejected-model-placeholder",
                        "invalid_model_id",
                        "unrequested_capacity",
                    ] {
                        assert!(!doc.to_string().contains(rejected));
                    }
                    let mut fields = doc
                        .pointer("/schema/anyOf")
                        .ok_or(Fault::Invalid)?
                        .as_array()
                        .ok_or(Fault::Invalid)?
                        .iter()
                        .filter_map(|branch| branch.pointer("/required/0")?.as_str())
                        .collect::<Vec<_>>();
                    fields.sort_unstable();
                    assert_eq!(fields, ["answer", "question"]);
                    if another_tool {
                        Ok(read.to_vec())
                    } else {
                        Ok(br#"{"question":"How much space is available?"}"#.to_vec())
                    }
                }
                _ => panic!("unexpected transport"),
            },
        );
        assert_eq!(approvals.get(), 2);
        if another_tool {
            assert_eq!(clarification.err(), Some(Fault::Restricted));
            continue;
        }
        let clarification = clarification?;
        assert_eq!(clarification.get("inspections"), Some(&json!([])));
        assert_eq!(
            clarification
                .pointer("/reply/question")
                .ok_or(Fault::Invalid)?,
            "How much space is available?"
        );
    }
    let mut cancelled = 0;
    let withheld = cx.external_ask(
        &target(),
        scope(true),
        "List my models.",
        |r| {
            if r.inspections.is_empty() {
                Ok(r.challenge.clone())
            } else {
                Err(Fault::Cancelled)
            }
        },
        |_, _| {
            cancelled += 1;
            Ok(read.to_vec())
        },
    );
    assert_eq!(withheld.err(), Some(Fault::Cancelled));
    assert_eq!(cancelled, 1);
    let mut previous = None;
    let mut sent = 0;
    let replay = cx.external_ask(
        &target(),
        scope(true),
        "List my models.",
        |r| Ok(previous.get_or_insert_with(|| r.challenge.clone()).clone()),
        |_, _| {
            sent += 1;
            Ok(read.to_vec())
        },
    );
    assert_eq!(replay.err(), Some(Fault::Cancelled));
    assert_eq!(sent, 1);
    let mut retries = 0;
    let no_read = cx.external_ask(
        &target(),
        scope(false),
        "question",
        |r| {
            assert!(r.permitted.is_empty() && r.inspections.is_empty());
            Ok(r.challenge.clone())
        },
        |_, _| {
            retries += 1;
            Ok(read.to_vec())
        },
    );
    assert_eq!(no_read.err(), Some(Fault::Restricted));
    assert_eq!(retries, 2);
    let mut attempts = 0;
    let failed = cx.external_ask(
        &target(),
        scope(false),
        "question",
        |r| Ok(r.challenge.clone()),
        |_, _| {
            attempts += 1;
            Err(Fault::Invalid)
        },
    );
    assert_eq!(failed.err(), Some(Fault::Invalid));
    assert_eq!(attempts, 1);
    let limited = cx.external_ask(
        &ExternalTarget {
            client: Client::ClaudeCode,
            version: "2.1.153",
            ..target()
        },
        scope(true),
        "List my models.",
        |r| Ok(r.challenge.clone()),
        |_, _| Ok(read.to_vec()),
    )?;
    assert_eq!(limited.get("step_limit"), Some(&json!(true)));
    assert_eq!(limited.get("turns"), Some(&json!(6)));
    assert_eq!(
        limited.pointer("/summary/completed_inspections"),
        Some(&json!(6))
    );
    assert_eq!(
        limited.pointer("/summary/unresolved"),
        Some(&json!(["no_final_reply"]))
    );
    assert_eq!(limited.get("next"), Some(&json!(["rlq --offline list"])));
    assert!(result.get("summary").is_none());
    assert!(cx.list()?.is_empty());
    let replaced = cx.external_ask(
        &target(),
        scope(false),
        "question",
        |r| {
            fs::rename(root.join("home"), root.join("original")).map_err(|_| Fault::Storage)?;
            Ok(r.challenge.clone())
        },
        |_, _| panic!("sent after profile detachment"),
    );
    assert!(replaced.is_err());
    fs::rename(root.join("original"), root.join("home")).map_err(|_| Fault::Storage)?;
    let changed = cx.external_ask(
        &target(),
        scope(false),
        "question",
        |r| {
            let local = rlq_vault::fsx::Directory::absolute(&root.join("home"))?;
            let vault = rlq_vault::layout::Vault::open(rlq_vault::fsx::Directory::absolute(
                &root.join("vault"),
            )?)?;
            drop(vault.writer(local.local_id(false)?)?);
            Ok(r.challenge.clone())
        },
        |_, _| panic!("sent after writer activity"),
    );
    assert_eq!(changed.err(), Some(Fault::Changed));
    let detached = cx.external_ask(
        &target(),
        scope(false),
        "question",
        |r| {
            fs::rename(root.join("vault"), root.join("away")).map_err(|_| Fault::Storage)?;
            Ok(r.challenge.clone())
        },
        |_, _| panic!("sent after detachment"),
    );
    assert!(detached.is_err());
    fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}
