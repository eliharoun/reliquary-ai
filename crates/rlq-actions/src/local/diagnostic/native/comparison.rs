//! Separate native decisions for execution, viewing a result, and saving.
//! The viewer receives only the already-redacted judging view in blind mode.
use super::*;
use serde_json::Value;

#[derive(serde::Serialize)]
struct Envelope<'a, T> {
    challenge: &'a str,
    labels_sha256: String,
    plan: &'a T,
}

fn frame(challenge: &str, plan: &impl serde::Serialize) -> Result<Vec<u8>> {
    let labels = include_bytes!("../../../../../../locales/en/comparison.json");
    serde_json::to_vec(&Envelope {
        challenge,
        labels_sha256: records::digest(labels),
        plan,
    })
    .map_err(|_| Fault::Invalid)
}

fn nonce() -> Result<String> {
    Ok(DiagnosticKey::generate()
        .map_err(|_| Fault::Restricted)?
        .fingerprint())
}

// Strict object parsing rejects duplicate fields, arrays and missing keys.
// No reply may both lock a ranking and grant a write or execution.
fn reply(bytes: &[u8], challenge: &str, hash: &str) -> Result<Value> {
    let line = bytes
        .strip_suffix(b"\n")
        .filter(|s| s.len() < 512 && !s.iter().any(u8::is_ascii_control))
        .ok_or(Fault::Invalid)?;
    let object = crate::strict_object(line)?;
    if object.as_object().is_none_or(|obj| obj.len() != 3)
        || object.get("challenge").and_then(Value::as_str) != Some(challenge)
        || object.get("plan_hash").and_then(Value::as_str) != Some(hash)
    {
        return Err(Fault::Changed);
    }
    Ok(object)
}

#[derive(Clone, Copy)]
enum Effect {
    Execute,
    Judge,
    Save,
}
impl Effect {
    fn approval(self, bytes: &[u8], challenge: &str, hash: &str) -> Result<()> {
        let key = match self {
            Self::Execute => "execute",
            Self::Judge => "judge",
            Self::Save => "save",
        };
        if reply(bytes, challenge, hash)?
            .get(key)
            .and_then(Value::as_bool)
            != Some(true)
        {
            return Err(Fault::Changed);
        }
        Ok(())
    }
}

fn review(plan: &Value, effect: Effect, live: &dyn Fn() -> bool) -> Result<bool> {
    let started = Instant::now();
    let hash = plan
        .get("plan_hash")
        .and_then(Value::as_str)
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
        .ok_or(Fault::Invalid)?;
    let created = plan
        .get("created_at")
        .and_then(Value::as_i64)
        .ok_or(Fault::Invalid)?;
    let end = plan
        .get("expires_at")
        .and_then(Value::as_i64)
        .ok_or(Fault::Invalid)?;
    if end.checked_sub(created) != Some(LIFETIME) {
        return Err(Fault::Invalid);
    }
    let start = Timestamp::now().as_second();
    if !(created..end).contains(&start) {
        return Err(Fault::Expired);
    }
    let challenge = nonce()?;
    let argument = match effect {
        Effect::Execute => "--comparison-consent",
        Effect::Judge => "--comparison-judge",
        Effect::Save => "--comparison-save",
    };
    sheet(
        argument,
        frame(&challenge, plan)?,
        live,
        || {
            started.elapsed() >= Duration::from_secs((end - start) as u64)
                || !(start..end).contains(&Timestamp::now().as_second())
        },
        |bytes| effect.approval(bytes, &challenge, hash),
    )
}

pub(in crate::local) fn ask_comparison(plan: &Value, live: &dyn Fn() -> bool) -> Result<bool> {
    review(plan, Effect::Execute, live)
}

pub(in crate::local) fn ask_comparison_judge(
    plan: &Value,
    live: &dyn Fn() -> bool,
) -> Result<bool> {
    review(plan, Effect::Judge, live)
}
pub(in crate::local) fn ask_comparison_save(plan: &Value, live: &dyn Fn() -> bool) -> Result<bool> {
    review(plan, Effect::Save, live)
}

fn ranking(
    bytes: &[u8],
    challenge: &str,
    hash: &str,
    blind: bool,
    count: usize,
) -> Result<Vec<usize>> {
    let doc = reply(bytes, challenge, hash)?;
    let slots = doc
        .get("ranking")
        .and_then(Value::as_array)
        .ok_or(Fault::Invalid)?;
    if slots.is_empty() {
        return Ok(Vec::new());
    }
    if !blind || slots.len() != count {
        return Err(Fault::Invalid);
    }
    let mut order = Vec::with_capacity(count);
    for value in slots {
        let slot = value
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=count).contains(n) && !order.contains(n))
            .ok_or(Fault::Invalid)?;
        order.push(slot);
    }
    Ok(order)
}

#[derive(serde::Serialize)]
struct View<'a> {
    blind: bool,
    report: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    judge_unavailable: Option<bool>,
}
#[derive(serde::Serialize)]
struct Plan<'a> {
    plan_hash: String,
    #[serde(flatten)]
    view: View<'a>,
}
impl<'a> Plan<'a> {
    fn new(report: &'a Value, blind: bool, unavailable: bool) -> Result<Self> {
        if unavailable && report.get("ai_judging").is_some() {
            return Err(Fault::Invalid);
        }
        let view = View {
            blind,
            report,
            judge_unavailable: unavailable.then_some(true),
        };
        Ok(Self {
            plan_hash: digest(&view)?,
            view,
        })
    }
}

pub(in crate::local) fn view_comparison(
    report: &Value,
    blind: bool,
    unavailable: bool,
    live: &dyn Fn() -> bool,
) -> Result<Option<Vec<usize>>> {
    let started = Instant::now();
    let models = report
        .get("models")
        .and_then(Value::as_array)
        .ok_or(Fault::Invalid)?;
    if !(2..=8).contains(&models.len())
        || models.iter().enumerate().any(|(i, model)| {
            model.get("slot").and_then(Value::as_u64) != Some(i as u64 + 1)
                || (blind
                    && model
                        .as_object()
                        .is_none_or(|row| row.len() != 2 || !row.contains_key("tasks")))
        })
    {
        return Err(Fault::Invalid);
    }
    let challenge = nonce()?;
    let plan = Plan::new(report, blind, unavailable)?;
    let mut choice = None;
    let accepted = sheet(
        "--comparison-results",
        frame(&challenge, &plan)?,
        live,
        || started.elapsed() >= Duration::from_secs(LIFETIME as u64),
        |bytes| {
            choice = Some(ranking(
                bytes,
                &challenge,
                &plan.plan_hash,
                blind,
                models.len(),
            )?);
            Ok(())
        },
    )?;
    if accepted && choice.is_none() {
        return Err(Fault::Invalid);
    }
    Ok(choice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn consent_and_save_require_separate_live_decisions() -> Result<()> {
        let challenge = "a".repeat(64);
        let hash = "b".repeat(64);
        for (effect, other, field) in [
            (Effect::Execute, Effect::Save, "execute"),
            (Effect::Save, Effect::Execute, "save"),
            (Effect::Judge, Effect::Execute, "judge"),
            (Effect::Judge, Effect::Save, "judge"),
            (Effect::Save, Effect::Judge, "save"),
            (Effect::Execute, Effect::Judge, "execute"),
        ] {
            let line = format!(
                "{}\n",
                json!({"challenge":challenge,"plan_hash":hash,(field):true})
            );
            effect.approval(line.as_bytes(), &challenge, &hash)?;
            assert!(other.approval(line.as_bytes(), &challenge, &hash).is_err());
            assert!(ranking(line.as_bytes(), &challenge, &hash, true, 2).is_err());
            for bad in [
                line.replace(&challenge, &hash),
                line.replace(&hash, &challenge),
                line.replace("true", "false"),
                line.replace("true", "1"),
                line.replace("true", &format!("true,\"{field}\":true")),
                line.replace("true", r#"true,"ranking":[]"#),
                line.replace("true", r#"true,"path":"other""#),
                line.repeat(2),
                line.replace('\n', "\r\n"),
                line.trim_end().to_string(),
                format!("{}{line}", " ".repeat(512)),
            ] {
                assert!(effect.approval(bad.as_bytes(), &challenge, &hash).is_err());
            }
        }
        let stale = json!({"created_at":0,"expires_at":LIFETIME,"plan_hash":hash});
        assert_eq!(ask_comparison(&stale, &|| true), Err(Fault::Expired));
        assert_eq!(ask_comparison_judge(&stale, &|| true), Err(Fault::Expired));
        assert_eq!(ask_comparison_save(&stale, &|| true), Err(Fault::Expired));
        let invalid = json!({"created_at":i64::MIN,"expires_at":i64::MAX,"plan_hash":hash});
        assert_eq!(ask_comparison(&invalid, &|| true), Err(Fault::Invalid));
        Ok(())
    }

    #[test]
    fn results_bind_the_exact_view_and_only_accept_a_full_blind_ranking() -> Result<()> {
        let challenge = "a".repeat(64);
        let report = json!({"models":[{"slot":1,"tasks":[]},{"slot":2,"tasks":[]}],
            "name":"inert\ncomparison"});
        let plan = Plan::new(&report, true, false)?;
        let hash = &plan.plan_hash;
        assert_ne!(Plan::new(&report, true, true)?.plan_hash, *hash);
        let line = frame(&challenge, &plan)?;
        assert!(!line.contains(&b'\n'));
        let value = records::parse(&line).map_err(|_| Fault::Invalid)?;
        assert_eq!(
            value.get("plan"),
            Some(&json!({"plan_hash":hash,"blind":true,"report":report}))
        );
        assert_ne!(Plan::new(&report, false, false)?.plan_hash, *hash);
        assert_ne!(
            Plan::new(&json!({"name":"changed"}), true, false)?.plan_hash,
            *hash
        );
        let choice = |v: Value| {
            format!(
                "{}\n",
                json!({"challenge":challenge,"plan_hash":hash,"ranking":v})
            )
            .into_bytes()
        };
        let valid = choice(json!([2, 1]));
        assert_eq!(ranking(&valid, &challenge, hash, true, 2)?, vec![2, 1]);
        assert!(ranking(&valid, &challenge, hash, false, 2).is_err());
        assert!(ranking(&valid, hash, &challenge, true, 2).is_err());
        assert!(Effect::Save.approval(&valid, &challenge, hash).is_err());
        for blind in [true, false] {
            assert!(ranking(&choice(json!([])), &challenge, hash, blind, 2)?.is_empty());
        }
        for bad in [
            json!([1]),
            json!([1, 2, 3]),
            json!([0, 1]),
            json!([1, 1]),
            json!([2, 3]),
            json!([1, -1]),
            json!([1.0, 2]),
            json!([1, "2"]),
            json!([true, 2]),
            Value::Null,
        ] {
            assert!(ranking(&choice(bad), &challenge, hash, true, 2).is_err());
        }
        Ok(())
    }

    #[test]
    fn stalled_report_pipe_cancels_before_child_exit()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        const CHILD: &str = "RLQ_COMPARISON_STALLED_SHEET";
        if std::env::var_os(CHILD).is_some() {
            std::thread::sleep(Duration::from_secs(10));
            return Ok(());
        }
        let test = concat!(
            "local::diagnostic::native::comparison::tests::",
            "stalled_report_pipe_cancels_before_child_exit"
        );
        let mut child = Command::new(std::env::current_exe()?)
            .args(["--exact", test])
            .env_clear()
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let mut writer = child.stdin.take().ok_or("missing stdin")?;
        let report = vec![b'x'; 4 << 20];
        let started = Instant::now();
        let check = || {
            if started.elapsed() >= Duration::from_millis(100) {
                Err(Fault::Cancelled)
            } else {
                Ok(())
            }
        };
        let result = write_sheet(&mut child, &mut writer, &report, &check);
        drop(writer);
        let _ = child.kill();
        child.wait()?;
        assert_eq!(result, Err(Fault::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(5));
        Ok(())
    }
}
