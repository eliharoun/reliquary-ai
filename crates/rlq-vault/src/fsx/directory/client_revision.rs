//! The adapter authenticates the program, vault and parsed configuration.
//! Independently constrain the byte edit before replacing an existing file.
use super::*;

impl Directory {
    pub fn revise_client_config(
        &self,
        config: ClientConfig,
        profile: &std::path::Path,
        expected: &(String, Stamp),
        text: &str,
        authorize: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let prior = expected.0.as_str();
        ensure(prior.len() <= 1 << 20 && text.len() <= 1 << 20)?;
        match config {
            ClientConfig::Codex => codex(prior, text)?,
            ClientConfig::Claude => claude(prior, text)?,
        }
        self.write_client_config(config, profile, Some(expected), text, authorize)
    }
}

// A generated argument list is a single line. The only permission change
// allowed is inserting or removing one final --allow-inventory argument.
fn toggle(args: &str, separator: &str) -> Result<String> {
    let base = args.strip_suffix(']').ok_or(INVALID)?;
    let option = format!(r#"{separator}"--allow-inventory""#);
    let plain = base.strip_suffix(&option).unwrap_or(base);
    ensure(plain.ends_with(&format!(r#""--level"{separator}"look""#)))?;
    if plain == base {
        Ok(format!("{plain}{option}]"))
    } else {
        Ok(format!("{plain}]"))
    }
}

fn codex(prior: &str, text: &str) -> Result<()> {
    const TABLE: &str = "\n[mcp_servers.reliquary]\n";
    let (before, fragment) = prior.rsplit_once(TABLE).ok_or(INVALID)?;
    let (first, rest) = fragment.split_once('\n').ok_or(INVALID)?;
    let second = rest.strip_suffix('\n').ok_or(INVALID)?;
    ensure(!second.contains('\n'))?;
    let (args, command) = if first.starts_with("args = ") {
        (first, second)
    } else {
        (second, first)
    };
    ensure(command.starts_with("command = ") && args.starts_with(r#"args = ["mcp", "--vault", "#))?;
    let toggled = toggle(args, ", ")?;
    let middle = text.strip_prefix(before).ok_or(INVALID)?;
    if middle.is_empty() {
        return Ok(());
    }
    let revised = if first == args {
        format!("{TABLE}{toggled}\n{command}\n")
    } else {
        format!("{TABLE}{command}\n{toggled}\n")
    };
    ensure(middle == revised)
}

fn claude(prior: &str, text: &str) -> Result<()> {
    let mut document = crate::records::parse(prior.as_bytes()).map_err(|_| INVALID)?;
    let servers = document
        .get_mut("mcpServers")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or(INVALID)?;
    let mut entry = servers.remove("reliquary").ok_or(INVALID)?;
    let member = format!(r#""reliquary":{entry}"#);
    let comma = if servers.is_empty() { "" } else { "," };
    ensure(
        entry.get("type").and_then(serde_json::Value::as_str) == Some("stdio")
            && entry
                .get("command")
                .is_some_and(serde_json::Value::is_string)
            && entry
                .get("env")
                .and_then(serde_json::Value::as_object)
                .is_some_and(|e| e.is_empty())
            && entry.as_object().is_some_and(|obj| obj.len() == 4),
    )?;
    let args = entry.get_mut("args").ok_or(INVALID)?;
    let current = args.to_string();
    ensure(current.starts_with(r#"["mcp","--vault","#))?;
    *args = serde_json::from_str(&toggle(&current, ",")?).map_err(|_| INVALID)?;
    let revised = format!(r#""reliquary":{entry}"#);
    let (head, tail) = prior.split_once(&member).ok_or(INVALID)?;
    let middle = text.strip_prefix(head).ok_or(INVALID)?;
    if middle != tail.strip_prefix(comma).ok_or(INVALID)? {
        ensure(middle.strip_prefix(&revised) == Some(tail))?;
        servers.insert("reliquary".into(), entry);
    }
    ensure(crate::records::parse(text.as_bytes()).map_err(|_| INVALID)? == document)
}

#[test]
fn revise_only_the_generated_registration() -> Result<()> {
    let args = r#"["mcp", "--vault", "/Paul's 权重 & spaces", "--level", "look"]"#;
    let codex_entry = format!("\n[mcp_servers.reliquary]\nargs = {args}\ncommand = \"/rlq\"\n");
    let codex_on = codex_entry.replace(r#""look"]"#, r#""look", "--allow-inventory"]"#);
    codex(&codex_entry, &codex_on)?;
    codex(&codex_on, &codex_entry)?;
    codex(&codex_on, "")?;
    let prior = format!("# keep{codex_entry}");
    let trailing = "# unrelated\n";
    assert!(codex(&format!("{prior}{trailing}"), &format!("# keep{trailing}")).is_err());
    for bad in [
        "",
        "# kee",
        &prior,
        &prior.replace("look", "full"),
        &prior.replace("/rlq", "/other"),
    ] {
        assert!(codex(&prior, bad).is_err());
    }

    let registration = serde_json::json!({
        "command":"/rlq", "args":["mcp", "--vault", "/vault", "--level", "look"],
        "env":{}, "type":"stdio"
    });
    for other in ["", " \"other\":{}"] {
        let comma = if other.is_empty() { "" } else { "," };
        let original = format!(r#"{{"keep":1.00,"mcpServers":{{{other}}}}}"#);
        let current = original.replace(
            r#""mcpServers":{"#,
            &format!(r#""mcpServers":{{"reliquary":{registration}{comma}"#),
        );
        let enabled = current.replace(r#""look"]"#, r#""look","--allow-inventory"]"#);
        claude(&current, &enabled)?;
        claude(&enabled, &current)?;
        claude(&enabled, &original)?;
        assert!(claude(&current, &original.replace("1.00", "1")).is_err());
        assert!(claude(&current, &enabled.replace("/rlq", "/other")).is_err());
        assert!(claude(&current, "{}").is_err());
    }
    Ok(())
}

#[test]
fn revise_rechecks_the_private_record_and_retains_an_empty_file() -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let path = std::env::temp_dir()
        .canonicalize()?
        .join(super::super::temporary()?);
    std::fs::DirBuilder::new().mode(0o700).create(&path)?;
    let dir = Directory::absolute(&path)?;
    let config = ClientConfig::Codex;
    let file = path.join(config.name());
    let entry = "\n[mcp_servers.reliquary]\nargs = [\"mcp\", \"--vault\", \"/vault\", \"--level\", \"look\"]\ncommand = \"/rlq\"\n";
    dir.put_new(config.name(), entry.as_bytes())?;
    let current = dir.client_config(config)?.ok_or(INVALID)?;
    assert!(
        dir.revise_client_config(config, &path, &current, "", || Err(INVALID))
            .is_err()
    );
    assert_eq!(dir.client_config(config)?.as_ref(), Some(&current));
    let replace = || {
        std::fs::rename(&file, path.join("held"))?;
        dir.put_new(config.name(), entry.as_bytes())
    };
    assert!(
        dir.revise_client_config(config, &path, &current, "", replace)
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(&file)?, entry);
    let latest = dir.client_config(config)?.ok_or(INVALID)?;
    assert_ne!(latest.1, current.1);
    dir.revise_client_config(config, &path, &latest, "", || Ok(()))?;
    assert_eq!(dir.client_config(config)?.ok_or(INVALID)?.0, "");
    std::fs::remove_file(file)?;
    std::fs::remove_file(path.join("held"))?;
    std::fs::remove_dir(path)?;
    Ok(())
}
