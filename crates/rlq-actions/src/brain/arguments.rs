//! Ollama generation hints. Never accept a grammar from provider text or
//! splice arbitrary schemas into a generation request. Host checks still
//! decide whether an inspection is authorised and the arguments are valid.
use super::*;

pub(super) fn choice(name: &str, tool: &Value) -> Result<Value> {
    let string = json!({"type":"string"});
    let (required, properties) = match name {
        "list_models" | "list_drives" | "plan_add" | "get_log" => (json!([]), json!({})),
        "plan_check" | "plan_remove" | "plan_shrink" | "plan_copy" => {
            (json!(["model_id"]), json!({"model_id":string}))
        }
        "check_fit" => (
            json!(["model_id", "on"]),
            json!({
                "model_id":string,"on":string,"context":{"type":"integer","minimum":1}
            }),
        ),
        "plan_set" => (
            json!(["size", "uses"]),
            json!({
                "size":{"type":"string","pattern":"^[1-9][0-9]{0,3}GB$"},"uses":string
            }),
        ),
        "get_job" => (
            json!(["job"]),
            json!({"job":{"type":"string","const":"current"}}),
        ),
        "plan_save" => {
            let repo = cached_repo(tool)?;
            (
                json!(["repo"]),
                json!({"repo":{"type":"string","const":repo},
                                   "variant":{"type":"string","const":"original"}}),
            )
        }
        _ => return Err(Fault::Invalid),
    };
    Ok(
        json!({"type":"object","additionalProperties":false,"required":["action","input"],
        "properties":{"action":{"type":"string","const":name},
                      "input":{"type":"object","additionalProperties":false,
                               "properties":properties,"required":required}}}),
    )
}

#[cfg(feature = "https")]
fn cached_repo(tool: &Value) -> Result<&str> {
    tool.pointer("/input/properties/repo/const")
        .and_then(Value::as_str)
        .filter(|repo| rlq_source::hub::valid_repo(repo))
        .ok_or(Fault::Invalid)
}

#[cfg(not(feature = "https"))]
fn cached_repo(_: &Value) -> Result<&str> {
    Err(Fault::Invalid)
}

#[test]
fn closed_argument_shapes_ignore_untrusted_schema_fields() -> Result<()> {
    let injected = json!({"input":{"type":"string","$ref":"invalid"}});
    for (names, keys) in [
        (
            &["list_models", "list_drives", "plan_add", "get_log"][..],
            vec![],
        ),
        (
            &["plan_check", "plan_remove", "plan_shrink", "plan_copy"],
            vec!["model_id"],
        ),
        (&["plan_set"], vec!["size", "uses"]),
        (&["check_fit"], vec!["model_id", "on"]),
        (&["get_job"], vec!["job"]),
    ] {
        for name in names {
            let schema = choice(name, &injected)?;
            assert_eq!(
                schema.pointer("/properties/action/const"),
                Some(&json!(name))
            );
            let input = schema.pointer("/properties/input").ok_or(Fault::Invalid)?;
            assert_eq!(input.get("required"), Some(&json!(keys)));
            assert_eq!(input.get("additionalProperties"), Some(&json!(false)));
            assert!(!input.to_string().contains("$ref"));
        }
    }
    assert!(choice("apply_plan", &injected).is_err());
    assert!(choice("plan_save", &injected).is_err());
    assert!(
        choice(
            "plan_save",
            &json!({"input":{"properties":{"repo":{"const":"../private"}}}})
        )
        .is_err()
    );
    #[cfg(feature = "https")]
    {
        let cached = choice(
            "plan_save",
            &json!({"input":{"properties":{"repo":{"const":"maker/demo"}}}}),
        )?;
        assert_eq!(
            cached.pointer("/properties/input/properties/repo/const"),
            Some(&json!("maker/demo"))
        );
    }
    Ok(())
}
