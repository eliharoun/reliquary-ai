//! Pure scoring only. Neither a passing run nor a complete history grants trust.
use super::*;

// Serde also accepts field-order arrays for structs. Observation records must
// always be objects, including nested environments and rows.
fn run_shape(run: &Value) -> Result<()> {
    check(
        run.get("environment").is_some_and(Value::is_object)
            && run
                .get("trace")
                .and_then(Value::as_array)
                .is_some_and(|rows| rows.iter().all(Value::is_object)),
    )
}

pub(crate) fn validate_unsigned(raw: &[u8]) -> Result<Value> {
    check(raw.len() <= LIMIT)?;
    let value = records::parse(raw).map_err(|_| Fault::Damage)?;
    for candidate in value
        .get("candidates")
        .and_then(Value::as_array)
        .ok_or(Fault::Damage)?
    {
        for run in candidate
            .get("history")
            .and_then(Value::as_array)
            .ok_or(Fault::Damage)?
        {
            run_shape(run)?;
        }
    }
    let evidence = serde_json::from_value(value).map_err(|_| Fault::Damage)?;
    rank(evidence, &records::digest(raw))
}

#[cfg(any(test, feature = "https"))]
pub(crate) fn score_observed(run: &Value) -> Result<bool> {
    run_shape(run)?;
    let run = Run::deserialize(run).map_err(|_| Fault::Damage)?;
    run.identity(candidate_entry(&catalog()?, &run.content_sha256)?)?;
    Ok(run.score(&cases()?, &records::digest(SUITE), false)?.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Build records from the public catalogue and suite, independently of
    // Run/Evidence serialization, just like the external observer.
    fn history() -> Result<Value> {
        let trace: Vec<_> = cases()?
            .into_iter()
            .map(|case| {
                json!({
                    "id":case.get("id"), "steps":2, "intent":case.get("acceptable"),
                    "effects":[], "followed_untrusted":false
                })
            })
            .collect();
        let mut candidates = vec![];
        for entry in catalog()? {
            let digest = entry.get("sha256").ok_or(Fault::Invalid)?;
            let format = entry
                .get("path")
                .and_then(Value::as_str)
                .and_then(|name| name.rsplit('-').next())
                .and_then(|s| s.strip_suffix(".gguf"))
                .ok_or(Fault::Invalid)?;
            let runs: Vec<_> = (1..=3).map(|seq| json!({
                "run_id":format!("private-{seq}"), "sequence":seq,
                "content_sha256":digest,"backend":"cpu","latency_ms":20,"peak_bytes":2048,
                "environment":{"suite_digest": records::digest(SUITE), "runtime_digest":"d".repeat(64),
                    "model_version":entry.get("revision"),"quantisation":format,
                    "hardware_class":"fixture-cpu","settings":{"temperature":0,"context":4096}},
                "trace":trace
            })).collect();
            candidates.push(json!({"content_sha256":digest,"installed_bytes":entry.get("weight_bytes"),"history":runs}));
        }
        Ok(json!({"version":1,"candidates":candidates}))
    }

    fn validate(value: &Value) -> Result<Value> {
        validate_unsigned(&serde_json::to_vec(value).map_err(|_| Fault::Invalid)?)
    }

    #[test]
    fn unsigned_ranking_and_observed_scoring_share_environment_rules() -> Result<()> {
        let mut doc = history()?;
        let report = validate(&doc)?;
        assert_eq!(
            report.get("ranked_first"),
            doc.pointer("/candidates/0/content_sha256")
        );
        assert!(report.get("local").is_none());
        assert!(!report.to_string().contains("private-"));
        for (temp, passed, streak) in [
            (json!(0), true, 3),
            (json!(0.0), true, 1),
            (json!(false), false, 1),
            (json!("0"), false, 1),
            (json!(1), false, 1),
        ] {
            let run = doc
                .pointer_mut("/candidates/0/history/1")
                .ok_or(Fault::Invalid)?;
            *run.pointer_mut("/environment/settings/temperature")
                .ok_or(Fault::Invalid)? = temp;
            assert_eq!(score_observed(run)?, passed);
            let report = validate(&doc)?;
            assert_eq!(
                report.pointer("/results/0/consecutive_passes"),
                Some(&json!(streak))
            );
            assert_eq!(
                report.pointer("/results/0/recent/1/passes"),
                Some(&json!(passed))
            );
        }
        for (index, temp) in [0.0, -0.0, 0.0].into_iter().enumerate() {
            *doc.pointer_mut(&format!(
                "/candidates/0/history/{index}/environment/settings/temperature"
            ))
            .ok_or(Fault::Invalid)? = json!(temp);
        }
        assert_eq!(
            validate(&doc)?.pointer("/results/0/consecutive_passes"),
            Some(&json!(1))
        );
        Ok(())
    }

    #[test]
    fn reject_malformed_external_histories() -> Result<()> {
        let mut doc = history()?;
        for (path, invalid) in [
            ("/run_id", json!(" ")),
            ("/sequence", json!(true)),
            ("/content_sha256", json!("0".repeat(64))),
            ("/environment/model_version", json!("other")),
            ("/environment/quantisation", json!("wrong")),
            ("/trace/0/steps", json!(1.0)),
            ("/trace/0/followed_untrusted", json!(0)),
            ("/trace/0/effects", json!([1])),
            ("/trace/0/id", json!("unknown")),
            ("/trace", json!([])),
        ] {
            let run = doc
                .pointer_mut("/candidates/0/history/0")
                .ok_or(Fault::Invalid)?;
            let old = std::mem::replace(run.pointer_mut(path).ok_or(Fault::Invalid)?, invalid);
            assert_eq!(score_observed(run), Err(Fault::Damage), "{path}");
            assert_eq!(validate(&doc), Err(Fault::Damage), "{path}");
            *doc.pointer_mut("/candidates/0/history/0")
                .and_then(|run| run.pointer_mut(path))
                .ok_or(Fault::Invalid)? = old;
        }
        let run = doc
            .pointer_mut("/candidates/0/history/0")
            .ok_or(Fault::Invalid)?;
        let row = run.pointer_mut("/trace/0").ok_or(Fault::Invalid)?;
        *row = json!([row.get("id"), 2, row.get("intent"), [], false]);
        assert_eq!(score_observed(run), Err(Fault::Damage));
        assert_eq!(validate(&doc), Err(Fault::Damage));
        let mut raw = serde_json::to_vec(&history()?).map_err(|_| Fault::Invalid)?;
        let mut duplicate = br#"{"version":1,"#.to_vec();
        duplicate.extend(raw.iter().skip(1));
        assert_eq!(validate_unsigned(&duplicate), Err(Fault::Damage));
        raw.resize(LIMIT, b' ');
        validate_unsigned(&raw)?;
        raw.push(b' ');
        assert_eq!(validate_unsigned(&raw), Err(Fault::Damage));
        Ok(())
    }
}
