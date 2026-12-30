//! Ollama generation hints. Never accept a grammar from provider text or
//! splice arbitrary schemas into a generation request. Host checks still
//! decide whether an inspection is authorised and the arguments are valid.
use super::*;

// Generate canonical planner terms only. Never interpolate a user or tool
// value into a grammar. The host planner still resolves aliases and validates
// capacity independently for every request.
const GOALS: &str = "coding|small-laptop|translation|vision|writing";

// A single, explicit "for X,Y" list can narrow the planner grammar.
// Emit only constants from the closed catalogue, never request bytes.
pub(super) fn explicit_uses(request: &str) -> Option<String> {
    let text = request.to_ascii_lowercase();
    let (prefix, tail) = text.split_once(" for ")?;
    if tail.contains(" for ") || !text.is_ascii() {
        return None;
    }
    let clause = tail.split_once("? ").map_or(tail, |(q, _)| q);
    let list = clause.split_once(" in ").map_or(clause, |(list, _)| list);
    let list = list.trim_end_matches(['.', '?', '!']);
    let mut selected = Vec::new();
    for item in list.split(',') {
        let canonical = GOALS.split('|').find(|g| *g == item.trim())?;
        if selected.contains(&canonical) {
            return None;
        }
        selected.push(canonical);
    }
    let terms = text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_');
    let mut count = 0;
    for word in terms {
        if matches!(
            word,
            "not" | "no" | "except" | "exclude" | "without" | "or" | "avoid"
        ) {
            return None;
        }
        count += usize::from(GOALS.split('|').any(|g| g == word));
    }
    (!prefix.is_empty() && count == selected.len()).then(|| selected.join(","))
}

#[test]
fn only_unambiguous_catalogue_lists_narrow_the_grammar() {
    assert_eq!(
        explicit_uses("Estimate for Vision, coding in 20 GB").as_deref(),
        Some("vision,coding")
    );
    assert_eq!(
        explicit_uses("Use 20 GB for small-laptop.").as_deref(),
        Some("small-laptop")
    );
    for request in [
        "Not for writing",
        "Use 20 GB for coding or vision",
        "For coding",
        "Use for coding,coding",
        "Use for coding,unknown",
        "Use for coding,",
        "Use for writing in vision",
        "Use for coding for writing",
        "Use for coding.*",
    ] {
        assert_eq!(explicit_uses(request), None);
    }
}

// Select fixed guidance only. This never supplies arguments or grants,
// and the host still validates the returned budget against the request.
pub(super) fn collection_hint(request: &str) -> bool {
    let text = request.to_ascii_lowercase();
    let mut terms = text.split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_');
    if !terms.any(|term| GOALS.split('|').any(|goal| goal == term)) {
        return false;
    }
    text.split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse::<u32>().ok())
        .filter(|n| (1..=4096).contains(n))
        .any(|n| {
            requested_capacity(&text, &format!("{n}GB"))
                || (n <= 4 && requested_capacity(&text, &format!("{}GB", n * 1000)))
        })
}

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
                "size":{"type":"string","pattern":"^([1-9][0-9]{0,2}|[1-3][0-9]{3}|40[0-8][0-9]|409[0-6])GB$"},
                "uses":{"type":"string","pattern":format!("^({GOALS})(,({GOALS})){{0,4}}$")}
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

#[test]
fn collection_hints_match_embedded_planner() -> Result<()> {
    let schema = choice("plan_set", &json!({"input":{"pattern":"untrusted"}}))?;
    let properties = schema
        .pointer("/properties/input/properties")
        .ok_or(Fault::Invalid)?;
    assert_eq!(
        properties.pointer("/size/pattern"),
        Some(&json!(
            "^([1-9][0-9]{0,2}|[1-3][0-9]{3}|40[0-8][0-9]|409[0-6])GB$"
        ))
    );
    let catalogue = toml::from_str::<toml::Value>(include_str!("../../../../data/models.toml"))
        .map_err(|_| Fault::Invalid)?;
    let mut goals = catalogue
        .get("uses")
        .and_then(toml::Value::as_table)
        .ok_or(Fault::Invalid)?
        .keys()
        .collect::<Vec<_>>();
    goals.sort();
    let alternatives = goals
        .iter()
        .map(|s| s.as_str())
        .collect::<Vec<_>>()
        .join("|");
    let count = goals.len().checked_sub(1).ok_or(Fault::Invalid)?;
    let pattern = format!("^({alternatives})(,({alternatives})){{0,{count}}}$");
    assert_eq!(properties.pointer("/uses/pattern"), Some(&json!(pattern)));
    Ok(())
}

#[test]
fn estimates_need_an_explicit_capacity() {
    for request in [
        "64GB",
        "Use 64 GB.",
        "Plan for (64 gb)",
        "I have 64 gigabytes!",
    ] {
        assert!(requested_capacity(request, "64GB"));
    }
    for request in [
        "Pick a collection",
        "64",
        "164GB",
        "1.64 GB",
        "x64GB",
        "-64GB",
        "64GiB",
        "64GBps",
        "64 GB_extra",
        "64 TB",
        "0064GB",
        "64.0GB",
        "1,064GB",
    ] {
        assert!(!requested_capacity(request, "64GB"), "{request}");
    }
    assert!(requested_capacity("Use 2 TB", "2000GB"));
    assert!(!requested_capacity("Use 2 TB", "2048GB"));
    assert!(!requested_capacity("Use 6000 GB", "6000GB"));
    assert!(!requested_capacity("Use 64 GB", "064GB"));
    assert!(!requested_capacity("Use 64 GB", "64"));
    assert!(!requested_capacity("Use 0 GB", "0GB"));
}

/// The tool reads vault coverage. A generated capacity, a size example in
/// the system prompt or a number in untrusted metadata cannot justify it.
pub(super) fn requested_capacity(request: &str, proposed: &str) -> bool {
    let Some(gb) = proposed
        .strip_suffix("GB")
        .and_then(|v| v.parse::<u32>().ok())
    else {
        return false;
    };
    if !(1..=4096).contains(&gb) || proposed != format!("{gb}GB") {
        return false;
    }
    let request = request.to_ascii_lowercase();
    let matches = |amount: u32, units: &[&str]| {
        request
            .match_indices(&amount.to_string())
            .any(|(start, number)| {
                let (prefix, rest) = request.split_at(start);
                if !prefix.is_empty()
                    && !prefix.ends_with(char::is_whitespace)
                    && !prefix.ends_with(['(', '[', ':', '='])
                {
                    return false;
                }
                let Some(tail) = rest.strip_prefix(number).map(str::trim_start) else {
                    return false;
                };
                units.iter().any(|unit| {
                    tail.strip_prefix(unit).is_some_and(|suffix| {
                        suffix.is_empty()
                            || suffix.starts_with(char::is_whitespace)
                            || suffix.starts_with([',', '.', '?', '!', ')', ']', ';', ':'])
                    })
                })
            })
    };
    matches(gb, &["gb", "gigabyte", "gigabytes"])
        || (gb.is_multiple_of(1000) && matches(gb / 1000, &["tb", "terabyte", "terabytes"]))
}
