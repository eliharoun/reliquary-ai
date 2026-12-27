//! Render a new preview command. Never evaluate command text in the application.
use super::*;

fn quote(value: &str) -> Option<String> {
    (safe(value) == value).then(|| format!("'{}'", value.replace('\'', "'\\''")))
}

fn command(cx: &Context, plan: &Plan) -> Option<String> {
    let (input, check) = cx.interrupted_input(plan).ok()?;
    let mut args = vec![
        "rlq save --dry-run --resume-check".to_string(),
        quote(&check)?,
    ];
    let mut flag = |option: &str, value: &str| -> Option<()> {
        args.push(option.to_owned());
        args.push(quote(value)?);
        Some(())
    };
    let (source, limit, between) = match input {
        Input::Hub {
            repo,
            revision,
            name,
            variant,
            include,
            exclude,
            use_hf_token,
            cached_token,
            limit,
            between,
            ..
        } => {
            flag("--revision", &revision)?;
            flag("--name", &name)?;
            if let Some(v) = variant {
                flag("--variant", &v)?
            }
            for value in include {
                flag("--include", &value)?
            }
            for value in exclude {
                flag("--exclude", &value)?
            }
            if use_hf_token {
                args.push("--use-hf-token".into())
            }
            if cached_token {
                args.push("--allow-hf-token-file".into())
            }
            (quote(&repo)?, limit, between)
        }
        Input::Web {
            name,
            sha256,
            alternative,
            limit,
            between,
            ..
        } => {
            flag("--name", &name)?;
            if let Some(hash) = sha256 {
                flag("--sha256", &hash)?
            }
            if let Some(a) = alternative {
                flag("--alternative-for", &a.repo)?;
                flag("--revision", &a.revision)?;
                flag("--include", &a.path)?;
            }
            (r#""$RELIQUARY_SOURCE""#.to_string(), limit, between)
        }
        _ => return None,
    };
    for (key, value) in [("--limit", limit), ("--between", between)] {
        if let Some(s) = value {
            args.push(key.to_string());
            args.push(quote(&s)?)
        }
    }
    args.push("--".to_string());
    args.push(source);
    Some(args.join(" "))
}

pub(super) fn stopped(cx: &Context, plan: &Plan, fault: Fault) -> (u8, Value) {
    let Some(next) = command(cx, plan) else {
        return error(plan.input.id(), fault);
    };
    let (status, code) = fault.status();
    let message = t(match fault {
        Fault::Cancelled => "download-cancelled",
        Fault::InsufficientSpace => "download-capacity",
        Fault::Paused => "paused",
        other => return error(plan.input.id(), other),
    });
    let advice = t(if matches!(plan.input, Input::Web { .. }) {
        "retry-direct"
    } else {
        "retry-pinned"
    });
    (
        status,
        json!({"schema":1,"action":plan.input.id(),"ok":false,"error":{
        "code":code,"message":message,"safe":advice,"next":[next],"operation_id":plan.plan_id
    },"warnings":[]}),
    )
}

#[test]
fn quote_filter_patterns() {
    assert_eq!(quote("a'b*").as_deref(), Some(r#"'a'\''b*'"#));
    assert_eq!(quote("x\ncommand"), None);
}
