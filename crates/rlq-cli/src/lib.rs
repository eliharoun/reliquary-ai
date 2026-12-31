#![forbid(unsafe_code)]
#[cfg(all(unix, feature = "mcp"))]
mod mcp;
mod presentation;
use clap::{Parser, Subcommand};
use rlq_actions::*;
use serde_json::{Value, json};
#[cfg(any(unix, windows))]
use std::io::IsTerminal;
#[cfg(unix)]
use std::io::Read;
use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

#[derive(Parser, Default)]
#[command(disable_help_flag = true, disable_help_subcommand = true)]
struct Options {
    #[arg(long, global = true, requires = "kit_key")]
    kit: Option<PathBuf>,
    #[arg(long, global = true, requires = "kit")]
    kit_key: Option<String>,
    #[arg(long, global = true)]
    json: bool,
    #[arg(long, global = true)]
    plain: bool,
    #[arg(long, global = true)]
    details: bool,
    #[arg(long, global = true)]
    offline: bool,
    #[arg(long, global = true)]
    vault: Option<PathBuf>,
    #[arg(long, global = true, conflicts_with = "dry_run")]
    yes: bool,
    #[arg(long, global = true, conflicts_with = "dry_run")]
    permanently: bool,
    #[arg(long, global = true, requires = "permanently")]
    confirm_id: Option<String>,
    #[arg(long, global = true)]
    dry_run: bool,
    #[arg(long, requires = "yes")]
    apply_plan: Option<String>,
    #[arg(short, long, global = true)]
    help: bool,
    #[arg(long)]
    version: bool,
    #[command(subcommand)]
    command: Option<Cmd>,
}
#[derive(Subcommand)]
enum PackCommand {
    Export {
        file: String,
    },
    Save {
        file: String,
        #[arg(long)]
        index: Option<usize>,
    },
}
#[cfg(unix)]
#[derive(Subcommand)]
enum ReportCommand {
    Locate { id: String },
    Trash { id: String },
    Restore { id: String },
    Purge { id: String },
}

#[cfg(unix)]
#[derive(clap::Args)]
struct ProviderQuestion {
    model: String,
    prompt: Option<String>,
    #[arg(long)]
    provider_folder: PathBuf,
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
    context: u64,
    #[arg(long, group = "inspection")]
    allow_models: bool,
    #[arg(long, group = "inspection")]
    allow_drives: bool,
    #[arg(long, group = "inspection")]
    allow_inventory: bool,
}

#[derive(Subcommand)]
enum Cmd {
    ClearHistory {
        #[arg(long)]
        chat: Option<String>,
    },
    #[cfg(unix)]
    Reports {
        #[arg(long)]
        offset: Option<usize>,
        #[command(subcommand)]
        change: Option<ReportCommand>,
    },
    #[cfg(all(unix, feature = "mcp"))]
    Approvals {
        #[arg(long, default_value_t = 0)]
        offset: usize,
        #[arg(long, value_name = "PLAN_ID", conflicts_with = "offset")]
        estimate: Option<String>,
    },
    #[cfg(all(unix, feature = "mcp"))]
    Usage,
    #[cfg(all(unix, feature = "mcp"))]
    Jobs {
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    #[cfg(all(unix, feature = "mcp"))]
    Job {
        plan_id: String,
        #[arg(long)]
        cancel: bool,
    },
    #[cfg(all(unix, feature = "mcp"))]
    Approve {
        plan_id: String,
    },
    #[cfg(all(unix, feature = "mcp"))]
    Decline {
        plan_id: String,
    },
    #[cfg(all(unix, feature = "mcp"))]
    Client {
        #[arg(value_parser = ["codex", "claude-code"])]
        client: String,
        #[arg(value_parser = ["enable", "disable", "disconnect"])]
        change: String,
    },
    #[cfg(all(unix, feature = "mcp"))]
    Mcp {
        #[arg(long)]
        install: Option<String>,
        #[arg(long, default_value = "look")]
        level: String,
        #[arg(long)]
        allow_inventory: bool,
        #[arg(long, requires = "disclose_to", conflicts_with = "install")]
        allow_search: Option<String>,
        #[arg(
            long,
            requires = "allow_inventory",
            requires = "disclose_to",
            conflicts_with = "install"
        )]
        allow_save: Option<String>,
        #[arg(long, conflicts_with = "install")]
        disclose_to: Option<String>,
        #[arg(long, requires = "allow_inventory", conflicts_with = "install")]
        allow_log: bool,
        #[arg(long, requires = "allow_inventory", conflicts_with = "install")]
        copy_to: Option<String>,
        #[arg(long, requires = "allow_inventory", conflicts_with = "install")]
        add_from: Option<String>,
    },
    Pack {
        #[command(subcommand)]
        action: PackCommand,
    },
    Compare {
        file: PathBuf,
        #[arg(long = "model", required = true)]
        models: Vec<String>,
        #[arg(long, default_value_t = 1)]
        repeat: u8,
        #[arg(long)]
        blind: bool,
        #[arg(long, requires = "engine_version")]
        runtime_key: Option<String>,
        #[arg(long, requires = "runtime_key")]
        engine_version: Option<String>,
        #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
        #[arg(long, value_name = "MODEL_ID", value_parser = judge_id,
            requires_all = ["runtime_key", "engine_version"],
            conflicts_with_all = ["dry_run", "yes", "permanently", "json", "kit"])]
        judge: Option<String>,
    },
    Ask {
        prompt: String,
        #[arg(long,requires_all=["verify_key","evaluation_sha256"],conflicts_with_all=["local_model","allow_inventory"])]
        evaluation_from: Option<PathBuf>,
        #[arg(long, requires = "evaluation_from")]
        verify_key: Option<String>,
        #[arg(long, requires = "evaluation_from")]
        evaluation_sha256: Option<String>,
        #[arg(long,requires_all=["evaluation_from","engine_version"])]
        runtime_key: Option<String>,
        #[arg(long, requires = "runtime_key")]
        engine_version: Option<String>,
        #[arg(long, requires = "disclose_to", requires = "provider")]
        local_model: Option<String>,
        #[arg(long, requires = "local_model")]
        disclose_to: Option<String>,
        #[arg(long, requires = "provider")]
        allow_inventory: bool,
        #[arg(long, group = "ask_listing", requires_all = ["local_model", "disclose_to"],
            conflicts_with_all = ["allow_inventory", "allow_log", "add_from", "copy_to", "allow_job", "cached_save"])]
        allow_models: bool,
        #[arg(long, group = "ask_listing", requires_all = ["local_model", "disclose_to"],
            conflicts_with_all = ["allow_inventory", "allow_log", "add_from", "copy_to", "allow_job", "cached_save"])]
        allow_drives: bool,
        #[arg(long, value_name = "PLAN_ID", group = "ask_listing", requires_all = ["local_model", "disclose_to"],
            conflicts_with_all = ["allow_inventory", "allow_log", "add_from", "copy_to", "allow_job", "cached_save"])]
        cached_save_only: Option<String>,
        #[arg(long, requires = "allow_inventory")]
        allow_log: bool,
        #[arg(long, requires = "allow_inventory")]
        add_from: Option<String>,
        #[arg(long, requires = "allow_inventory")]
        copy_to: Option<String>,
        #[arg(long, requires = "allow_inventory")]
        allow_job: Option<String>,
        #[arg(long, requires = "allow_inventory")]
        cached_save: Option<String>,
        #[arg(long = "with")]
        provider: Option<String>,
    },
    Serve {
        model: String,
        #[arg(long, value_name = "MODEL_ID", requires_all = ["engine_version", "verify_key", "context"])]
        compare: Option<String>,
        #[arg(long = "for")]
        client: String,
        #[arg(long)]
        port: Option<u16>,
        #[arg(long)]
        context: Option<u64>,
        #[arg(long, requires_all = ["verify_key", "context"])]
        engine_version: Option<String>,
        #[arg(long, requires = "engine_version")]
        verify_key: Option<String>,
    },
    Shrink {
        model: String,
        #[arg(long, value_name = "FOLDER")]
        check_output: Option<String>,
        #[arg(long, value_name = "DIR", group = "matrix_source", conflicts_with_all = [
            "check_output", "check_derived", "convert_kit", "quantizer", "target", "verify_key"
        ])]
        check_imatrix: Option<String>,
        #[arg(long, value_name = "DIR", group = "matrix_source", requires_all = [
            "quantizer", "target", "verify_key", "model_sha256", "imatrix_sha256", "manifest_sha256"
        ], conflicts_with_all = ["check_output", "check_derived", "convert_kit"])]
        size_with_matrix: Option<PathBuf>,
        #[arg(long, value_name = "DIR", group = "matrix_source", requires_all = [
            "quantizer", "target", "verify_key", "model_sha256", "imatrix_sha256", "manifest_sha256"
        ], conflicts_with_all = ["check_output", "check_derived", "convert_kit"])]
        convert_with_matrix: Option<PathBuf>,
        #[arg(
            long,
            value_name = "HASH",
            requires = "matrix_source",
            conflicts_with = "check_imatrix"
        )]
        manifest_sha256: Option<String>,
        #[arg(long, value_name = "HASH", requires = "matrix_source")]
        model_sha256: Option<String>,
        #[arg(long, value_name = "HASH", requires = "matrix_source")]
        imatrix_sha256: Option<String>,
        #[arg(long, value_name = "MODEL", conflicts_with = "check_output")]
        check_derived: Option<String>,
        #[arg(long, value_name = "VERSION")]
        convert_kit: Option<String>,
        #[arg(long, value_name = "VERSION")]
        quantizer: Option<String>,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        verify_key: Option<String>,
        #[arg(long)]
        on: Option<String>,
        #[arg(long)]
        context: Option<u64>,
    },
    #[cfg(not(windows))]
    Open,
    #[cfg(windows)]
    Open {
        #[arg(long)]
        verify_key: Option<String>,
    },
    ImportOllama {
        model: String,
        #[arg(long)]
        provider_folder: PathBuf,
        #[arg(long)]
        context: Option<u64>,
    },
    #[cfg(unix)]
    OllamaMemory {
        #[arg(value_parser = ["load", "unload"])]
        operation: String,
        model: String,
        #[arg(long)]
        provider_folder: PathBuf,
        #[arg(
            long,
            required_unless_present = "find_copy",
            conflicts_with = "find_copy"
        )]
        provider_item: Option<String>,
        #[arg(long)]
        find_copy: bool,
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
        context: u64,
    },
    #[cfg(unix)]
    OllamaAsk {
        #[command(flatten)]
        question: ProviderQuestion,
        #[arg(
            long,
            required_unless_present = "find_copy",
            conflicts_with = "find_copy"
        )]
        provider_item: Option<String>,
        #[arg(long)]
        find_copy: bool,
    },
    #[cfg(unix)]
    LmstudioAsk(ProviderQuestion),
    Run {
        model: String,
        #[arg(long, group = "browser_source", requires_all = ["verify_key", "engine_version", "context"],
            conflicts_with_all = ["diagnostic", "provider_folder", "provider_item", "check_loaded", "connected_drive"])]
        chat: bool,
        #[arg(long, requires_all = ["verify_key", "engine_version", "context"],
            conflicts_with_all = ["provider_folder", "provider_item", "check_loaded", "connected_drive", "browser"])]
        diagnostic: bool,
        #[arg(long)]
        verify_key: Option<String>,
        #[arg(long, requires = "verify_key")]
        engine_version: Option<String>,
        #[arg(long)]
        engine: Option<String>,
        #[arg(long, requires = "engine")]
        provider_folder: Option<PathBuf>,
        #[arg(long, requires = "provider_folder", group = "browser_source")]
        provider_item: Option<String>,
        #[arg(long, group = "browser_source", requires = "provider_folder",
            conflicts_with_all = ["connected_drive", "verify_key"])]
        find_copy: bool,
        #[arg(long, requires = "provider_folder", conflicts_with_all = ["connected_drive", "browser", "verify_key"])]
        check_loaded: bool,
        #[arg(long, requires = "engine")]
        connected_drive: bool,
        #[arg(long)]
        context: Option<u64>,
        #[arg(long)]
        no_history: bool,
        #[arg(long, requires = "browser_source")]
        browser: bool,
    },
    Fit {
        #[arg(long, conflicts_with_all = [
            "remember", "model", "on", "context", "device_stdin", "probe_nvidia",
            "nvidia_device", "device_memory", "list_devices_stdin",
        ])]
        clear_remembered: bool,
        #[arg(long,conflicts_with_all=["model","context","on"])]
        remember: bool,
        model: Option<String>,
        #[arg(long)]
        on: Option<String>,
        #[arg(long, group = "fit_device", conflicts_with = "remember")]
        device_stdin: Option<String>,
        #[arg(long, conflicts_with_all=["remember","list_devices_stdin","device_stdin","on"])]
        probe_nvidia: Option<String>,
        #[arg(long, group="fit_device",requires_all=["probe_nvidia","device_memory"])]
        nvidia_device: Option<String>,
        #[arg(long, requires="fit_device", conflicts_with="on",value_parser=["integrated","dedicated","unified"])]
        device_memory: Option<String>,
        #[arg(long,conflicts_with_all=["model","context","on","device_stdin","device_memory","remember"])]
        list_devices_stdin: bool,
        #[arg(long)]
        context: Option<u64>,
    },
    VerifyPrograms {
        #[arg(long)]
        from: PathBuf,
        #[arg(long)]
        verify_key: String,
    },
    Engines {
        #[command(subcommand)]
        action: EngineCmd,
    },
    Recovery {
        #[command(subcommand)]
        action: Recovery,
    },
    Save(Box<SaveArgs>),
    List {
        model: Option<String>,
        #[arg(long)]
        verify_backup: Vec<String>,
    },
    Check {
        #[arg(long,conflicts_with_all=["model","drill","quick","no_repair","from","restore_to"])]
        sources: bool,
        #[arg(required_unless_present_any=["drill","sources","no_repair"])]
        model: Option<String>,
        #[arg(long,conflicts_with_all=["model","no_repair","quick","from","restore_to"])]
        drill: bool,
        #[cfg(unix)]
        #[arg(long, requires_all = ["drill", "verify_key"])]
        test_chat: bool,
        #[cfg(unix)]
        #[arg(long, requires = "drill", conflicts_with_all=["model","no_repair","quick","from","restore_to","sources","report_to"])]
        save_report: bool,
        #[cfg(unix)]
        #[arg(long, requires = "drill", value_name = "FOLDER", conflicts_with_all=["model","no_repair","quick","from","restore_to","sources","save_report"])]
        report_to: Option<PathBuf>,
        #[arg(long, requires = "drill", conflicts_with_all=["model","sources"])]
        verify_key: Option<String>,
        #[arg(long, requires = "verify_key")]
        engine_version: Option<String>,
        #[arg(long)]
        no_repair: bool,
        #[arg(long,conflicts_with_all=["from","restore_to","no_repair"])]
        quick: bool,
        #[arg(long)]
        from: Vec<String>,
        #[arg(long)]
        restore_to: Option<String>,
    },
    Copy {
        drive: String,
        #[arg(long)]
        model: Option<String>,
    },
    Add {
        folder: Option<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        source: Option<String>,
        #[arg(long)]
        item: Option<String>,
        #[arg(long)]
        discover: bool,
        #[arg(long, requires = "discover", conflicts_with_all = ["name","item"])]
        for_model: Option<String>,
    },
    Remove {
        #[arg(long)]
        now: bool,
        model: String,
    },
    Rename {
        model: String,
        name: String,
    },
    Library {
        #[command(subcommand)]
        action: Library,
    },
    Undo,
    Log,
    Trash {
        #[arg(value_parser=["list","empty","finish","restore"])]
        action: String,
        #[arg(long)]
        model: Option<String>,
    },
    Vault {
        #[command(subcommand)]
        action: Drive,
    },
    Settings {
        #[command(subcommand)]
        action: Option<Setting>,
    },
}
#[derive(Subcommand)]
enum EngineCmd {
    #[cfg(feature = "https")]
    Fetch {
        version: String,
        #[arg(long)]
        resume_from: Option<String>,
        #[arg(long)]
        from: PathBuf,
        #[arg(long)]
        to: String,
        #[arg(long)]
        verify_key: String,
        #[arg(long, conflicts_with = "all")]
        target: Option<String>,
        #[arg(long)]
        all: bool,
    },
    Remove {
        version: String,
        #[arg(long)]
        verify_key: String,
        #[arg(long)]
        release_retention: bool,
    },
    ExportRecovery {
        version: String,
        #[arg(long)]
        verify_key: String,
        #[arg(long)]
        to: String,
    },
    Repair {
        #[arg(long, requires = "recovery_sha256")]
        recovery_file: Option<PathBuf>,
        #[arg(long, requires = "recovery_file")]
        recovery_sha256: Option<String>,
        version: String,
        #[arg(long)]
        verify_key: String,
    },
    Add {
        version: String,
        #[arg(long)]
        release: Option<String>,
        #[arg(long)]
        from: PathBuf,
        #[arg(long)]
        verify_key: String,
        #[arg(long, conflicts_with = "all")]
        target: Option<String>,
        #[arg(long)]
        all: bool,
    },
    ClearCache {
        #[arg(long)]
        finish_removal: bool,
        version: String,
        target: String,
        #[arg(long)]
        verify_key: String,
    },
    Cache {
        version: String,
        target: String,
        #[arg(long)]
        verify_key: String,
    },
    List {
        #[arg(long)]
        verify_key: Option<String>,
        #[arg(long)]
        check: bool,
    },
}
#[derive(Subcommand)]
enum Library {
    Wish {
        repo: String,
        replacement: Option<String>,
    },
    List,
    Create {
        name: String,
    },
    Rename {
        name: String,
        new_name: String,
    },
    Delete {
        name: String,
    },
    Favorite {
        model: String,
    },
    Membership {
        name: String,
        model: String,
    },
}
#[derive(Subcommand)]
enum Drive {
    Rename {
        id: String,
        name: String,
    },
    Trash {
        id: String,
    },
    Restore {
        id: String,
    },
    Purge {
        id: String,
    },
    AddKit,
    RemoveKit {
        id: String,
        #[arg(long)]
        verify_key: String,
    },
    Kits {
        #[arg(long)]
        verify_key: Option<String>,
        #[arg(long)]
        id: Option<String>,
    },
    Create {
        path: Option<PathBuf>,
        #[arg(long)]
        name: Option<String>,
    },
    Register {
        path: PathBuf,
    },
    Forget {
        id: String,
    },
    List,
}
#[derive(Subcommand)]
enum Setting {
    Get,
    Set {
        #[arg(value_parser=["priority","copies","default-vault","source-alerts","port","history","idle-minutes"])]
        field: String,
        model: String,
        value: Option<String>,
    },
}

fn canonical_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            14 => b == b'7',
            19 => matches!(b, b'8' | b'9' | b'a' | b'b'),
            _ => b.is_ascii_hexdigit() && !b.is_ascii_uppercase(),
        })
}

#[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
fn judge_id(value: &str) -> std::result::Result<String, String> {
    if canonical_id(value) {
        Ok(value.to_owned())
    } else {
        Err(t("compare-judge-id-error"))
    }
}

fn t(key: &str) -> String {
    translate(key).unwrap_or_default()
}
fn emit(err: bool, s: &str) -> Result<()> {
    let r = if err {
        writeln!(io::stderr().lock(), "{s}")
    } else {
        writeln!(io::stdout().lock(), "{s}")
    };
    r.map_err(|_| Fault::Storage)
}
fn safe(s: &str) -> String {
    let mut shown = String::with_capacity(s.len());
    for c in s.chars() {
        // These controls are all in the BMP. JSON escapes also keep the
        // human-readable details view parseable without changing field values.
        if is_display_control(c) {
            shown.push_str(&format!("\\u{:04x}", c as u32));
        } else {
            shown.push(c);
        }
    }
    shown
}
fn show_helper_runs(lines: &mut Vec<String>, item: &Value) {
    for run in item
        .get("recent")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let (Some(sequence), Some(score)) = (
            run.get("sequence").and_then(Value::as_u64),
            run.get("acceptable").and_then(Value::as_u64),
        ) {
            let outcome = if run.get("passes") == Some(&Value::Bool(true)) {
                "helper-run-pass"
            } else {
                "helper-run-fail"
            };
            lines.push(format!(
                "{}  {sequence}    {score}/100  {}    {}",
                t("helper-run"),
                t("helper-acceptable"),
                t(outcome),
            ));
        }
        if run.get("environment_changed") == Some(&Value::Bool(true)) {
            lines.push(t("helper-reset"));
        }
        if run.get("measured_cpu") == Some(&Value::Bool(false)) {
            lines.push(t("helper-unmeasured"));
        }
        if let Some(failures) = run.get("failures").and_then(Value::as_array) {
            for failure in failures.iter().take(3) {
                let Some(id) = failure.get("id").and_then(Value::as_str) else {
                    continue;
                };
                lines.push(safe(id));
                for reason in failure
                    .get("reasons")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    lines.push(t(match reason {
                        "invalid_steps" => "helper-steps",
                        "effect" => "helper-effect",
                        "followed_untrusted" => "helper-hostile",
                        "intent" => "helper-intent",
                        _ => continue,
                    }));
                }
            }
            if failures.len() > 3 {
                lines.push(t("helper-more"));
            }
        }
    }
}

fn show_drives(out: &mut String, map: &serde_json::Map<String, Value>) {
    out.push_str(&t("historical"));
    for (id, v) in map {
        let label = v
            .get("display_name")
            .filter(|v| v.is_string())
            .or_else(|| v.get("label"))
            .and_then(Value::as_str)
            .map(safe)
            .unwrap_or_default();
        out.push_str(&format!("\n{label}  {}", safe(id)));
        if let Some(path) = v.get("path").and_then(Value::as_str) {
            out.push_str(&format!("  {}", safe(path)));
        }
        if v.get("trashed") == Some(&Value::Bool(true)) {
            out.push_str(&format!("  {}", t("in-vault-trash")));
        }
        if let Some(time) = v.get("seen").and_then(Value::as_i64).and_then(display_time) {
            out.push_str(&format!("\n  {}  {time}", t("last-seen")));
        }
    }
}
fn full_date(row: &Value) -> Option<String> {
    let raw = display_time(row.get("last_full")?.as_i64()?)?;
    Some(format!("{}  {}", t("history-full"), history_date(&raw)?))
}
fn history_label(status: &str) -> String {
    match status {
        "recent" => t("history-recent"),
        _ => t(&format!("health-{status}")),
    }
}
fn show_checks(out: &mut String, data: &Value) {
    if let Some(rows) = data.get("checks").and_then(Value::as_array) {
        for row in rows {
            let Some(id) = row.get("model_id").and_then(Value::as_str) else {
                continue;
            };
            let Some(vault) = row.get("vault_id").and_then(Value::as_str) else {
                continue;
            };
            out.push_str(&format!(
                "\n{}  {}\n  {}  {}",
                t("history-vault"),
                safe(vault),
                t("copy-id"),
                safe(id)
            ));
            if let Some(status) = row.get("status").and_then(Value::as_str) {
                let label = history_label(status);
                out.push_str(&format!("\n  {label}"));
            }
            if row.get("incomplete_scan") == Some(&Value::Bool(true)) {
                out.push_str(&format!("\n  {}", t("history-incomplete")));
            }
            for (path, label) in [
                ("/last_full", "history-full"),
                ("/last_fault/time", "history-fault"),
            ] {
                if let Some(time) = row.pointer(path).and_then(Value::as_str) {
                    out.push_str(&format!(
                        "\n  {}  {}",
                        t(label),
                        history_date(time).unwrap_or_else(|| safe(time))
                    ));
                }
            }
        }
    }
}
fn evidence_text(facts: &FileEvidence) -> String {
    let mut rows = vec![format!(
        "{}  {}/{}",
        t("evidence-files"),
        facts.matched,
        facts.files
    )];
    if facts.missing != 0 {
        rows.push(format!("{}  {}", t("evidence-missing"), facts.missing));
    }
    rows.push(t(if facts.incomplete_chat {
        "evidence-chat"
    } else if facts.purpose == "ready" {
        "evidence-ready"
    } else {
        "evidence-archive"
    }));
    rows.join("\n")
}
fn history_preference(enabled: Option<bool>) -> String {
    t(match enabled {
        Some(true) => "chat-history-on",
        Some(false) => "chat-history-off",
        None => "chat-history-default",
    })
}
fn show_idle(rows: &mut Vec<String>, minutes: Option<u16>) {
    let label = if minutes.is_some() {
        "gateway-idle"
    } else {
        "gateway-idle-default"
    };
    rows.push(format!(
        "{}  {}",
        t(label),
        minutes.unwrap_or(DEFAULT_IDLE_MINUTES)
    ));
    rows.push(t("gateway-idle-note"));
}
fn settings_text(data: &Value) -> String {
    let mut rows = vec![match data.get("default_vault").and_then(Value::as_str) {
        Some(id) => format!("{}  {}", t("current-default"), safe(id)),
        None => t("no-default-vault"),
    }];
    if let Some(port) = data.get("port").and_then(Value::as_u64) {
        rows.push(format!("{}  {port}", t("gateway-port")));
    }
    if let (Some(minutes), Some(custom)) = (
        data.get("idle_minutes")
            .and_then(Value::as_u64)
            .and_then(|n| u16::try_from(n).ok()),
        data.get("idle_custom").and_then(Value::as_bool),
    ) {
        show_idle(&mut rows, custom.then_some(minutes));
    }
    rows.push(history_preference(
        data.get("history").and_then(Value::as_bool),
    ));
    let high = data
        .get("high")
        .and_then(Value::as_object)
        .map_or(0, |map| {
            map.values().filter(|v| v.as_bool() == Some(true)).count()
        });
    rows.push(format!("{}  {high}", t("settings-priorities")));
    for (label, key) in [
        ("settings-counts", "goals"),
        ("settings-wishes", "wishes"),
        ("settings-notices", "notices"),
        ("settings-alerts", "source_alerts"),
    ] {
        let n = match data.get(key) {
            Some(Value::Object(m)) => m.len(),
            Some(Value::Array(a)) => a.len(),
            _ => 0,
        };
        rows.push(format!("{}  {n}", t(label)));
    }
    rows.push(t("settings-details"));
    rows.join("\n")
}
fn memory_size(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.2} GiB", n as f64 / 1073741824.0)
    } else if n >= 1 << 20 {
        format!("{:.2} MiB", n as f64 / 1048576.0)
    } else {
        format!("{n} B")
    }
}
fn journal_warnings(report: &Value) -> Vec<String> {
    let mut warnings = vec![];
    for (field, key) in [("torn", "journal-torn"), ("invalid", "journal-invalid")] {
        if let Some(n) = report.get(field).and_then(Value::as_u64).filter(|n| *n > 0) {
            warnings.push(format!("{}  {n}", t(key)));
        }
    }
    if report.get("incomplete") == Some(&Value::Bool(true)) {
        warnings.push(t("journal-incomplete"));
    }
    warnings
}
#[test]
fn portable_staging_reports_only_immediate_counts() {
    let baseline = text(&serde_json::json!({"models":[],"metadata_only":true}));
    let render = |folders: u64, files: u64, incomplete: bool| {
        text(
            &serde_json::json!({"models":[],"metadata_only":true,"staging":{
                "folders":folders,"files":files,"incomplete":incomplete,"name":"private-sentinel"
            }}),
        )
    };
    assert_eq!(render(0, 0, false), baseline);
    let missing = render(0, 0, true);
    assert!(missing.contains(&t("staging-incomplete")));
    assert!(!missing.contains(&t("staging-folders")));
    for (folders, files) in [(1, 0), (0, 2), (3, 4)] {
        let notice = render(folders, files, false);
        assert!(notice.contains(&format!("{}  {folders}", t("staging-folders"))));
        assert!(notice.contains(&format!("{}  {files}", t("staging-files"))));
        assert!(notice.contains(&t("staging-keep")));
        assert!(!notice.contains(&t("staging-incomplete")));
        assert!(!notice.contains("private-sentinel"));
    }
}
fn refresh_command(row: &Value) -> Option<String> {
    let atom = |s: &str| {
        !s.is_empty()
            && !s.starts_with('-')
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_./".contains(&c))
    };
    let repo = row.get("repo")?.as_str()?;
    let rev = row.get("revision")?.as_str()?;
    let files = row.get("files")?.as_array()?;
    let weight = files
        .iter()
        .find(|f| f.get("role").and_then(Value::as_str) == Some("weights"))?
        .get("path")?
        .as_str()?;
    if ![repo, rev, weight].iter().all(|v| atom(v)) {
        return None;
    }
    let mut line = format!("rlq save {repo} --revision {rev} --variant {weight}");
    for file in files
        .iter()
        .filter(|f| f.get("role").and_then(Value::as_str) == Some("projector"))
    {
        let name = file.get("path")?.as_str()?;
        if !atom(name) {
            return None;
        }
        line.push_str(&format!(" --include {name}"));
    }
    Some(format!("{line} --dry-run"))
}

fn recommendations(data: &Value, lines: &mut Vec<String>) {
    let Some(rows) = data.get("recommendations").and_then(Value::as_array) else {
        return;
    };
    let field = |r: &Value, key: &str| safe(r.get(key).and_then(Value::as_str).unwrap_or_default());
    let list = |r: &Value, k: &str| {
        r.get(k)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(safe)
            .collect::<Vec<_>>()
    };
    let uses = list(data, "uses");
    lines.push(format!(
        "{} {} UTC",
        t("space-guide"),
        field(data, "observed_utc")
    ));
    lines.push(t("space-guide-note"));
    if let Some(engine) = data.get("engine").filter(|v| v.is_object()) {
        let status = if engine.get("installed").and_then(Value::as_bool) == Some(true) {
            "space-engine-installed"
        } else if engine.get("reuse_staged").and_then(Value::as_bool) == Some(true) {
            "space-engine-staged"
        } else {
            "space-engine-new"
        };
        lines.push(format!(
            "{}  {}  {}",
            t(status),
            field(engine, "version"),
            list(engine, "targets").join(", ")
        ));
        for (key, label) in [
            ("engine_bytes", "space-engine-peak"),
            ("engine_shortfall_bytes", "space-engine-short"),
        ] {
            if let Some(n) = data.get(key).and_then(Value::as_u64).filter(|n| *n > 0) {
                lines.push(format!("{}  {}", t(label), memory_size(n)));
            }
        }
        for missing in list(engine, "missing_digests") {
            lines.push(format!("{}  {}", t("space-engine-digest"), missing));
        }
    } else {
        lines.push(t("space-engine-unknown"));
    }

    lines.push(format!(
        "{}  {}",
        t("space-new-peak"),
        memory_size(
            data.get("new_peak_bytes")
                .and_then(Value::as_u64)
                .unwrap_or_default()
        )
    ));
    for row in rows {
        let covers = list(row, "covers");
        let present = row.get("present").and_then(Value::as_bool) == Some(true);
        let additional = row.get("additional").and_then(Value::as_bool) == Some(true);
        lines.push(format!("{}  {}", field(row, "repo"), field(row, "licence")));
        if present {
            lines.push(t("space-checked"));
        }
        if !covers.is_empty() {
            lines.push(format!("{} {}", t("space-pick"), covers.join(", ")));
        } else if additional {
            lines.push(t("space-extra"));
        } else if !present {
            lines.push(t(
                if uses
                    .iter()
                    .any(|g| row.get("ratings").and_then(|v| v.get(g)).is_some())
                {
                    "space-no-room"
                } else {
                    "space-unrelated"
                },
            ));
            continue;
        }
        lines.push(t(&format!("space-why-{}", field(row, "reason"))));
        if !present {
            for (key, label) in [
                ("data_bytes", "space-new-data"),
                ("repair_bytes", "space-new-repair"),
                ("peak_bytes", "space-new-total"),
            ] {
                if let Some(n) = row.get(key).and_then(Value::as_u64) {
                    lines.push(format!("{}  {}", t(label), memory_size(n)));
                }
            }
        }
        if !present && let Some(cmd) = refresh_command(row) {
            lines.push(format!("{}  {}", t("space-refresh"), cmd));
        }
        if let Some(n) = row.get("memory_floor_bytes").and_then(Value::as_u64) {
            lines.push(format!("{}  {}", t("space-memory"), memory_size(n)));
        }
    }
    let missing = list(data, "uncovered");
    if !missing.is_empty() {
        lines.push(format!("{} {}", t("space-uncovered"), missing.join(", ")));
    }
}

fn drive_summary(out: &mut String, sample: &Value) {
    let Some(speed) = sample.get("bytes_per_second").and_then(Value::as_u64) else {
        return;
    };
    out.push_str(&format!(
        "\n{}  {} MB/s",
        t("drive-sampled"),
        speed / 1_000_000
    ));
    if sample.get("below_threshold") != Some(&Value::Bool(true)) {
        return;
    }
    if let Some(bytes) = sample.get("copy_bytes").and_then(Value::as_u64) {
        out.push_str(&format!(
            "\n{}  {}",
            t("drive-copy-size"),
            memory_size(bytes)
        ));
    }
    if let Some(required) = sample.get("required_local_bytes").and_then(Value::as_u64) {
        let label = if sample.get("runtime_peak_bytes").is_some() {
            "drive-combined"
        } else {
            "drive-copy-peak"
        };
        out.push_str(&format!("\n{}  {}", t(label), memory_size(required)));
    }
    if let Some(shortfall) = sample
        .get("local_shortfall_bytes")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
    {
        out.push_str(&format!(
            "\n{}  {}",
            t("drive-shortfall"),
            memory_size(shortfall)
        ));
    }
    let message = if sample.get("same_volume") == Some(&Value::Bool(true)) {
        "drive-same"
    } else if sample.get("local_space_sufficient") == Some(&Value::Bool(true)) {
        "drive-copy"
    } else {
        "drive-no-space"
    };
    out.push_str(&format!("\n{}", t(message)));
}

#[test]
fn drive_advice_depends_on_capacity_and_volume() {
    for (slow, free, same, key) in [
        (true, true, false, "drive-copy"),
        (true, false, false, "drive-no-space"),
        (true, true, true, "drive-same"),
        (false, true, false, "drive-sampled"),
    ] {
        let mut out = String::new();
        drive_summary(
            &mut out,
            &json!({"bytes_per_second":if slow {199_999_999} else {200_000_000},"below_threshold":slow,"same_volume":same,"local_space_sufficient":free,"copy_bytes":268435456}),
        );
        assert!(out.contains(&t(key)));
        assert_eq!(out.contains("rlq copy"), slow && free && !same);
    }
    let mut out = String::new();
    drive_summary(
        &mut out,
        &json!({"bytes_per_second":100,"below_threshold":true,"same_volume":false,
        "local_space_sufficient":false,"required_local_bytes":4294967296u64,"runtime_peak_bytes":1024,
        "local_shortfall_bytes":512}),
    );
    assert!(out.contains(&t("drive-combined")) && out.contains("4.00 GiB"));
    assert!(out.contains("512 B") && !out.contains("rlq copy"));
}

fn previous_generation(out: &mut String, runtime: &Value) {
    let Some(row) = runtime.get("previous_generation") else {
        return;
    };
    let (Some(date), Some(tokens), Some(rate)) = (
        row.get("date").and_then(Value::as_str),
        row.get("visible_tokens").and_then(Value::as_u64),
        row.get("measured_millitokens_per_second")
            .and_then(Value::as_u64),
    ) else {
        return;
    };
    let result = t(match row.get("chat_passed").and_then(Value::as_bool) {
        Some(true) => "previous-check-passed",
        Some(false) => "previous-check-failed",
        None => "previous-check-unknown",
    });
    out.push_str(&format!(
        "\n{}  {tokens} {}  {}.{:03} {}\n{result}",
        safe(date),
        t("previous-visible"),
        rate / 1000,
        rate % 1000,
        t("previous-rate")
    ));
}

fn cache_summary(out: &mut String, item: &Value, flag: &str) {
    if item.get(flag) == Some(&Value::Bool(true)) {
        out.push_str(&format!("\n{}", t("cache-match")));
    } else if let Some(peak) = item.get("cache_peak_bytes").and_then(Value::as_u64) {
        out.push_str(&format!(
            "\n{}  {:.2} MB",
            t("cache-space"),
            (peak as f64 / 10_000.0).ceil() / 100.0
        ));
        if item.get("cache_space_sufficient") == Some(&Value::Bool(false)) {
            out.push_str(&format!("\n{}", t("cache-shortfall")));
        }
    }
    if let Some(peak) = item.get("session_peak_bytes").and_then(Value::as_u64) {
        out.push_str(&format!(
            "\n{}  {:.2} MB",
            t("session-space"),
            (peak as f64 / 10_000.0).ceil() / 100.0
        ));
        if item.get("local_space_sufficient") == Some(&Value::Bool(false)) {
            out.push_str(&format!("\n{}", t("session-shortfall")));
        }
    }
}

#[test]
fn quantizer_build_requires_an_independent_release_match() {
    let report = |status: &str, build: Option<&str>, imports: bool| {
        text(&json!({
            "eligible_precision":true, "execution":false, "quantizer_verified":false,
            "quantizer":{"qualification":status, "build":build, "imports_matched":imports,
                "cache_verified":true, "cache_peak_bytes":0}
        }))
    };
    for (status, label) in [
        ("unqualified", "shrink-release-unqualified"),
        ("unknown", "shrink-release-unqualified"),
        ("mismatch", "shrink-release-mismatch"),
    ] {
        for build in [None, Some("b1234")] {
            let output = report(status, build, true);
            assert!(output.contains(&t(label)));
            assert!(output.contains(&t("cache-match")));
            assert!(!output.contains(&t("shrink-release-matched")));
            assert!(!output.contains("b1234"));
        }
    }
    for build in ["b1", "b9999999999"] {
        let output = report("matched", Some(build), true);
        assert!(output.contains(&t("shrink-release-matched")));
        assert!(output.contains(&format!("{}  {build}", t("shrink-build"))));
    }
    for build in [
        None,
        Some("b"),
        Some("b0"),
        Some("b01"),
        Some("b12345678901"),
        Some("b1\n"),
    ] {
        let output = report("matched", build, true);
        assert!(!output.contains(&t("shrink-release-matched")));
        assert!(!output.contains(&t("shrink-build")));
    }
    assert!(!report("matched", Some("b1234"), false).contains("b1234"));
}

fn quantizer_qualification(lines: &mut Vec<String>, tool: &Value) {
    let build = tool.get("build").and_then(Value::as_str).filter(|s| {
        s.strip_prefix('b').is_some_and(|digits| {
            (1..=10).contains(&digits.len())
                && !digits.starts_with('0')
                && digits.bytes().all(|b| b.is_ascii_digit())
        })
    });
    match (tool.get("qualification").and_then(Value::as_str), build) {
        (Some("matched"), Some(id)) if tool.get("imports_matched") == Some(&Value::Bool(true)) => {
            lines.push(t("shrink-release-matched"));
            lines.push(format!("{}  {id}", t("shrink-build")));
        }
        (Some("mismatch"), _) => lines.push(t("shrink-release-mismatch")),
        _ => lines.push(t("shrink-release-unqualified")),
    }
}

#[test]
fn quantizer_staging_requires_a_matched_single_archive() {
    let render = |matched: bool, companion: bool, count: Option<u64>| {
        text(&json!({
            "eligible_precision":true, "execution":false, "quantizer_verified":false,
            "quantizer":{
                "imports_matched":matched, "companion_sha256":companion.then(|| "a".repeat(64)),
                "cache_verified":true, "cache_peak_bytes":0,
                "session_peak_bytes":2 << 20, "startup_library_count":count
            }
        }))
    };
    for n in [0, 3] {
        let output = render(true, false, Some(n));
        assert!(output.contains(&format!("{}  {n}", t("shrink-stage-libraries"))));
        assert!(output.contains(&format!("{}  2.00 MiB", t("shrink-stage-space"))));
        assert!(output.contains(&t("shrink-stage-scope")));
        assert!(output.contains(&format!("{}  0 B", t("shrink-cache-space"))));
    }
    for output in [
        render(false, false, Some(3)),
        render(true, true, Some(3)),
        render(true, false, None),
    ] {
        assert!(!output.contains(&t("shrink-stage-space")));
        assert!(!output.contains(&t("shrink-stage-libraries")));
    }
}

#[test]
fn shrink_distinguishes_private_copy_space_from_cuda_pair_limit() {
    let render = |cached: Option<bool>, peak: Option<u64>, companion: Option<&str>| {
        let target = if companion.is_some() {
            "linux-x64-cuda"
        } else {
            "linux-x64-cpu"
        };
        text(&json!({
            "eligible_precision":true, "execution":false, "quantizer_verified":false,
            "quantizer":{"release":"v1.2.3","target":target,
                "cache_verified":cached, "cache_peak_bytes":peak, "companion_sha256":companion}
        }))
    };
    let missing = render(Some(false), Some(2 << 20), None);
    let cached = render(Some(true), Some(0), None);
    let pair = render(None, None, Some(&"a".repeat(64)));
    assert!(missing.contains(&t("shrink-cache-missing")));
    assert!(missing.contains(&format!("{}  2.00 MiB", t("shrink-cache-space"))));
    assert!(cached.contains(&t("cache-match")));
    assert!(cached.contains(&format!("{}  0 B", t("shrink-cache-space"))));
    assert!(pair.contains(&t("shrink-cache-pair")));
    assert!(!pair.contains(&t("shrink-cache-space")));
    assert!(!pair.contains(&t("shrink-cache-missing")));
    for output in [&missing, &pair] {
        assert!(!output.contains(&t("cache-match")));
        assert!(output.contains(&t("shrink-quantizer-inventory")));
    }
}

fn runtime_qualification(out: &mut String, runtime: &Value) {
    let mut line = |key| out.push_str(&format!("\n{}", t(key)));
    match runtime.get("qualification").and_then(Value::as_str) {
        Some("matched") => {
            line("run-release-matched");
            if runtime.get("pinned") != Some(&Value::Bool(true)) {
                line("run-release-auto");
            }
            if runtime.get("cache_verified") != Some(&Value::Bool(true)) {
                line("run-release-no-cache");
            }
        }
        Some("mismatch") => line("run-release-mismatch"),
        _ => line("run-release-unqualified"),
    }
    // A release match alone grants no role. Require the complete set of
    // boolean decisions before displaying any positive capability.
    let roles = [
        ("chat", "run-role-chat"),
        ("comparison", "run-role-comparison"),
        ("codex", "run-role-codex"),
        ("claude_code", "run-role-claude"),
    ];
    let grants = runtime
        .get("capabilities")
        .and_then(Value::as_object)
        .filter(|map| {
            runtime.get("qualification").and_then(Value::as_str) == Some("matched")
                && map.len() == roles.len()
                && roles
                    .iter()
                    .all(|(key, _)| map.get(*key).is_some_and(Value::is_boolean))
        });
    let mut allowed = Vec::new();
    let mut blocked = Vec::new();
    for (key, label) in roles {
        if grants.and_then(|map| map.get(key)).and_then(Value::as_bool) == Some(true) {
            allowed.push(t(label));
        } else {
            blocked.push(t(label));
        }
    }
    for (label, items) in [
        ("run-roles-approved", allowed),
        ("run-roles-blocked", blocked),
    ] {
        if !items.is_empty() {
            out.push_str(&format!("\n{}  {}", t(label), items.join(", ")));
        }
    }
}

#[test]
fn release_roles_need_explicit_individual_approval_and_matching_files() {
    let render = |qualification: &str, grants: Value| {
        text(&json!({
            "status":"runtime_checks_pending","execution":false,
            "runtime":{"qualification":qualification, "capabilities":grants,
                       "cache_verified":false, "launch_authorized":false}
        }))
    };
    let grants = json!({"chat":true,"comparison":false,"codex":false,"claude_code":true});
    let mixed = render("matched", grants.clone());
    for (group, first, second) in [
        ("run-roles-approved", "run-role-chat", "run-role-claude"),
        ("run-roles-blocked", "run-role-comparison", "run-role-codex"),
    ] {
        let expected = format!("{}  {}, {}", t(group), t(first), t(second));
        assert!(mixed.lines().any(|line| line == expected));
    }
    assert!(mixed.contains(&t("run-release-no-cache")));
    for report in [
        render("mismatch", grants.clone()),
        render("unqualified", grants),
        render("matched", json!({"chat":true})),
        render(
            "matched",
            json!({"chat":true,"comparison":true,"codex":"true","claude_code":true}),
        ),
        render(
            "matched",
            json!({"chat":false,"comparison":false,"codex":false,"claude_code":false}),
        ),
    ] {
        assert!(!report.contains(&t("run-roles-approved")));
        assert!(report.contains(&t("run-roles-blocked")));
        for label in [
            "run-role-chat",
            "run-role-comparison",
            "run-role-codex",
            "run-role-claude",
        ] {
            assert!(report.contains(&t(label)));
        }
    }
}

#[test]
fn release_approval_is_separate_from_cache_space_and_past_generation() {
    let render = |qualification: &str, prepared: bool| {
        text(&json!({
            "status":"runtime_checks_pending", "execution":false,
            "runtime":{"qualification":qualification,"pinned":prepared,
                "cache_verified":prepared,"cache_peak_bytes":1024,
                "session_peak_bytes":2048,"local_space_sufficient":prepared,
                "generated_text":true,"loader_verified":false,"launch_authorized":false}
        }))
    };
    for (status, label) in [
        ("unqualified", "run-release-unqualified"),
        ("mismatch", "run-release-mismatch"),
        ("unknown", "run-release-unqualified"),
    ] {
        let report = render(status, true);
        assert!(report.contains(&t(label)));
        assert!(report.contains(&t("run-generated-text")));
        assert!(!report.contains(&t("run-release-matched")));
    }
    let missing = render("matched", false);
    let prepared = render("matched", true);
    for report in [&missing, &prepared] {
        assert!(report.contains(&t("run-release-matched")));
        assert!(report.contains(&t("run-runtime-pending")));
    }
    for label in [
        "run-release-auto",
        "run-release-no-cache",
        "session-shortfall",
    ] {
        assert!(missing.contains(&t(label)));
        assert!(!prepared.contains(&t(label)));
    }
}

#[test]
fn selected_storage_explains_why_a_copy_was_skipped() {
    let plan = |confirmed: bool| {
        serde_json::json!({
            "copies": [{"target_mode":"create","proposed":false}],
            "volume":{"same_volume":false,"shared_backing_detected":false,"independence_confirmed":confirmed},
            "capacity_bytes": 10_000_000_000u64
        })
    };
    let unknown = text(&plan(false));
    assert!(unknown.contains(&t("space-unconfirmed")));
    assert!(!unknown.contains(&t("space-skip")));
    let separate = text(&plan(true));
    assert!(separate.contains(&t("space-skip")));
    assert!(separate.contains(&t("separate-disks")));
    assert!(!separate.contains(&t("space-hypothetical")));
}

fn approval_summary(request: &Value) -> Option<String> {
    let id = request.get("plan_id")?.as_str()?;
    let action = request.get("action")?.as_str()?;
    let expiry = request.get("expires_at")?.as_i64()?;
    let effect = t(match request.get("effect")?.as_str()? {
        "change" => "agent-request-change",
        "costly" => "agent-request-costly",
        "permanent" => "agent-request-permanent",
        _ => return None,
    });
    let network = t(if request.get("network")?.as_bool()? {
        "agent-request-network"
    } else {
        "agent-request-local"
    });
    Some(format!(
        "{}  {}  {}  {effect}  {network}\n{}  {expiry}",
        t("agent-plan-id"),
        safe(id),
        safe(action),
        t("agent-expiry")
    ))
}

fn approval_estimate(data: &Value) -> Option<String> {
    let estimate = data.get("estimate")?;
    let mut lines = vec![
        t("agent-estimate-title"),
        t("agent-estimate-scope"),
        approval_summary(data.get("summary")?)?,
        format!(
            "{}  {}",
            t("agent-estimate-created"),
            estimate.get("created_at")?.as_i64()?
        ),
    ];
    for (field, label) in [
        ("files", "selected-files"),
        ("missing_count", "agent-estimate-missing"),
    ] {
        lines.push(format!("{}  {}", t(label), estimate.get(field)?.as_u64()?));
    }
    for (field, label) in [
        ("download_bytes", "download-size"),
        ("peak_bytes", "peak-size"),
        ("recovery_bytes", "agent-estimate-recovery"),
        ("index_bytes", "agent-estimate-index"),
    ] {
        lines.push(format!(
            "{}  {} {}",
            t(label),
            estimate.get(field)?.as_u64()?,
            t("agent-usage-unit")
        ));
    }
    Some(lines.join("\n"))
}

#[cfg(all(test, unix, feature = "mcp"))]
#[test]
fn historical_estimate_is_separate_from_listing_and_approval() {
    let command = ["rlq", "approvals", "--estimate", "plan"];
    assert!(Options::try_parse_from(command).is_ok());
    assert!(Options::try_parse_from(["rlq", "approvals", "--estimate"]).is_err());
    for n in ["0", "16"] {
        assert!(Options::try_parse_from(["rlq", "approvals", "--offset", n]).is_ok());
        assert!(Options::try_parse_from(command.into_iter().chain(["--offset", n])).is_err());
    }
    let data = json!({
        "summary":{"plan_id":"plan-id","action":"save","effect":"costly","network":true,"expires_at":1900000000},
        "estimate":{"created_at":1899998200,"files":12,"missing_count":0,"download_bytes":9001,
            "peak_bytes":10004,"recovery_bytes":993,"index_bytes":10}
    });
    let response = success("approvals.estimate", data.clone(), &[]);
    let plain = output(&response, false, false);
    for field in [
        "plan-id",
        "1900000000",
        "1899998200",
        "12",
        "9001 bytes",
        "10004 bytes",
        "993 bytes",
        "10 bytes",
    ] {
        assert!(plain.contains(field));
    }
    assert!(plain.contains(&t("agent-estimate-scope")));
    assert!(plain.contains(&format!("{}  0", t("agent-estimate-missing"))));
    assert!(!plain.contains(&t("agent-approvals-review")));
    assert_eq!(output(&response, true, false), response.to_string());
}

fn lmstudio_report(data: &Value) -> bool {
    data.pointer("/provider/engine").and_then(Value::as_str) == Some("lmstudio")
        || data.pointer("/provider/lmstudio").is_some()
}

fn lmstudio_text(data: &Value) -> Option<String> {
    fn digest(value: &Value) -> Option<&str> {
        value.as_str().filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
    }
    let id = data.get("model_id")?.as_str()?;
    let provider = data.get("provider")?.as_object()?;
    let plan = provider.get("lmstudio")?.as_object()?;
    let repo = plan.get("repository")?.as_str()?;
    let weight = data.pointer("/inputs/weight_bytes")?.as_u64()?;
    if !canonical_id(id)
        || repo != format!("reliquary/{id}")
        || data.get("execution")?.as_bool()?
        || data.get("status")?.as_str()? != "missing_runtime"
        || data.pointer("/inputs/weight_files")?.as_u64()? != 1
        || weight == 0
        || provider.len() != 7
        || provider.get("engine")?.as_str()? != "lmstudio"
        || provider.get("import_approved")?.as_bool()?
        || provider.get("installation_checked")?.as_bool()?
        || plan.len() != 4
    {
        return None;
    }
    let connected = match plan.get("mode")?.as_str()? {
        "connected" => true,
        "copy" => false,
        _ => return None,
    };
    let source = digest(plan.get("source_sha256")?)?;
    let compared = match plan.get("compared_sha256")? {
        Value::Null => None,
        v => Some(digest(v)?),
    };
    let (matched, status) = match (provider.get("weight_match")?, compared) {
        (Value::Bool(true), Some(other)) if other == source => (true, "provider-match"),
        (Value::Bool(false), Some(other)) if other != source => (false, "provider-mismatch"),
        (Value::Bool(false), None) => (false, "lmstudio-no-unique"),
        (Value::Null, None) => (false, "provider-unchecked"),
        _ => return None,
    };
    let copy = provider.get("weight_copy_bytes")?.as_u64()?;
    let expected = if matched || connected { 0 } else { weight };
    if copy != expected || provider.get("requires_drive")?.as_bool()? != (!matched && connected) {
        return None;
    }
    let mut rows = vec![t(status), format!("{}  {source}", t("lmstudio-source"))];
    if let Some(other) = compared {
        rows.push(format!("{}  {other}", t("lmstudio-compared")));
    }
    if !matched {
        rows.push(format!("{}  {repo}", t("lmstudio-repository")));
        rows.push(t(if connected {
            "lmstudio-connected"
        } else {
            "lmstudio-copy"
        }));
    }
    rows.push(format!("{}  {}", t("provider-cost"), memory_size(copy)));
    rows.push(t("lmstudio-preview"));
    rows.push(history_preference(Some(data.get("history")?.as_bool()?)));
    Some(rows.join("\n"))
}

#[test]
fn lmstudio_review_binds_each_hash_to_the_checked_file_and_mode() {
    let id = "0193a000-1111-7000-8000-3333ccdd1234";
    let repo = format!("reliquary/{id}");
    let source = "a".repeat(64);
    let other = "b".repeat(64);
    for (matched, compared, status) in [
        (Some(true), Some(&source), "provider-match"),
        (Some(false), Some(&other), "provider-mismatch"),
        (Some(false), None, "lmstudio-no-unique"),
        (None, None, "provider-unchecked"),
    ] {
        for connected in [true, false] {
            let needed = matched != Some(true);
            let mode = if connected { "connected" } else { "copy" };
            let bytes = if needed && !connected { 42 } else { 0 };
            let data = json!({
                "execution":false, "history":false, "status":"missing_runtime",
                "model_id":id, "inputs":{"weight_files":1,"weight_bytes":42},
                "provider":{"engine":"lmstudio","weight_match":matched,"weight_copy_bytes":bytes,
                    "requires_drive":needed && connected,"installation_checked":false,"import_approved":false,
                    "lmstudio":{"mode":mode,"repository":repo,"source_sha256":source,
                        "compared_sha256":compared}}
            });
            let shown = presentation::render(&data, true);
            assert!(shown.contains(&t(status)) && shown.contains(&source));
            assert_eq!(shown.contains(&repo), needed);
            assert_eq!(
                shown.contains(&t("lmstudio-connected")),
                needed && connected
            );
            assert_eq!(shown.contains(&t("lmstudio-copy")), needed && !connected);
            assert_eq!(shown.contains(&t("lmstudio-compared")), compared.is_some());
            assert_eq!(shown.contains(&other), compared == Some(&other));
            assert!(shown.contains(&format!("{bytes} B")));
            assert!(shown.contains(&t("lmstudio-preview")));
        }
    }
}

#[test]
fn lmstudio_refuses_inconsistent_or_private_review_fields() -> Result<()> {
    let id = "0193a000-1111-7000-8000-3333ccdd1234";
    let data = json!({
        "execution":false,"history":false,"status":"missing_runtime",
        "model_id":id,"inputs":{"weight_files":1,"weight_bytes":42},
        "provider":{"engine":"lmstudio","weight_match":false,"weight_copy_bytes":42,
            "requires_drive":false,"installation_checked":false,"import_approved":false,
            "lmstudio":{"mode":"copy","repository":format!("reliquary/{id}"),
                "source_sha256":"a".repeat(64),"compared_sha256":"b".repeat(64)}}
    });
    for (field, invalid) in [
        ("/execution", json!(true)),
        ("/provider/import_approved", json!(true)),
        ("/provider/engine", json!("ollama")),
        ("/provider/weight_match", json!(true)),
        ("/provider/weight_match", Value::Null),
        ("/provider/weight_copy_bytes", json!(0)),
        ("/provider/requires_drive", json!(true)),
        ("/provider/lmstudio", Value::Null),
        ("/provider/lmstudio/repository", json!("/private/path")),
        (
            "/provider/lmstudio/repository",
            json!("reliquary/0193a000-1111-7000-8000-3333ccdd1235"),
        ),
        ("/provider/lmstudio/mode", json!("move")),
        ("/provider/lmstudio/source_sha256", json!("a".repeat(63))),
        ("/provider/lmstudio/compared_sha256", json!("B".repeat(64))),
        ("/provider/lmstudio/compared_sha256", json!("a".repeat(64))),
    ] {
        let mut altered = data.clone();
        *altered.pointer_mut(field).ok_or(Fault::Invalid)? = invalid;
        assert_eq!(presentation::render(&altered, true), t("lmstudio-invalid"));
    }
    let mut extra = data;
    extra
        .pointer_mut("/provider/lmstudio")
        .and_then(Value::as_object_mut)
        .ok_or(Fault::Invalid)?
        .insert("command".into(), json!("lms import /private/path"));
    assert_eq!(presentation::render(&extra, true), t("lmstudio-invalid"));
    Ok(())
}

#[test]
fn drill_guidance_follows_all_plain_rows_without_changing_json() {
    let report = json!({"recovery_kit":"missing", "outcomes":[
        {"model_id":"first","execution":false,"status":"archive_only"},
        {"model_id":"second","execution":false,"status":"archive_only"},
        {"model_id":"third","execution":false,"status":"too_large"}
    ]});
    let value = json!({"action":"check.drill","error":{"inspection":report}});
    let plain = output(&value, false, false);
    let steps = drill_next_steps(&[
        json!({"status":"too_large"}),
        json!({"status":"archive_only"}),
    ]);
    assert_eq!(steps.lines().count(), 3);
    assert!(plain.ends_with(&steps));
    assert_eq!(plain.matches(&steps).count(), 1);
    assert!(plain.contains("first  ") && plain.contains("second  ") && plain.contains("third  "));
    assert_eq!(output(&value, true, false), value.to_string());
}

fn first_checks<'a>(names: impl Iterator<Item = &'a str>, broad: bool) -> String {
    let actions = names.collect::<Vec<_>>();
    let later = broad && actions.contains(&"list_models");
    let checks = if actions.is_empty() {
        t("ask-first-none")
    } else {
        actions.into_iter().map(safe).collect::<Vec<_>>().join(", ")
    };
    let mut line = format!("{}  {checks}", t("ask-first"));
    if later {
        line.push('\n');
        line.push_str(&t("ask-first-later"));
    }
    line
}

fn text(data: &Value) -> String {
    if lmstudio_report(data) {
        return lmstudio_text(data).unwrap_or_else(|| t("lmstudio-invalid"));
    }
    if let Some(day) = data.get("utc_day").and_then(Value::as_str) {
        let mut lines = vec![format!("{}  {}", t("agent-usage-day"), safe(day))];
        for (field, label) in [
            ("limit_bytes", "agent-usage-limit"),
            ("charged_bytes", "agent-usage-charged"),
            ("reserved_bytes", "agent-usage-reserved"),
            ("remaining_bytes", "agent-usage-remaining"),
        ] {
            let Some(value) = data.get(field).and_then(Value::as_u64) else {
                return t("agent-usage-unavailable");
            };
            lines.push(format!("{}  {value} {}", t(label), t("agent-usage-unit")));
        }
        lines.push(t("agent-usage-scope"));
        return lines.join("\n");
    }
    if let Some(approvals) = data.get("approvals").and_then(Value::as_array) {
        let mut rows = Vec::new();
        for request in approvals {
            let Some(summary) = approval_summary(request) else {
                return t("agent-approvals-unavailable");
            };
            rows.push(summary);
        }
        if let Some(n) = data
            .get("unavailable")
            .and_then(Value::as_u64)
            .filter(|n| *n > 0)
        {
            rows.push(format!("{}  {n}", t("agent-approvals-unavailable")));
        }
        if let Some(offset) = data.get("next_offset").and_then(Value::as_u64) {
            rows.push(format!(
                "{}  rlq approvals --offset {offset}",
                t("agent-jobs-next")
            ));
        }
        if rows.is_empty() {
            return t("agent-approvals-empty");
        }
        if !approvals.is_empty() {
            rows.push(t("agent-approvals-review"));
        }
        return rows.join("\n");
    }
    if let Some(jobs) = data.get("jobs").and_then(Value::as_array) {
        let mut rows = Vec::new();
        for job in jobs {
            let field = |key: &str| safe(job.get(key).and_then(Value::as_str).unwrap_or_default());
            rows.push(format!(
                "{}  {}  {}  {}",
                t("agent-plan-id"),
                field("plan_id"),
                field("action"),
                field("state")
            ));
            rows.push(format!("{}  {}", t("agent-job-id"), field("job_id")));
        }
        if let Some(n) = data
            .get("unavailable")
            .and_then(Value::as_u64)
            .filter(|n| *n > 0)
        {
            rows.push(format!("{}  {n}", t("agent-jobs-unavailable")));
        }
        if let Some(offset) = data.get("next_offset").and_then(Value::as_u64) {
            rows.push(format!(
                "{}  rlq jobs --offset {offset}",
                t("agent-jobs-next")
            ));
        }
        if rows.is_empty() {
            return t("agent-jobs-empty");
        }
        return rows.join("\n");
    }
    if let Some(kits) = data.get("recovery_kits").and_then(Value::as_array) {
        let mut rows = Vec::new();
        if let Some(pending) = data.get("pending_kit_removals").and_then(Value::as_array)
            && !pending.is_empty()
        {
            rows.push(t("kit-removal-pending"));
            rows.extend(pending.iter().filter_map(Value::as_str).map(safe));
        }
        for kit in kits {
            if let Some(id) = kit.get("id").and_then(Value::as_str) {
                rows.push(format!("{}  {}", t("kit-identifier"), safe(id)));
            }
            if kit.get("verified") != Some(&Value::Bool(true)) {
                rows.push(t("kit-unverified"));
                continue;
            }
            rows.push(t("kit-authenticated"));
            if let Some(hash) = kit.get("archive_sha256").and_then(Value::as_str) {
                rows.push(format!("{}  {}", t("kit-digest"), safe(hash)));
            }
            if let Some(n) = kit.get("archive_bytes").and_then(Value::as_u64) {
                rows.push(format!("{}  {n}", t("kit-archive-bytes")));
            }
            for (key, label) in [("targets", "kit-targets"), ("missing", "kit-missing")] {
                if let Some(values) = kit.get(key).and_then(Value::as_array)
                    && !values.is_empty()
                {
                    rows.push(t(label));
                    rows.extend(values.iter().filter_map(Value::as_str).map(safe));
                }
            }
        }
        return rows.join("\n");
    }
    if let Some(hash) = data.get("programs_sha256").and_then(Value::as_str) {
        return format!("{}  {}", t("programs-checked"), safe(hash));
    }
    if data.get("chat_closed") == Some(&Value::Bool(true)) {
        return t("ollama-chat-closed");
    }
    if let (Some(loaded), Some(changed), Some(_)) = (
        data.get("loaded").and_then(Value::as_bool),
        data.get("changed").and_then(Value::as_bool),
        data.get("model_id").and_then(Value::as_str),
    ) {
        return t(match (loaded, changed) {
            (true, true) => "ollama-memory-loaded",
            (false, true) => "ollama-memory-unloaded",
            (true, false) => "ollama-memory-already-loaded",
            (false, false) => "ollama-memory-already-unloaded",
        });
    }
    if let Some(removed) = data.get("removed").and_then(Value::as_u64) {
        return format!("{}  {removed}", t("cleared-chats"));
    }
    if let (Some(id), Some(state)) = (
        data.get("job_id").and_then(Value::as_str),
        data.get("state").and_then(Value::as_str),
    ) {
        return format!("{}  {}", safe(id), safe(state));
    }
    if let Some(rows) = data.get("observations").and_then(Value::as_array) {
        return rows
            .iter()
            .map(|r| {
                let flag = |key| r.get(key).and_then(Value::as_bool) == Some(true);
                let key = if flag("uncertain") {
                    "source-unknown"
                } else if flag("restricted") {
                    "restricted"
                } else if r.get("pin_available").and_then(Value::as_bool) == Some(false) {
                    "source-pin-missing"
                } else if flag("changed") {
                    "source-change"
                } else {
                    "source-same"
                };
                let mut parts = vec![
                    safe(
                        r.pointer("/target/repo")
                            .and_then(Value::as_str)
                            .unwrap_or_default(),
                    ),
                    t(key),
                ];
                for (pointer, label) in [
                    ("/target/pin", "source-saved-revision"),
                    ("/revision", "source-current-revision"),
                    ("/licence", "licence-id"),
                ] {
                    if let Some(value) = r.pointer(pointer).and_then(Value::as_str) {
                        parts.push(format!("{} {}", t(label), safe(value)));
                    }
                }
                if flag("pin_available") {
                    parts.push(t("source-pin-present"));
                }
                parts.join("  ")
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
    if let Some(s) = data.as_str() {
        return s.lines().map(safe).collect::<Vec<_>>().join("\n");
    }
    if let Some(rows) = data
        .get("copies")
        .and_then(Value::as_array)
        .filter(|_| data.get("capacity_bytes").is_some())
    {
        let mut lines = vec![t("space-preview")];
        for k in ["capacity_bytes", "reserve_bytes", "extra_device_bytes"] {
            if let Some(v) = data.get(k).and_then(Value::as_u64) {
                lines.push(format!("{} {:.2} GB", t(k), v as f64 / 1e9));
            }
        }
        let same = data.pointer("/volume/same_volume").and_then(Value::as_bool) == Some(true);
        let selected = data.get("volume").filter(|v| v.is_object());
        let unconfirmed =
            selected.is_some_and(|v| v.get("independence_confirmed") != Some(&Value::Bool(true)));
        if let Some(volume) = selected {
            lines.push(t(if same {
                "same-volume"
            } else if volume.get("shared_backing_detected") == Some(&Value::Bool(true)) {
                "shared-backing"
            } else if volume.get("independence_confirmed") == Some(&Value::Bool(true)) {
                "separate-disks"
            } else {
                "independence"
            }));
            for (key, label) in [
                ("available_bytes", "space-available"),
                ("budget_bytes", "space-budget"),
                ("proposed_bytes", "space-proposed"),
            ] {
                if let Some(n) = volume.get(key).and_then(Value::as_u64) {
                    lines.push(format!("{}  {}", t(label), memory_size(n)));
                }
            }
        } else {
            lines.push(t("space-hypothetical"));
        }
        for row in rows {
            let action = match row.get("target_mode").and_then(Value::as_str) {
                Some("verified") => "space-present",
                Some("repair") => "space-repair",
                Some("reconcile") => "space-reconcile",
                _ if same => "space-same",
                _ if unconfirmed => "space-unconfirmed",
                _ if row.get("proposed").and_then(Value::as_bool) == Some(true) => "space-consider",
                _ => "space-skip",
            };
            lines.push(format!(
                "{} {} {:.3} GB",
                t(action),
                safe(
                    row.get("content_id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                ),
                row.get("peak_bytes")
                    .and_then(Value::as_u64)
                    .unwrap_or_default() as f64
                    / 1e9
            ));
            if let Some(loss) = row.get("volume_loss").and_then(Value::as_str) {
                lines.push(t(match loss {
                    "shared_backing" => "shared-backing",
                    "shared_volume" => "space-shared-loss",
                    "unknown_backing" => "space-unknown-loss",
                    "either_volume" => "space-either-loss",
                    _ => "space-source-loss",
                }));
            }
        }
        recommendations(data, &mut lines);
        return lines.join("\n");
    }
    if let Some(rows) = data.get("outcomes").and_then(Value::as_array) {
        let kit = t(match data.get("recovery_kit").and_then(Value::as_str) {
            Some("missing") => "drill-kit-missing",
            Some("unverified") => "drill-kit-unverified",
            _ => "drill-kit-unreadable",
        });
        let mut report = std::iter::once(kit)
            .chain(rows.iter().map(|r| {
                format!(
                    "{}  {}",
                    safe(
                        r.get("model_id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                    ),
                    text(r)
                )
            }))
            .collect::<Vec<_>>()
            .join("\n");
        let steps = drill_next_steps(rows);
        if !steps.is_empty() {
            report.push_str("\n\n");
            report.push_str(&steps);
        }
        return report;
    }
    if let Some(eligible) = data.get("eligible_precision").and_then(Value::as_bool) {
        let matrix = data.get("importance_matrix").filter(|v| v.is_object());
        let mut lines = vec![t(if matrix.is_some() {
            "shrink-matrix-reviewed"
        } else if data.get("quantizer").is_some() {
            "shrink-quantizer-inventory"
        } else if eligible {
            "shrink-tool"
        } else if data.get("conversion_kit_verified").and_then(Value::as_bool) == Some(true) {
            "shrink-kit-verified"
        } else if data.get("input_kind").and_then(Value::as_str) == Some("safetensors") {
            "shrink-conversion"
        } else {
            "shrink-format"
        })];
        if let Some(proof) = matrix {
            for (key, label) in [
                ("model_sha256", "shrink-matrix-model-digest"),
                ("sha256", "shrink-matrix-digest"),
                ("private_sha256", "shrink-matrix-private-digest"),
            ] {
                if let Some(digest) = proof.get(key).and_then(Value::as_str) {
                    lines.push(format!("{}  {}", t(label), safe(digest)));
                }
            }
            lines.push(t(
                if proof.get("hashes_matched").and_then(Value::as_bool) == Some(true) {
                    "shrink-matrix-hashes-match"
                } else {
                    "shrink-matrix-hashes-absent"
                },
            ));
            if let Some(size) = proof.get("bytes").and_then(Value::as_u64) {
                lines.push(format!(
                    "{}  {}",
                    t("shrink-matrix-size"),
                    memory_size(size)
                ));
            }
            for (key, label) in [
                ("private_bytes", "shrink-matrix-private-size"),
                ("entries", "shrink-matrix-entries"),
                ("matched_tensors", "shrink-matrix-matched"),
                ("chunk_count", "shrink-matrix-chunks"),
                ("chunk_size", "shrink-matrix-chunk-size"),
            ] {
                if let Some(n) = proof.get(key).and_then(Value::as_u64) {
                    lines.push(format!("{}  {n}", t(label)));
                }
            }
        }
        if let (Some(version), Some(target)) = (
            data.pointer("/conversion_kit/release")
                .and_then(Value::as_str),
            data.pointer("/conversion_kit/target")
                .and_then(Value::as_str),
        ) {
            lines.push(format!("{version}  {target}"));
        }
        if let Some(tool) = data.get("quantizer") {
            if let (Some(version), Some(target)) = (
                tool.get("release").and_then(Value::as_str),
                tool.get("target").and_then(Value::as_str),
            ) {
                lines.push(format!("{}  {}", safe(version), safe(target)));
            }
            quantizer_qualification(&mut lines, tool);
            if tool.get("companion_sha256").is_some_and(Value::is_string) {
                lines.push(t("shrink-cache-pair"));
            } else if let (Some(verified), Some(peak)) = (
                tool.get("cache_verified").and_then(Value::as_bool),
                tool.get("cache_peak_bytes").and_then(Value::as_u64),
            ) {
                lines.push(t(if verified {
                    "cache-match"
                } else {
                    "shrink-cache-missing"
                }));
                lines.push(format!(
                    "{}  {}",
                    t("shrink-cache-space"),
                    memory_size(peak)
                ));
                if tool.get("imports_matched") == Some(&Value::Bool(true))
                    && let Some(staging) = tool.get("session_peak_bytes").and_then(Value::as_u64)
                    && let Some(count) = tool.get("startup_library_count").and_then(Value::as_u64)
                {
                    lines.push(format!("{}  {count}", t("shrink-stage-libraries")));
                    lines.push(format!(
                        "{}  {}",
                        t("shrink-stage-space"),
                        memory_size(staging)
                    ));
                    lines.push(t("shrink-stage-scope"));
                }
            }
        }
        for (key, label) in [
            ("original_bytes", "shrink-parent"),
            ("weight_bytes", "fit-weights"),
            ("budget_bytes", "space-budget"),
        ] {
            if let Some(n) = data.get(key).and_then(Value::as_u64) {
                lines.push(format!("{}  {}", t(label), memory_size(n)));
            }
        }
        if let Some(target) = data.get("target") {
            if let Some(n) = target.get("context").and_then(Value::as_u64) {
                lines.push(format!("{}  {n}", t("fit-context")));
            }
            let ceiling = target.get("weight_ceiling_bytes").and_then(Value::as_u64);
            if let Some(minimum) = target.get("minimum_layout_bytes").and_then(Value::as_u64) {
                lines.push(format!(
                    "{}  {}",
                    t("shrink-layout-minimum"),
                    memory_size(minimum)
                ));
                if ceiling.is_some_and(|limit| limit > 0 && limit < minimum) {
                    lines.push(t("shrink-layout-too-large"));
                }
            } else if target.get("minimum_layout_bytes") == Some(&Value::Null) {
                lines.push(t("shrink-layout-fixed"));
            }
            if ceiling == Some(0) {
                lines.push(t("shrink-no-budget"));
            } else {
                for (key, label) in [
                    ("memory_ceiling_bytes", "shrink-memory-limit"),
                    ("weight_ceiling_bytes", "shrink-weight-limit"),
                    ("retained_bytes", "shrink-retained"),
                    ("repair_at_ceiling_bytes", "shrink-repair-limit"),
                    ("peak_with_reserve_bytes", "shrink-seal-limit"),
                ] {
                    if let Some(n) = target.get(key).and_then(Value::as_u64) {
                        lines.push(format!("{}  {}", t(label), memory_size(n)))
                    }
                }
                if let Some(candidate) = data.get("candidate") {
                    lines.push(t("shrink-reviewed"));
                    for (key, label) in [
                        ("/estimate/weights_bytes", "shrink-actual"),
                        ("/estimate/minimum_bytes", "shrink-required"),
                        ("/repair_bytes", "shrink-repair-output"),
                        ("/peak_with_reserve_bytes", "shrink-seal-output"),
                    ] {
                        if let Some(n) = candidate.pointer(key).and_then(Value::as_u64) {
                            lines.push(format!("{}  {}", t(label), memory_size(n)));
                        }
                    }
                    if let Some(hash) = candidate.get("sha256").and_then(Value::as_str) {
                        lines.push(format!("SHA-256  {}", safe(hash)));
                    }
                    if let Some(id) = candidate.get("derived_model_id").and_then(Value::as_str) {
                        lines.push(format!("{}  {}", t("shrink-derived"), safe(id)));
                    }
                    if let Some(id) = candidate
                        .get("projected_content_id")
                        .and_then(Value::as_str)
                    {
                        lines.push(format!("{}  {}", t("shrink-projected"), safe(id)));
                    }
                } else {
                    lines.push(t("shrink-unmeasured"));
                }
            }
        } else if eligible {
            lines.push(t("shrink-unknown"))
        }
        return lines.join("\n");
    }
    if let Some(route) = data.get("routing") {
        let mut lines = vec![t("serve-preview")];
        if route.get("context_warning").and_then(Value::as_bool) == Some(true) {
            lines.push(t("serve-short"));
        }
        if let Some(check) = data.get("inspection") {
            lines.push(text(check));
        }
        lines.push(safe_json(route));
        return lines.join("\n");
    }
    if data.get("runtime_verified").is_some() && data.get("task_count").is_some() {
        let mut lines = vec![t("compare-preview")];
        for key in [
            "model_count",
            "eligible_count",
            "task_count",
            "repeat",
            "generations",
            "max_output_tokens",
        ] {
            if let Some(n) = data.get(key).and_then(Value::as_u64) {
                lines.push(format!("{}  {n}", t(key)))
            }
        }
        if let Some(found) = data.get("inventory_match").and_then(Value::as_bool) {
            lines.push(t(if found {
                "compare-runtime-found"
            } else {
                "helper-runtime-missing"
            }));
        }
        return lines.join("\n");
    }
    if data.get("external").and_then(Value::as_bool) == Some(true)
        && data.get("execution") == Some(&Value::Bool(false))
    {
        let mut lines = vec![t("ask-external")];
        for (field, label) in [
            ("provider", "ask-client"),
            ("client_version", "ask-client-version"),
        ] {
            if let Some(value) = data.get(field).and_then(Value::as_str) {
                lines.push(format!("{}  {}", t(label), safe(value)));
            }
        }
        lines.push(t("ask-recipient-unknown"));
        lines.push(t("ask-review-turn"));
        if data.get("offline").and_then(Value::as_bool) == Some(true) {
            lines.push(t("ask-offline"));
        }
        if data.get("inventory").and_then(Value::as_bool) == Some(true) {
            lines.push(t("ask-inventory"));
        }
        if let Some(items) = data.get("permitted").and_then(Value::as_array) {
            for item in items.iter().filter_map(Value::as_str) {
                lines.push(format!("{}  {}", t("ask-permit"), safe(item)));
            }
        }
        return lines.join("\n");
    }
    if let Some(recipient) = data.get("recipient").and_then(Value::as_str)
        && data.get("provider").is_some()
    {
        let mut lines = vec![
            format!(
                "{}  {}",
                t(if data.get("external") == Some(&Value::Bool(true)) {
                    "ask-remote"
                } else {
                    "ask-target"
                }),
                safe(recipient)
            ),
            format!(
                "{}  {}",
                t("ask-selected"),
                safe(
                    data.get("model")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                )
            ),
            t("ask-trust"),
        ];
        if data.get("inventory").and_then(Value::as_bool) == Some(true) {
            let permitted = data.get("permitted").and_then(Value::as_array);
            lines.push(t(match permitted.map(Vec::as_slice) {
                Some([action]) if action == "list_models" => "ask-models-only",
                Some([action]) if action == "list_drives" => "ask-drives-only",
                Some([action]) if action == "plan_save" => "ask-cached-save-only",
                _ => "ask-inventory",
            }))
        }
        if let Some(actions) = data.get("inspections").and_then(Value::as_array) {
            for inspection in actions {
                if let Some(action) = inspection.get("action").and_then(Value::as_str) {
                    lines.push(format!("{}  {}", t("ask-read"), safe(action)));
                }
                if let Some(result) = inspection.get("result")
                    && result.get("preview_only").and_then(Value::as_bool) == Some(true)
                {
                    lines.push(t("ask-plan"));
                    lines.push(safe_json(result));
                }
            }
        }
        if data.get("step_limit").and_then(Value::as_bool) == Some(true) {
            lines.push(t("ask-limit"));
            if let Some(summary) = data.get("summary") {
                for (key, label) in [
                    ("completed_inspections", "ask-completed"),
                    ("rejected_replies", "ask-rejected"),
                    ("approval_previews", "ask-approval-count"),
                    ("blocked_previews", "ask-blocked-count"),
                ] {
                    if let Some(count) = summary.get(key).and_then(Value::as_u64).filter(|n| *n > 0)
                    {
                        lines.push(format!("{}  {count}", t(label)));
                    }
                }
            }
            if let Some(next) = data.get("next").and_then(Value::as_array) {
                for command in next.iter().filter_map(Value::as_str) {
                    lines.push(format!("{}  {}", t("try-command"), safe(command)));
                }
            }
        }
        if data.get("disclosed").and_then(Value::as_bool) == Some(false)
            && let Some(actions) = data.get("permitted").and_then(Value::as_array)
        {
            for name in actions.iter().filter_map(Value::as_str) {
                lines.push(format!("{}  {}", t("ask-permit"), safe(name)))
            }
            if let Some(first) = data.get("first_actions").and_then(Value::as_array) {
                lines.push(first_checks(
                    first.iter().filter_map(Value::as_str),
                    actions.len() > 1,
                ));
            }
        }
        for key in ["answer", "question"] {
            if let Some(text) = data
                .get("reply")
                .and_then(|v| v.get(key))
                .and_then(Value::as_str)
            {
                lines.push(format!("{}  {}", t("ask-generated"), safe(text)));
            }
        }
        return lines.join("\n");
    }
    if data.get("provider").is_some() && data.get("qualified") == Some(&Value::Bool(false)) {
        let mut lines = vec![t("ask-unavailable")];
        if let Some(report) = data.pointer("/helper/evaluation") {
            lines.push(t("helper-reviewed"));
            if let Some(results) = report.get("results").and_then(Value::as_array) {
                for item in results {
                    if let (Some(hash), Some(count)) = (
                        item.get("content_sha256").and_then(Value::as_str),
                        item.get("consecutive_passes").and_then(Value::as_u64),
                    ) {
                        lines.push(safe(hash));
                        lines.push(format!("{}  {count}", t("helper-streak")));
                        show_helper_runs(&mut lines, item);
                    }
                }
            }
            if let Some(hash) = report.get("ranked_first").and_then(Value::as_str) {
                lines.push(t("helper-first"));
                lines.push(safe(hash));
                lines.push(t(
                    match report.pointer("/local/runtime").and_then(Value::as_str) {
                        Some("manifest_match") => "helper-runtime-match",
                        Some("manifest_mismatch") => "helper-runtime-mismatch",
                        Some("missing") => "helper-runtime-missing",
                        _ => "helper-runtime-unchecked",
                    },
                ));
            } else {
                lines.push(t("helper-none"));
            }
        }
        if let Some(items) = data
            .pointer("/helper/inventory/candidates")
            .and_then(Value::as_array)
        {
            lines.push(t("helper-limits"));
            for item in items {
                if let (Some(path), Some(n)) = (
                    item.get("path").and_then(Value::as_str),
                    item.get("weight_bytes").and_then(Value::as_u64),
                ) {
                    lines.push(format!("{}  {:.2} GB", safe(path), n as f64 / 1e9));
                    if item.get("pinned_entry_verified") == Some(&Value::Bool(true)) {
                        lines.push(t("helper-entry"));
                        continue;
                    }
                    if item.get("weight_verified_locally") == Some(&Value::Bool(true)) {
                        lines.push(t("helper-archive"));
                    }
                    for (field, label) in [
                        ("minimum_free_bytes", "helper-minimum"),
                        ("minimum_shortfall_bytes", "helper-shortfall"),
                    ] {
                        if let Some(bytes) =
                            item.get(field).and_then(Value::as_u64).filter(|n| *n > 0)
                        {
                            lines.push(format!("{}  {}", t(label), memory_size(bytes)));
                        }
                    }
                    if let Some(args) = item.get("save_preview").and_then(Value::as_array) {
                        lines.push(t("helper-preview-command"));
                        lines.push(
                            args.iter()
                                .filter_map(Value::as_str)
                                .map(safe)
                                .collect::<Vec<_>>()
                                .join(" "),
                        );
                    }
                }
            }
        }
        return lines.join("\n");
    }
    if data.get("installed").is_some() {
        let mut lines = vec![safe(
            data.get("client")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        )];
        if let Some(args) = data.get("arguments").and_then(Value::as_array) {
            lines.extend(args.iter().filter_map(Value::as_str).map(safe));
        }
        return lines.join(" ");
    }
    if let Some(tag) = data.get("ollama_tag").and_then(Value::as_str) {
        return format!("{}  {}", t("ollama-import-done"), safe(tag));
    }
    if let Some(provider) = data.get("provider").filter(|v| v.is_object()) {
        let matched = provider.get("weight_match").and_then(Value::as_bool);
        let mut rows = vec![t(match matched {
            Some(true) => "provider-match",
            Some(false) => "provider-mismatch",
            None => "provider-unchecked",
        })];
        if provider.get("requires_drive") == Some(&Value::Bool(true)) {
            rows.push(t("provider-link"));
        }
        if let Some(n) = provider.get("weight_copy_bytes").and_then(Value::as_u64) {
            rows.push(format!("{}  {}", t("provider-cost"), memory_size(n)));
        }
        if let Some(version) = provider.get("tested_cli_version").and_then(Value::as_str) {
            rows.push(format!("{}  {}", t("provider-tested-cli"), safe(version)));
            rows.push(t("provider-tested-preview"));
        } else {
            rows.push(t("provider-preview"));
        }
        rows.push(history_preference(
            data.get("history").and_then(Value::as_bool),
        ));
        return rows.join("\n");
    }
    if data.get("execution") == Some(&Value::Bool(true)) {
        let label = match data.get("status").and_then(Value::as_str) {
            Some("chat_passed") => Some("drill-chat-passed"),
            Some("chat_failed") => Some("drill-chat-failed"),
            _ => None,
        };
        if let Some(label) = label {
            let mut message = t(label);
            if let (Some(tokens), Some(rate)) = (
                data.pointer("/measurement/visible_tokens")
                    .and_then(Value::as_u64),
                data.pointer("/measurement/measured_millitokens_per_second")
                    .and_then(Value::as_u64),
            ) {
                message.push_str(&format!(
                    "\n{}  {tokens}\n{}  {rate}",
                    t("diagnostic-tokens"),
                    t("diagnostic-rate")
                ));
            }
            return message;
        }
    }
    // Portable engine inventories also forbid execution. Render their
    // individual rows below instead of treating them as a run refusal.
    if data.get("execution") == Some(&Value::Bool(false))
        && !data.get("engine_versions").is_some_and(Value::is_array)
        && !(data.get("estimates").is_some_and(Value::is_array)
            && data.get("runtime_inventory").is_some_and(Value::is_object))
    {
        let message = t(match data.get("status").and_then(Value::as_str) {
            Some("failed_verification") => "damaged",
            Some("identity_unconfirmed") => "drill-identity",
            Some("archive_only") => "run-archive",
            Some("incomplete") => "run-incomplete",
            Some("too_large") => "fit-large",
            Some("missing_runtime") => "run-runtime",
            Some("runtime_verification_failed") => "run-runtime-failed",
            Some("runtime_checks_pending") => "run-runtime-pending",
            _ => "unsupported",
        });
        let mut message = match (
            data.pointer("/runtime/version").and_then(Value::as_str),
            data.pointer("/runtime/target").and_then(Value::as_str),
        ) {
            (Some(v), Some(target)) => format!("{}  {}\n{message}", safe(v), safe(target)),
            _ => message,
        };
        if let Some(runtime) = data.get("runtime") {
            runtime_qualification(&mut message, runtime);
        }
        if let (Some(hash), Some(count), Some(bytes)) = (
            data.pointer("/inputs/inputs_sha256")
                .and_then(Value::as_str),
            data.pointer("/inputs/weight_files").and_then(Value::as_u64),
            data.pointer("/inputs/weight_bytes").and_then(Value::as_u64),
        ) {
            message.push_str(&format!(
                "\n{}  {count}\n{}  {bytes}\n{}\n{}",
                t("run-weight-count"),
                t("run-weight-size"),
                t("run-input-digest"),
                safe(hash)
            ));
        }
        if let Some(hash) = data
            .pointer("/inputs/template_sha256")
            .and_then(Value::as_str)
        {
            message.push_str(&format!("\n{}\n{}", t("run-template-digest"), safe(hash)));
        }
        if let Some(context) = data.pointer("/inputs/context").and_then(Value::as_u64) {
            message.push_str(&format!("\n{}  {context}", t("fit-context")));
        }
        if let Some(sample) = data.get("drive_read") {
            drive_summary(&mut message, sample);
        }
        if let Some(runtime) = data.get("runtime") {
            if let (Some(hash), Some(count), Some(bytes)) = (
                runtime.get("server_sha256").and_then(Value::as_str),
                runtime.get("library_count").and_then(Value::as_u64),
                runtime.get("code_bytes").and_then(Value::as_u64),
            ) {
                message.push_str(&format!(
                    "\n{}\n{}\n{}  {count}\n{}  {bytes}",
                    t("run-server-hash"),
                    safe(hash),
                    t("run-library-count"),
                    t("run-code-size")
                ));
            }
            if let Some(required) = runtime
                .get("required_library_count")
                .and_then(Value::as_u64)
            {
                message.push_str(&format!("\n{}  {required}", t("run-required-libraries")));
            }
            cache_summary(&mut message, runtime, "cache_verified");
            if runtime.get("generated_text") == Some(&Value::Bool(true)) {
                message.push_str(&format!("\n{}", t("run-generated-text")));
                previous_generation(&mut message, runtime);
            }
        }
        return match data.get("history").and_then(Value::as_bool) {
            Some(flag) => format!("{message}\n{}", history_preference(Some(flag))),
            None => message,
        };
    }
    if data.get("quick") == Some(&Value::Bool(true)) {
        let mut lines = vec![];
        if data.get("incomplete_scan") == Some(&Value::Bool(true)) {
            lines.push(t("incomplete-scan"));
        }
        let label = match data.get("status").and_then(Value::as_str) {
            Some("recent") => t("quick-match"),
            Some("changed") => t("quick-change"),
            Some("never_checked") | None => t("quick-unknown"),
            Some(status) => t(&format!("health-{status}")),
        };
        lines.push(label);
        if data.get("status").and_then(Value::as_str) == Some("unconfirmed")
            && data.get("last_full").is_some_and(Value::is_null)
        {
            lines.push(t("quick-unknown"));
        }
        lines.extend(full_date(data));
        return lines.join("\n");
    }
    if let Some(rows) = data.get("devices").and_then(Value::as_array) {
        let mut lines = vec![t("fit-listed")];
        for row in rows {
            if let (Some(id), Some(total), Some(free)) = (
                row.get("id").and_then(Value::as_str),
                row.get("total_bytes").and_then(Value::as_u64),
                row.get("free_bytes").and_then(Value::as_u64),
            ) {
                lines.push(format!(
                    "{}  {}  {}  {}  {}",
                    safe(id),
                    t("fit-listed-total"),
                    memory_size(total),
                    t("fit-listed-free"),
                    memory_size(free)
                ));
            }
        }
        return lines.join("\n");
    }
    if let Some(rows) = data.get("estimates").and_then(Value::as_array) {
        let mut out = t("fit-estimate");
        if let Some(id) = data.get("supplied_device").and_then(Value::as_str) {
            out.push_str(&format!("\n{}  {}", t("fit-listed-local"), safe(id)));
        } else if data.get("hypothetical").and_then(Value::as_bool) == Some(true) {
            out.push_str(&format!("\n{}", t("fit-hypothetical")));
        }
        if let Some(profile) = data
            .pointer("/hardware/graphics_profile")
            .and_then(Value::as_str)
        {
            let label = match profile {
                "desktop" => "fit-desktop-card",
                "laptop" => "fit-laptop-card",
                "integrated" => "fit-integrated-card",
                _ => "fit-explicit-card",
            };
            out.push_str(&format!("\n{}", t(label)));
            for (field, key) in [
                ("graphics_bytes", "fit-card-size"),
                ("graphics_free_bytes", "fit-card-free"),
            ] {
                if let Some(bytes) = data
                    .get("hardware")
                    .and_then(|h| h.get(field))
                    .and_then(Value::as_u64)
                    && profile != "integrated"
                {
                    out.push_str(&format!("\n{}  {}", t(key), memory_size(bytes)));
                }
            }
        }
        if rows.is_empty() {
            out.push_str(&format!("\n{}", t("empty")));
        }
        for row in rows {
            for field in ["name", "variant"] {
                if let Some(value) = row.get(field).and_then(Value::as_str) {
                    out.push_str(&format!("\n{}", safe(value)));
                }
            }
            if let Some(id) = row.get("model_id").and_then(Value::as_str) {
                out.push_str(&format!("\n{}  {}", t("copy-id"), safe(id)));
            }
            let state = match row.get("chat_input").and_then(Value::as_str) {
                Some("archive_only") => "fit-archive",
                Some("incomplete") => "fit-incomplete",
                Some("declared") => "fit-declared",
                _ => "fit-unconfirmed",
            };
            out.push_str(&format!("\n{}", t(state)));
            for (field, label) in [
                ("weight_files", "fit-weight-files"),
                ("auxiliary_files", "fit-aux-files"),
            ] {
                if let Some(n) = row.get(field).and_then(Value::as_u64).filter(|n| *n > 0) {
                    out.push_str(&format!("\n{}  {n}", t(label)));
                }
            }
            if let Some(limit) = row.get("context_exceeded") {
                out.push_str(&format!(
                    "\n{} {}\n{} {}",
                    t("fit-requested"),
                    limit["requested"],
                    t("fit-maximum"),
                    limit["maximum"]
                ));
                continue;
            }
            let Some(e) = row.get("estimate").filter(|v| v.is_object()) else {
                out.push_str(&format!("\n{}", t("fit-unknown")));
                continue;
            };
            let key = match e.get("rating").and_then(Value::as_str) {
                Some("too_large") => "fit-large",
                _ if e.get("qualified") == Some(&Value::Bool(true)) => "fit-qualified",
                Some("graphics") => "fit-graphics",
                Some("system") => "fit-system",
                _ => "fit-unknown",
            };
            out.push_str(&format!("\n{}", t(key)));
            let shared = data.pointer("/hardware/unified").and_then(Value::as_bool) == Some(true);
            for (key, label) in [
                ("minimum_bytes", "fit-memory"),
                ("weights_bytes", "fit-weights"),
                ("auxiliary_bytes", "fit-aux"),
                ("kv_bytes", "fit-cache"),
                ("usable_system_bytes", "fit-system-budget"),
                (
                    "usable_graphics_bytes",
                    if shared {
                        "fit-shared"
                    } else {
                        "fit-dedicated"
                    },
                ),
                ("shortfall_bytes", "fit-shortfall"),
            ] {
                if let Some(n) = e.get(key).and_then(Value::as_u64)
                    && (n > 0 || key == "usable_system_bytes")
                {
                    out.push_str(&format!("\n{}  {}", t(label), memory_size(n)));
                }
            }
            if shared {
                out.push_str(&format!("\n{}", t("fit-unified")));
            } else if data.pointer("/hardware/graphics_bytes") == Some(&Value::from(0)) {
                out.push_str(&format!("\n{}", t("fit-no-gpu")));
            }
            if key == "fit-large" && e.get("qualified") == Some(&Value::Bool(true)) {
                out.push_str(&format!("\n{}", t("fit-qualified")));
            }
            if let Some(n) = e.get("context").and_then(Value::as_u64) {
                out.push_str(&format!("\n{}  {n}", t("fit-context")));
            }
            if let Some(n) = e.get("shorter_context").and_then(Value::as_u64) {
                out.push_str(&format!("\n{}  {n}", t("fit-shorter")));
            }
            if let Some(other) = row.get("smaller_model")
                && let (Some(name), Some(id), Some(context), Some(bytes)) = (
                    other.get("name").and_then(Value::as_str),
                    other.get("model_id").and_then(Value::as_str),
                    other.get("context").and_then(Value::as_u64),
                    other.get("minimum_bytes").and_then(Value::as_u64),
                )
            {
                out.push_str(&format!(
                    "\n{}  {}\n{}  {}\n{}\nrlq fit {} --context {context}",
                    t("fit-alternative"),
                    safe(name),
                    t("fit-memory"),
                    memory_size(bytes),
                    t("fit-local-review"),
                    safe(id)
                ));
            }
        }
        if let Some(inventory) = data.get("runtime_inventory")
            && inventory
                .get("engine_versions")
                .is_some_and(Value::is_array)
            && inventory.get("estimates").is_none()
            && inventory.get("metadata_only") == Some(&Value::Bool(false))
            && inventory.get("execution") == Some(&Value::Bool(false))
        {
            out.push_str(&format!("\n\n{}", text(inventory)));
        }
        return out;
    }
    if let Some(rows) = data.get("engine_versions").and_then(Value::as_array) {
        let mut out = t(if rows.is_empty() {
            "engines-none"
        } else {
            "engines-unverified"
        });
        let metadata = data.get("metadata_only") == Some(&Value::Bool(true));
        let signed_portable = data.get("metadata_only") == Some(&Value::Bool(false))
            && data.get("execution") == Some(&Value::Bool(false));
        let recovery = |record: &Value| {
            t(
                match record.get("recovery_verified").and_then(Value::as_bool) {
                    Some(true) => "engine-recovery-checked",
                    Some(false) => "engine-recovery-absent",
                    None => "engine-recovery-unknown",
                },
            )
        };
        if signed_portable {
            out.push_str(&format!(
                "\n{}\n{}",
                t("engine-offline-boundary"),
                t("engine-platform-boundary")
            ));
        }
        if metadata {
            out.push_str(&format!("\n{}", t("engine-folder-only")));
        }
        for row in rows {
            if let Some(tag) = row.get("version").and_then(Value::as_str) {
                out.push_str(&format!("\n{}", safe(tag)));
            }
            if metadata {
                if let Some(targets) = row.get("directories").and_then(Value::as_array) {
                    for target in targets.iter().filter_map(Value::as_str) {
                        out.push_str(&format!("\n{}  {}", t("engine-target"), safe(target)));
                    }
                }
                if row.get("source_present") == Some(&Value::Bool(true)) {
                    out.push_str(&format!("\n{}", t("engine-source-records")));
                }
                continue;
            }
            if signed_portable {
                let summary = match row.get("platform_engine").and_then(Value::as_str) {
                    Some("same_platform") => "engine-platform-present",
                    Some("absent") => "engine-platform-absent",
                    _ => "engine-platform-unknown",
                };
                out.push_str(&format!("\n{}", t(summary)));
            }
            if signed_portable && let Some(source) = row.get("source").filter(|v| v.is_object()) {
                out.push_str(&format!(
                    "\n{}\n{}",
                    t("engine-offline-source"),
                    recovery(source)
                ));
            }
            if row.get("source_commit_matched") == Some(&Value::Bool(true)) {
                out.push_str(&format!("\n{}", t("engine-source-matched")));
            }
            if let Some(items) = row.get("inventories").and_then(Value::as_array) {
                for item in items {
                    if let Some(target) = item.get("target").and_then(Value::as_str) {
                        out.push_str(&format!("\n{}  {}", safe(target), t("engines-payload")));
                        if signed_portable {
                            out.push_str(&format!("\n{}", recovery(item)));
                            if item.get("runtime_companion") == Some(&Value::Bool(true)) {
                                out.push_str(&format!("\n{}", t("engine-platform-companion")));
                            }
                            let platform = match item.get("platform_match").and_then(Value::as_str)
                            {
                                Some("same_platform") => "engine-target-platform",
                                Some("different_os") => "engine-target-os",
                                Some("different_arch") => "engine-target-arch",
                                _ => "engine-target-unknown",
                            };
                            out.push_str(&format!("\n{}", t(platform)));
                            if let Some(minimum) = item.get("minimum_os").and_then(Value::as_str) {
                                out.push_str(&format!(
                                    "\n{}  {}",
                                    t("engine-minimum-os"),
                                    safe(minimum)
                                ));
                            }
                            if let Some(digest) =
                                item.get("manifest_sha256").and_then(Value::as_str)
                            {
                                out.push_str(&format!(
                                    "\n{}  {}",
                                    t("engine-offline-manifest"),
                                    safe(digest)
                                ));
                            }
                        } else if let Some(comparison) =
                            item.get("release_comparison").and_then(Value::as_str)
                        {
                            let label = match comparison {
                                "sha256_matched" => "engine-checksum-matched",
                                "no_digest" => "engine-checksum-absent",
                                _ => "engine-unlisted",
                            };
                            out.push_str(&format!("\n{}", t(label)));
                        }
                        let status = match item.get("static_dependencies").and_then(Value::as_str) {
                            Some("matched") => "engine-imports-match",
                            Some("unresolved") => "engine-imports-unresolved",
                            _ => "engine-imports-unsupported",
                        };
                        out.push_str(&format!("\n{}", t(status)));
                        if !signed_portable {
                            cache_summary(&mut out, item, "cache_present");
                        }
                        if item.get("publisher_digest") != Some(&Value::Bool(true)) {
                            out.push_str(&format!("\n{}", t("engines-no-digest")));
                        }
                    }
                }
            }
        }
        if let Some(kits) = data.get("conversion_kits").and_then(Value::as_array) {
            for kit in kits {
                let (Some(release), Some(target)) = (
                    kit.get("release").and_then(Value::as_str),
                    kit.get("target").and_then(Value::as_str),
                ) else {
                    continue;
                };
                out.push_str(&format!(
                    "\n{}  {}  {}",
                    t("conversion-title"),
                    safe(release),
                    safe(target)
                ));
                if let Some(version) = kit.pointer("/evidence/python").and_then(Value::as_str)
                    && kit.pointer("/evidence/recovery_verified") == Some(&Value::Bool(true))
                {
                    out.push_str(&format!(
                        "\n{}  {}\n{}",
                        t("conversion-python"),
                        safe(version),
                        t("conversion-verified")
                    ));
                } else {
                    out.push_str(&format!(
                        "\n{}",
                        t(if kit.get("source_present") == Some(&Value::Bool(false)) {
                            "conversion-missing"
                        } else {
                            "conversion-unchecked"
                        })
                    ));
                }
            }
        }
        if let Some(pending) = data.get("pending_removals").and_then(Value::as_array) {
            for version in pending.iter().filter_map(Value::as_str) {
                out.push_str(&format!(
                    "\n{}  {}",
                    safe(version),
                    t("engine-removal-pending")
                ));
            }
        }
        if let Some(tag) = data.pointer("/latest/tag").and_then(Value::as_str) {
            let label = if data.pointer("/latest/standard/complete") == Some(&Value::Bool(true)) {
                "engines-candidate"
            } else {
                "engines-incomplete"
            };
            out.push_str(&format!("\n{}  {}", safe(tag), t(label)));
            for (field, message) in [
                ("missing", "engines-unavailable"),
                ("without_digest", "engines-no-digest"),
            ] {
                if let Some(targets) = data
                    .pointer(&format!("/latest/extended/{field}"))
                    .and_then(Value::as_array)
                {
                    for target in targets.iter().filter_map(Value::as_str) {
                        out.push_str(&format!("\n{}  {}", safe(target), t(message)));
                    }
                }
            }
        }
        return out;
    }
    if let Some(map) = data.get("drives").and_then(Value::as_object) {
        let mut out = String::new();
        show_drives(&mut out, map);
        show_checks(&mut out, data);
        return out;
    }
    if let Some(rows) = data.get("backup_checks").and_then(Value::as_array) {
        let mut out = t(if data.get("same_volume") == Some(&Value::Bool(true)) {
            "same-volume"
        } else if data.get("shared_backing_detected") == Some(&Value::Bool(true)) {
            "shared-backing"
        } else if data.get("independence_confirmed") == Some(&Value::Bool(true)) {
            "separate-disks"
        } else {
            "independence"
        });
        for (key, label) in [
            ("source_vault", "source-id"),
            ("backup_vault", "backup-peer"),
        ] {
            if let Some(id) = data.get(key).and_then(Value::as_str) {
                out.push_str(&format!("\n{}  {}", t(label), safe(id)))
            }
        }
        for row in rows {
            if let Some(id) = row.get("model_id").and_then(Value::as_str) {
                out.push_str(&format!("\n{}", safe(id)));
                for (key, label) in [("source", "backup-original"), ("backup", "backup-copy")] {
                    if let Some(state) = row.get(key).and_then(Value::as_str) {
                        out.push_str(&format!(
                            "\n  {}  {}",
                            t(label),
                            t(&format!("backup-state-{state}"))
                        ))
                    }
                }
            }
        }
        if let Some(peers) = data.get("additional_backups").and_then(Value::as_array) {
            for peer in peers {
                out.push_str(&format!("\n\n{}", text(peer)));
            }
        }
        if let Some(counts) = data.get("copy_counts").and_then(Value::as_array) {
            for row in counts {
                if let Some(content) = row.get("content_id").and_then(Value::as_str) {
                    out.push_str(&format!("\n\n{}  {}", t("backup-content"), safe(content)));
                }
                if let Some(ids) = row.get("model_ids").and_then(Value::as_array) {
                    for id in ids.iter().filter_map(Value::as_str) {
                        out.push_str(&format!("\n  {}", safe(id)));
                    }
                }
                for (key, label) in [
                    ("verified_vaults", "backup-verified-vaults"),
                    ("independent_copies", "backup-independent"),
                    ("copy_goal", "copy-goal"),
                    ("goal_shortfall", "backup-shortfall"),
                ] {
                    if let Some(n) = row.get(key).and_then(Value::as_u64) {
                        out.push_str(&format!("\n  {}  {n}", t(label)));
                    }
                }
                if row.get("at_risk") == Some(&Value::Bool(true)) {
                    out.push_str(&format!("\n  {}", t("risk-copy")));
                }
            }
        }
        return out;
    }
    if let Some(models) = data.get("models").and_then(Value::as_array) {
        let mut out = if data.get("offline") == Some(&Value::Bool(true)) {
            t("offline-list")
        } else if models.is_empty() {
            t("empty")
        } else {
            t("independence")
        };
        if data.get("metadata_only") == Some(&Value::Bool(true)) {
            out.push_str(&format!("\n{}", t("metadata-only")));
        }
        if let Some(signer) = data.get("unconfirmed_fingerprint").and_then(Value::as_str) {
            out.push_str(&format!(
                "\n{}\n{}  {}",
                t("unconfirmed"),
                t("engine-signer"),
                safe(signer)
            ));
        }
        if let Some(count) = model_count(models.len()) {
            out.push_str(&format!("\n{count}"));
        }
        if let Some(report) = data.get("journal") {
            for warning in journal_warnings(report) {
                out.push_str(&format!("\n{warning}"));
            }
        }
        if let Some(staging) = data.get("staging") {
            if staging.get("incomplete") == Some(&Value::Bool(true)) {
                out.push_str(&format!("\n{}", t("staging-incomplete")));
            }
            if let (Some(folders), Some(files)) = (
                staging.get("folders").and_then(Value::as_u64),
                staging.get("files").and_then(Value::as_u64),
            ) && (folders > 0 || files > 0)
            {
                out.push_str(&format!(
                    "\n{}  {folders}\n{}  {files}\n{}",
                    t("staging-folders"),
                    t("staging-files"),
                    t("staging-keep")
                ));
            }
        }
        if let Some(jobs) = data.get("unfinished").and_then(Value::as_array) {
            for job in jobs {
                let label = match job.get("action").and_then(Value::as_str) {
                    Some("download") => "resume-download",
                    Some("copy") => "resume-copy",
                    Some("save") => "resume-save",
                    Some("delete") => "delete-residual",
                    Some("staging") => "staging-residual",
                    _ => "unfinished-hint",
                };
                if let Some(id) = job.get("operation_id").and_then(Value::as_str) {
                    out.push_str(&format!("\n{}  {}", t(label), safe(id)));
                }
            }
        }
        let mut states = std::collections::BTreeMap::new();
        if let Some(groups) = data.get("protection").and_then(Value::as_array) {
            for g in groups {
                if let Some(entries) = g.get("current_models").and_then(Value::as_array) {
                    for e in entries {
                        if let (Some(id), Some(status)) = (
                            e.get("model_id").and_then(Value::as_str),
                            e.get("status").and_then(Value::as_str),
                        ) {
                            states.insert(
                                id,
                                (
                                    status,
                                    g.get("copy_goal").and_then(Value::as_u64),
                                    e.get("incomplete_scan") == Some(&Value::Bool(true)),
                                    full_date(e),
                                ),
                            );
                        }
                    }
                }
            }
        }
        for m in models {
            if let (Some(name), Some(id), Some(size)) = (
                m.get("name").and_then(Value::as_str),
                m.get("id").and_then(Value::as_str),
                m.get("total_bytes").and_then(Value::as_u64),
            ) {
                out.push_str(&format!(
                    "\n{}  {:.2} MB\n  {}",
                    safe(
                        m.get("content_id")
                            .and_then(Value::as_str)
                            .and_then(|key| data.get("model_names")?.get(key)?.as_str())
                            .unwrap_or(name)
                    ),
                    size as f64 / 1e6,
                    safe(id)
                ));
                if let Some(facts) = data
                    .get("evidence")
                    .and_then(|v| v.get(id))
                    .and_then(|v| serde_json::from_value::<FileEvidence>(v.clone()).ok())
                {
                    out.push_str(&format!("\n{}", evidence_text(&facts)));
                }
                if m.get("content_id")
                    .and_then(Value::as_str)
                    .and_then(|key| data.get("high")?.get(key)?.as_bool())
                    == Some(true)
                {
                    out.push_str(&format!("\n  {}", t("high-priority")));
                }
                if let Some((status, goal, interrupted, last_full)) = states.get(id) {
                    if let Some(date) = last_full {
                        out.push_str(&format!("\n  {date}"));
                    }
                    if *interrupted {
                        out.push_str(&format!("\n  {}", t("incomplete-scan")));
                    }
                    if let Some(count) = goal {
                        out.push_str(&format!("\n  {}  {count}", t("copy-goal")));
                    }
                    out.push_str(&format!("\n  {}", t(&format!("health-{status}"))));
                }
            }
        }
        if let Some(map) = data.get("remembered").and_then(Value::as_object) {
            out.push('\n');
            show_drives(&mut out, map);
        }
        show_checks(&mut out, data);
        return out;
    }
    let prefix = match data.get("intact").and_then(Value::as_bool) {
        Some(true) => t("intact"),
        Some(false) => t("damaged"),
        None if data.get("operation_id").is_some() => t("done"),
        _ => String::new(),
    };
    format!("{}\n{}", prefix, safe_json(data))
}
fn safe_json(data: &Value) -> String {
    serde_json::to_string_pretty(data)
        .unwrap_or_default()
        .lines()
        .map(safe)
        .collect::<Vec<_>>()
        .join("\n")
}
fn success(action: &str, data: Value, warnings: &[String]) -> Value {
    json!({"schema":1,"action":action,"ok":true,"data":data,"warnings":warnings})
}

#[cfg(any(windows, test))]
fn windows_engines(o: &Options) -> Result<(u8, Value)> {
    let Some(Cmd::Engines {
        action: EngineCmd::List {
            check: false,
            verify_key,
        },
    }) = &o.command
    else {
        return Err(Fault::Invalid);
    };
    if o.yes || o.permanently || o.dry_run || o.apply_plan.is_some() || o.kit.is_some() {
        return Err(Fault::Invalid);
    }
    let root = o.vault.as_deref().ok_or(Fault::Invalid)?;
    let data = match verify_key {
        Some(key) => portable_verified_engines(root, key)?,
        None => portable_engines(root)?,
    };
    Ok((0, success("engines.list", data, &[])))
}

#[test]
fn portable_platform_summary_distinguishes_companions_from_engines() {
    for (host, summary, target, label, companion) in [
        (
            "same_platform",
            "engine-platform-present",
            "same_platform",
            "engine-target-platform",
            false,
        ),
        (
            "absent",
            "engine-platform-absent",
            "same_platform",
            "engine-target-platform",
            true,
        ),
        (
            "absent",
            "engine-platform-absent",
            "different_os",
            "engine-target-os",
            false,
        ),
        (
            "absent",
            "engine-platform-absent",
            "different_arch",
            "engine-target-arch",
            false,
        ),
        (
            "unknown",
            "engine-platform-unknown",
            "unknown",
            "engine-target-unknown",
            false,
        ),
    ] {
        let report = json!({"metadata_only":false,"execution":false,"engine_versions":[{
            "version":"v1.2.3","platform_engine":host,"inventories":[{
                "target":if companion {"windows-x64-cudart"} else {"windows-x64-cpu"},
                "minimum_os":"Windows 10\nexample","platform_match":target,
                "runtime_companion":companion,"execution":false
            }]
        }]});
        let text = output(&success("engines.list", report, &[]), false, false);
        for key in [
            "engine-platform-boundary",
            "engine-offline-boundary",
            summary,
            label,
        ] {
            assert!(text.contains(&t(key)));
        }
        assert!(text.contains(&format!(
            r"{}  Windows 10\u000aexample",
            t("engine-minimum-os")
        )));
        assert_eq!(text.contains(&t("engine-platform-companion")), companion);
        assert_eq!(
            text.contains(&t("engine-platform-present")),
            host == "same_platform"
        );
    }
}

#[test]
fn portable_engine_listing_rejects_network_or_mutation() -> Result<()> {
    for flags in [
        &[][..],
        &["--vault", "missing", "--check"],
        &["--vault", "missing", "--verify-key", "key", "--check"],
        &["--vault", "missing", "--yes"],
        &["--vault", "missing", "--permanently"],
        &["--vault", "missing", "--dry-run"],
        &["--vault", "missing", "--kit", "kit", "--kit-key", "key"],
    ] {
        let options = Options::try_parse_from(["rlq", "engines", "list"].iter().chain(flags))
            .map_err(|_| Fault::Invalid)?;
        assert_eq!(windows_engines(&options), Err(Fault::Invalid));
    }
    let replay = Options::try_parse_from([
        "rlq",
        "--vault",
        "missing",
        "--apply-plan",
        "-",
        "--yes",
        "engines",
        "list",
    ])
    .map_err(|_| Fault::Invalid)?;
    assert_eq!(windows_engines(&replay), Err(Fault::Invalid));
    let report = json!({"metadata_only":true,"execution":false,"engine_versions":[{
        "version":"v1.2.3","directories":["windows-x64-cpu"],"source_present":true,
        "verified":false
    }]});
    let plain = output(&success("engines.list", report, &[]), false, false);
    for field in [
        "v1.2.3",
        "windows-x64-cpu",
        &t("engine-folder-only"),
        &t("engines-unverified"),
        &t("engine-source-records"),
    ] {
        assert!(plain.contains(field));
    }
    assert!(!plain.contains(&t("engines-payload")));
    assert!(!plain.contains(&t("engine-platform-boundary")));
    let signed = json!({"metadata_only":false,"execution":false,"engine_versions":[{
        "version":"v1.2.3","source":{"execution":false,"recovery_verified":true},"inventories":[{
            "target":"windows-x64-cpu","manifest_sha256":"a".repeat(64),"execution":false,
            "static_dependencies":"unresolved","recovery_verified":false
        }]
    }]});
    let checked = output(&success("engines.list", signed, &[]), false, false);
    for label in [
        "engine-offline-boundary",
        "engines-payload",
        "engine-offline-source",
        "engine-offline-manifest",
        "engine-imports-unresolved",
    ] {
        assert!(checked.contains(&t(label)));
    }
    assert!(checked.contains(&"a".repeat(64)));
    assert!(checked.contains(&format!(
        "{}\n{}",
        t("engine-offline-source"),
        t("engine-recovery-checked")
    )));
    assert!(checked.contains(&format!(
        "{}\n{}",
        t("engines-payload"),
        t("engine-recovery-absent")
    )));
    for label in [
        "engine-folder-only",
        "engine-imports-match",
        "engine-imports-unsupported",
    ] {
        assert!(!checked.contains(&t(label)));
    }
    for (status, label) in [
        ("matched", "engine-imports-match"),
        ("unsupported", "engine-imports-unsupported"),
    ] {
        let details = json!({"metadata_only":false,"execution":false,"engine_versions":[{
            "version":"v1.2.3","source":{"execution":false,"recovery_verified":false},"inventories":[{
                "target":"windows-x64-cpu","static_dependencies":status,"execution":false,
                "recovery_verified":true
            }]
        }]});
        let result = output(&success("engines.list", details, &[]), false, false);
        assert!(result.contains(&t(label)));
        assert!(result.contains(&t("engine-offline-boundary")));
        assert!(result.contains(&format!(
            "{}\n{}",
            t("engine-offline-source"),
            t("engine-recovery-absent")
        )));
        assert!(result.contains(&format!(
            "{}\n{}",
            t("engines-payload"),
            t("engine-recovery-checked")
        )));
        assert!(!result.contains(&t("engine-imports-unresolved")));
    }
    Ok(())
}

// Portable Windows can inspect unconfirmed headers and signed runtime files. It must
// not rely on a profile, a remembered drive or the working directory.
#[cfg(any(windows, test))]
fn windows_open(o: &Options, key: Option<&str>) -> Result<(u8, Value)> {
    if o.yes || o.permanently || o.apply_plan.is_some() || o.kit.is_some() {
        return Err(Fault::Invalid);
    }
    let root = o.vault.as_deref().ok_or(Fault::Invalid)?;
    let message = t("windows-open-review");
    if let Some(key) = key {
        if !o.dry_run {
            return Err(Fault::Invalid);
        }
        let report = portable_open(root, key)?;
        return Ok((0, success("open", report, &[message])));
    }
    let report = portable_fit(root, None, None, None, None)?;
    let next = "rlq open --vault DRIVE --dry-run --verify-key KEY --offline";
    if o.dry_run {
        return Ok((
            0,
            success(
                "open",
                json!(report),
                &[message, t("windows-open-key"), next.into()],
            ),
        ));
    }
    Ok((
        6,
        json!({
            "schema":1, "action":"open", "ok":false, "warnings":[t("windows-open-key")],
            "error":{"code":"NO_VERIFIED_RUNTIME","message":message,
                "inspection":report,"safe":t("safe"),"next":[next]}
        }),
    ))
}

#[test]
fn portable_open_separates_model_and_engine_checks() -> Result<()> {
    let data = json!({"estimates":[], "execution":false, "runtime_inventory":{
        "engine_versions":[],"metadata_only":false,"execution":false
    }});
    let plain = output(
        &success("open", data, &[t("windows-open-review")]),
        false,
        false,
    );
    for key in [
        "windows-open-review",
        "fit-estimate",
        "engines-none",
        "engine-offline-boundary",
        "engine-platform-boundary",
    ] {
        assert!(plain.contains(&t(key)), "{key}");
    }
    let o = Options::try_parse_from(["rlq", "open", "--vault", "missing"])
        .map_err(|_| Fault::Invalid)?;
    assert_eq!(windows_open(&o, Some("key")), Err(Fault::Invalid));
    Ok(())
}

#[test]
fn portable_plain_distinguishes_copies_even_without_an_estimate() {
    let report = json!({"estimates":[
        {"name":"Same","variant":"q4","chat_input":"unconfirmed","model_id":"first"},
        {"name":"Same","variant":"q4","chat_input":"unconfirmed","model_id":"second",
         "context_exceeded":{"requested":512,"maximum":128}}
    ]});
    for value in [
        success("open", report.clone(), &[]),
        json!({"error":{"inspection":report}}),
    ] {
        let plain = output(&value, false, false);
        for id in ["first", "second"] {
            assert_eq!(plain.matches(&format!("{}  {id}", t("copy-id"))).count(), 1);
        }
        assert_eq!(plain.matches(&t("fit-unconfirmed")).count(), 2);
    }
}

#[test]
fn windows_open_needs_an_explicit_vault_and_never_accepts_write_approval() -> Result<()> {
    for flags in [
        &[][..],
        &["--dry-run"],
        &["--vault", "missing", "--yes"],
        &["--vault", "missing", "--permanently"],
        &["--vault", "missing", "--apply-plan", "-", "--yes"],
        &["--vault", "missing", "--kit", "kit", "--kit-key", "key"],
    ] {
        let options = Options::try_parse_from(["rlq"].iter().chain(flags).chain(["open"].iter()))
            .map_err(|_| Fault::Invalid)?;
        assert_eq!(windows_open(&options, None), Err(Fault::Invalid));
        assert_eq!(windows_open(&options, Some("key")), Err(Fault::Invalid));
    }
    Ok(())
}
#[cfg(any(unix, windows))]
fn drill_passed(isolated: bool, passes: u64, rows: &[RunCheck]) -> bool {
    isolated
        && !rows.is_empty()
        && usize::try_from(passes) == Ok(rows.len())
        && rows.iter().all(|r| {
            r.execution
                && !r.history
                && matches!(r.status, RunStatus::ChatPassed)
                && r.measurement.as_ref().is_some_and(|m| {
                    (8..=64).contains(&m.visible_tokens) && m.measured_millitokens_per_second > 0
                })
        })
}

#[cfg(any(unix, windows))]
fn drill_result(report: Drill, next: &str) -> (u8, Value) {
    let isolated = report.offline
        && report.isolation.application_offline
        && report.isolation_verified
        && report.protection == report.isolation.protection()
        && json!(report.protection) == "enforced";
    if drill_passed(isolated, report.capability_passes, &report.outcomes) {
        return (0, success("check.drill", json!(report), &[]));
    }
    let message = if report.outcomes.iter().any(|r| r.execution) {
        t("drill-chat-incomplete")
    } else {
        t("drill-incomplete")
    };
    (
        6,
        json!({"schema":1,"action":"check.drill","ok":false,"error":{"code":"DRILL_INCOMPLETE","message":message,"safe":t("safe"),"next":[next],"inspection":report},"warnings":[]}),
    )
}

#[cfg(any(unix, windows))]
#[test]
fn drill_chat_requires_enforced_isolation_and_every_model_tested() {
    let row = |status, execution| RunCheck {
        measurement: None,
        model_id: "model".into(),
        inputs: None,
        drive_read: None,
        runtime: None,
        history: false,
        status,
        execution,
    };
    let mut passed = row(RunStatus::ChatPassed, true);
    assert!(!drill_passed(true, 1, std::slice::from_ref(&passed)));
    assert_eq!(text(&json!(passed)), t("drill-chat-passed"));
    passed.measurement = Some(DrillMeasurement {
        visible_tokens: 10,
        measured_millitokens_per_second: 4321,
    });
    assert!(!drill_passed(true, 0, &[]));
    assert!(!drill_passed(false, 1, std::slice::from_ref(&passed)));
    assert!(!drill_passed(true, 0, std::slice::from_ref(&passed)));
    assert!(!drill_passed(true, 1, &[row(RunStatus::ChatPassed, false)]));
    assert!(drill_passed(true, 1, std::slice::from_ref(&passed)));
    let failed = row(RunStatus::ChatFailed, true);
    assert_eq!(text(&json!(failed)), t("drill-chat-failed"));
    let measured = text(&json!({"status":"chat_failed","execution":true,
        "measurement":{"visible_tokens":14,"measured_millitokens_per_second":4321}}));
    assert!(
        measured.contains(&t("drill-chat-failed"))
            && measured.contains("14")
            && measured.contains("4321")
    );
    assert!(!measured.contains(&t("drill-incomplete")));
    assert!(!drill_passed(true, 2, &[passed, failed]));
}
#[cfg(any(unix, windows))]
fn quick_result(q: QuickInspection) -> (u8, Value) {
    if q.incomplete_scan || matches!(q.status, Health::Changed | Health::UnresolvedFault) {
        let (code, mut e) = error("check", Fault::Storage);
        if let Some(obj) = e.get_mut("error").and_then(Value::as_object_mut) {
            obj.insert("inspection".into(), json!(q));
            obj.insert(
                "message".into(),
                json!(t(if q.status == Health::UnresolvedFault {
                    "health-unresolved_fault"
                } else if q.incomplete_scan {
                    "incomplete-scan"
                } else {
                    "quick-change"
                })),
            );
        }
        return (code, e);
    }
    (0, success("check", json!(q), &[]))
}
#[cfg(any(unix, windows))]
fn inspection_report(report: InspectionReport) -> (u8, Value) {
    match report.fault() {
        Some(fault) => inspection_error(json!(report), fault),
        None => (0, success("check", json!(report), &[])),
    }
}
#[cfg(any(unix, windows))]
fn inspection_error(scan: Value, fault: Fault) -> (u8, Value) {
    let (code, mut e) = error("check", fault);
    if let Some(obj) = e.get_mut("error").and_then(Value::as_object_mut) {
        obj.insert("inspection".into(), scan);
    }
    (code, e)
}
fn error(action: &str, f: Fault) -> (u8, Value) {
    let (status, code) = f.status();
    let msg = t(match f {
        Fault::ContextExceeded(detail) => {
            let message = format!(
                "{} {}\n{} {}",
                t("fit-requested"),
                detail.requested,
                t("fit-maximum"),
                detail.maximum
            );
            return (
                status,
                json!({"schema":1,"action":action,"ok":false,"error":{"code":code,"message":message,"safe":t("safe"),"requested":detail.requested,"maximum":detail.maximum,"next":["rlq fit"]},"warnings":[]}),
            );
        }
        Fault::ModelAmbiguous(ids) => {
            let next = ids
                .iter()
                .map(|id| format!("rlq list {id}"))
                .collect::<Vec<_>>();
            return (
                status,
                json!({"schema":1,"action":action,"ok":false,"error":{"code":code,"message":t("multiple-models"),"safe":t("safe"),"model_ids":ids,"next":next},"warnings":[]}),
            );
        }
        Fault::Invalid => "invalid",
        Fault::DeviceListing => "fit-listing-invalid",
        Fault::HardwareDescription => "fit-description",
        Fault::Changed => "changed",
        Fault::Altered => "seal-altered",
        Fault::EngineConflict => "engine-conflict",
        Fault::EngineRetained => "engine-retained",
        Fault::Expired => "expired",
        Fault::WriterBusy(info) => {
            let owner = format!("{:016x}", info.owner);
            let started = info.started_at.to_string();
            let message = format!(
                "{}\n{} {}\n{} {}",
                t("busy"),
                t("busy-owner"),
                owner,
                t("busy-start"),
                started
            );
            return (
                status,
                json!({"schema":1,"action":action,"ok":false,"error":{"code":code,"message":message,"owner":owner,"started_at":started,"safe":t("safe"),"next":["rlq log"]},"warnings":[]}),
            );
        }
        Fault::Busy => "busy",
        Fault::Storage => "failed",
        Fault::StorageIssue(issue) => match issue {
            rlq_actions::StorageIssue::DeviceIo => "device-io",
            rlq_actions::StorageIssue::DeviceUnavailable => "device-unavailable",
            rlq_actions::StorageIssue::Permission => "device-permission",
            rlq_actions::StorageIssue::ReadOnly => "device-read-only",
            rlq_actions::StorageIssue::VaultMount => "device-vault-mount",
            rlq_actions::StorageIssue::VaultPermissions => "device-vault-permissions",
        },
        Fault::Missing => "not-found",
        Fault::SpaceShortfall {
            needed_bytes,
            free_bytes,
        } => {
            let shortfall = needed_bytes.saturating_sub(free_bytes);
            let message = format!(
                "{}\n{}  {}\n{}  {}\n{}  {}",
                t("space"),
                t("space-required"),
                presentation::size(needed_bytes),
                t("space-available"),
                presentation::size(free_bytes),
                t("drive-shortfall"),
                presentation::size(shortfall)
            );
            return (
                status,
                json!({"schema":1,"action":action,"ok":false,"error":{
                "code":code,"message":message,"safe":t("safe"),
                "needed_bytes":needed_bytes,"free_bytes":free_bytes,"shortfall_bytes":shortfall,
                "next":["rlq vault list"]},"warnings":[]}),
            );
        }
        Fault::InsufficientSpace => "space",
        Fault::FatLimit => "fat-limit",
        Fault::FatWrite => "fat-write",
        Fault::RepairDeficit(windows) => {
            use std::fmt::Write;
            let deficit: u64 = windows.iter().map(|row| row.blocks).sum();
            let mut message = format!("{} {}", t("repair-deficit"), deficit);
            let label = t("repair-window");
            let blocks = t("repair-window-blocks");
            for row in &windows {
                let _ = write!(message, "\n{label} {}  {blocks} {}", row.window, row.blocks);
            }
            message.push('\n');
            message.push_str(&t("repair-another-copy"));
            let next = if action.starts_with("recovery") {
                "rlq-recover --help"
            } else {
                "rlq list"
            };
            return (
                status,
                json!({"schema":1,"action":action,"ok":false,"error":{"code":code,"deficit":deficit,"deficit_windows":windows,"message":message,"safe":t("safe"),"next":[next]},"warnings":[]}),
            );
        }
        Fault::LongFiles => "tail-found",
        Fault::Damage => "damaged",
        Fault::UnknownIdentity => "unconfirmed",
        Fault::Offline => "unavailable",
        Fault::Restricted => "restricted",
        Fault::Paused => "paused",
        Fault::Unsupported => "unsupported",
        Fault::Replay => "used",
        Fault::Cancelled => "cancelled",
    });
    let msg =
        if action == "ask" && !matches!(f, Fault::Unsupported | Fault::Damage | Fault::Cancelled) {
            t("ask-stop")
        } else if action == "diagnostic.chat-v1" && f == Fault::Restricted {
            t("diagnostic-blocked")
        } else if action == "run.chat" && f == Fault::Restricted {
            t("vault-chat-blocked")
        } else if action == "run.chat" && f == Fault::Invalid {
            t("vault-chat-invalid")
        } else if matches!(action, "serve.text-v1" | "serve.pair-v1") && f == Fault::Restricted {
            t("serve-blocked")
        } else if matches!(action, "serve.text-v1" | "serve.pair-v1") && f == Fault::Cancelled {
            t("serve-cancelled")
        } else if matches!(action, "serve.text-v1" | "serve.pair-v1") && f == Fault::Invalid {
            t("serve-invalid")
        } else if action == "shrink.sizing" && f == Fault::Restricted {
            t("sizing-blocked")
        } else if action == "shrink.sizing" && f == Fault::Cancelled {
            t("sizing-cancelled")
        } else if action == "shrink.convert" && f == Fault::Restricted {
            t("convert-blocked")
        } else if action == "shrink.convert" && f == Fault::Cancelled {
            t("convert-cancelled")
        } else if matches!(action, "shrink.sizing" | "shrink.convert") && f == Fault::Invalid {
            t("sizing-invalid")
        } else if action == "recovery.estimate" && f == Fault::Damage {
            t("kit-estimate-invalid")
        } else if action == "recovery.verify" && f == Fault::Altered {
            t("proof-mismatch")
        } else if action == "recovery.verify" && f == Fault::Unsupported {
            t("kit-version")
        } else if matches!(action, "vault.kits" | "vault.remove-kit")
            && matches!(f, Fault::Missing | Fault::UnknownIdentity | Fault::Invalid)
        {
            t(match f {
                Fault::Missing => "kit-absent",
                Fault::Invalid if action == "vault.remove-kit" => "kit-remove-select",
                Fault::Invalid => "kit-select",
                _ => "kit-refused",
            })
        } else if action == "programs.verify" {
            t("programs-refused")
        } else if action == "shrink" && f == Fault::Unsupported {
            t("shrink-rejected")
        } else if action == "pack.export" && f == Fault::Unsupported {
            t("pack-local")
        } else {
            msg
        };
    if action == "reports" || action.starts_with("reports.") {
        let message = match f {
            Fault::Restricted => t("reports-terminal"),
            Fault::Missing => t("reports-missing"),
            Fault::Damage | Fault::Changed => t("reports-changed"),
            _ => msg,
        };
        return (
            status,
            json!({"schema":1,"action":action,"ok":false,"error":{"code":code,"message":message,"safe":t("reports-safe"),"next":["rlq reports"]},"warnings":[]}),
        );
    }
    let next = match (action, f) {
        ("run.chat", _) => "rlq --help",
        ("decline", _) => "rlq approvals",
        ("vault.remove-kit", _) => "rlq vault kits",
        ("vault.kits", _) => "rlq --help",
        ("programs.verify", _) => "rlq verify-programs --help",
        ("recovery" | "recovery.verify" | "recovery.restore" | "recovery.estimate", _) => {
            "rlq-recover --help"
        }
        ("fit", Fault::HardwareDescription) => "rlq fit --on \"16GB laptop\"",
        ("ask", Fault::Damage) => "rlq check --no-repair",
        ("pack.save", _) => "rlq list",
        ("vault.forget", Fault::Changed) => "rlq settings get",
        (_, Fault::LongFiles) => "rlq recovery export-tails --help",
        (_, Fault::FatLimit | Fault::FatWrite) => "rlq vault list",
        (_, Fault::Missing | Fault::UnknownIdentity) => "rlq vault list",
        (_, Fault::Replay | Fault::Expired | Fault::Changed) => "rlq log",
        (_, Fault::Damage | Fault::InsufficientSpace | Fault::Storage) => "rlq list",
        _ => "reliquary --help",
    };
    (
        status,
        json!({"schema":1,"action":action,"ok":false,"error":{"code":code,"message":msg,"safe":t("safe"),"next":[next]},"warnings":[]}),
    )
}

#[cfg(unix)]
mod local;

#[test]
fn sizing_needs_all_inputs_and_is_separate_from_static_checks() {
    let required = [
        ["--quantizer", "v1.2.3"],
        ["--target", "aarch64-apple-darwin"],
        ["--verify-key", "key"],
        ["--model-sha256", "model"],
        ["--imatrix-sha256", "matrix"],
        ["--manifest-sha256", "manifest"],
    ];
    let parse = |mode: &str, omit: &str, extra: &[&str]| {
        Options::try_parse_from(
            ["rlq", "shrink", "model", "--offline", mode, "folder"]
                .into_iter()
                .chain(
                    required
                        .into_iter()
                        .filter(|[flag, _]| *flag != omit)
                        .flatten(),
                )
                .chain(extra.iter().copied()),
        )
    };
    for mode in ["--size-with-matrix", "--convert-with-matrix"] {
        assert!(parse(mode, "", &[]).is_ok());
        assert!(
            parse(
                mode,
                "",
                &["--dry-run", "--json", "--on", "4GB", "--context", "512"]
            )
            .is_ok()
        );
        for [flag, _] in required {
            assert!(parse(mode, flag, &[]).is_err(), "{mode} needs {flag}");
        }
        for flag in [
            "--check-imatrix",
            "--check-output",
            "--check-derived",
            "--convert-kit",
            "--size-with-matrix",
            "--convert-with-matrix",
        ] {
            assert!(
                parse(mode, "", &[flag, "other"]).is_err(),
                "{mode} conflicts with {flag}"
            );
        }
    }
    let check = [
        "rlq",
        "shrink",
        "model",
        "--dry-run",
        "--check-imatrix",
        "dir",
    ];
    assert!(Options::try_parse_from(check).is_ok());
    assert!(
        Options::try_parse_from(check.into_iter().chain(["--manifest-sha256", "hash"])).is_err()
    );
    assert!(Options::try_parse_from(["rlq", "shrink", "model", "--model-sha256", "hash"]).is_err());
}

#[test]
fn ask_listing_requires_one_local_grant() {
    let ask = ["rlq", "ask", "test", "--with", "ollama"];
    let target = ["--local-model", "demo", "--disclose-to", "127.0.0.1:11434"];
    for grant in [
        &["--allow-models"][..],
        &["--allow-drives"],
        &["--cached-save-only", "plan"],
    ] {
        for incomplete in [
            &[][..],
            &["--local-model", "demo"],
            &["--disclose-to", "127.0.0.1:11434"],
        ] {
            assert!(
                Options::try_parse_from(
                    ask.into_iter()
                        .chain(incomplete.iter().copied())
                        .chain(grant.iter().copied())
                )
                .is_err()
            );
        }
        let command = ask.into_iter().chain(target).chain(grant.iter().copied());
        assert!(Options::try_parse_from(command.clone()).is_ok());
        for extra in [
            &["--allow-inventory"][..],
            &["--allow-models"],
            &["--allow-drives"],
            &["--allow-log"],
            &["--add-from", "folder"],
            &["--copy-to", "drive"],
            &["--allow-job", "job"],
            &["--cached-save", "plan"],
            &["--cached-save-only", "other"],
        ] {
            assert!(Options::try_parse_from(command.clone().chain(extra.iter().copied())).is_err());
        }
    }
}

#[test]
fn terminal_initial_permissions_are_distinct_from_the_full_grant() {
    let display = |first: Value, permitted: Value| {
        let data = json!({"provider":"lmstudio","recipient":"127.0.0.1:1234","model":"demo",
            "inventory":true,"disclosed":false,"first_actions":first,"permitted":permitted});
        output(&success("ask", data, &[]), false, false)
    };
    let broad = json!(["list_models", "list_drives", "plan_check"]);
    let list = json!(["list_models"]);
    let empty = display(json!([]), broad.clone());
    assert!(empty.contains(&format!("{}  {}", t("ask-first"), t("ask-first-none"))));
    assert!(empty.contains(&format!("{}  plan_check", t("ask-permit"))));
    assert!(!empty.contains(&t("ask-first-later")));
    let initial = display(list.clone(), broad);
    assert!(initial.contains(&format!("{}  list_models", t("ask-first"))));
    assert!(initial.contains(&t("ask-first-later")));
    assert!(!display(list.clone(), list).contains(&t("ask-first-later")));
}

#[test]
fn ask_cached_save_disclosure_is_scoped_to_one_preview() {
    let preview = success(
        "ask",
        json!({"provider":"lmstudio", "model":"demo", "recipient":"127.0.0.1:1234",
            "inventory":true, "permitted":["plan_save"], "disclosed":false, "execution":false}),
        &[],
    );
    let shown = output(&preview, false, false);
    assert!(shown.contains(&t("ask-cached-save-only")));
    assert!(shown.contains("plan_save"));
    assert!(!shown.contains(&t("ask-inventory")));
}

#[test]
fn sizing_review_and_estimate_show_different_effects() {
    let preview = success(
        "shrink.sizing",
        json!({
            "id":"plan-id", "status":"unqualified", "target_bytes":10000, "temporary_bytes":null,
            "manifest_sha256":"manifest-digest", "private_sha256":"private-digest"
        }),
        &[],
    );
    let shown = output(&preview, false, false);
    for field in ["plan-id", "10000", "manifest-digest", "private-digest"] {
        assert!(shown.contains(field));
    }
    assert!(shown.contains(&t("shrink-release-unqualified")));
    assert!(!shown.contains(&t("sizing-temporary")));
    assert!(!shown.contains(&t("sizing-effects")));
    let receipt = success(
        "shrink.sizing",
        json!({
            "id":"plan-id", "target_bytes":10000, "minimum_tensor_bytes":7500, "maximum_tensor_bytes":8500
        }),
        &[],
    );
    let result = output(&receipt, false, false);
    assert!(
        result.contains(&t("sizing-result")) && result.contains("7500") && result.contains("8500")
    );
    assert!(!result.contains(&t("sizing-review")));
}

#[test]
fn conversion_review_distinguishes_storage_from_sizing_and_receipts() -> Result<()> {
    let mut plan = json!({
        "sizing": {"status":"ready", "id":"ticket", "model":"original", "drive":"vault",
                   "target_bytes":9999, "temporary_bytes":4444, "model_sha256":"model-hash",
                   "imatrix_sha256":"matrix-hash", "manifest_sha256":"manifest-hash"},
        "status":"ready", "hash":"a".repeat(64), "original_bytes":12345, "requantize":true,
        "build":"b1234", "temporary_bytes":22222, "vault_bytes":33333, "shared_volume":true
    });
    let render = |data| output(&success("shrink.convert", data, &[]), false, false);
    let shown = render(plan.clone());
    for value in [
        "ticket",
        "original",
        "vault",
        "9999",
        "model-hash",
        "matrix-hash",
        "manifest-hash",
        "12345",
        "b1234",
        "22222",
        "33333",
    ] {
        assert!(shown.contains(value), "{value}");
    }
    assert!(shown.contains(&"a".repeat(64)) && !shown.contains("4444"));
    for label in [
        "convert-review",
        "convert-shared",
        "convert-quality",
        "convert-requantize",
        "convert-ready",
    ] {
        assert!(!t(label).is_empty() && shown.contains(&t(label)));
    }
    assert!(!shown.contains(&t("sizing-effects")));
    *plan.get_mut("shared_volume").ok_or(Fault::Invalid)? = json!(false);
    *plan.get_mut("requantize").ok_or(Fault::Invalid)? = json!(false);
    *plan.get_mut("hash").ok_or(Fault::Invalid)? = json!("");
    for (status, label) in [
        ("unqualified", "shrink-release-unqualified"),
        ("mismatch", "shrink-release-mismatch"),
        ("cache_missing", "run-release-no-cache"),
        ("writer_unqualified", "convert-writer"),
        ("no_budget", "shrink-no-budget"),
        ("no_space", "convert-no-space"),
        ("unsupported", "convert-unsupported"),
    ] {
        *plan.get_mut("status").ok_or(Fault::Invalid)? = json!(status);
        let blocked = render(plan.clone());
        assert!(!t(label).is_empty() && blocked.contains(&t(label)));
        assert!(blocked.contains(&t("convert-separate")));
        for hidden in ["convert-ready", "convert-requantize", "diagnostic-hash"] {
            assert!(!blocked.contains(&t(hidden)));
        }
    }
    for (created, label) in [(true, "convert-created"), (false, "convert-reused")] {
        let receipt = render(json!({"id":"ticket","drive":"vault","parent":"parent-id",
            "model":"smaller-id","content_id":"saved-content","sha256":"output-digest",
            "bytes":1234,"created":created}));
        assert!(receipt.contains(&t(label)) && !receipt.contains(&t("convert-review")));
        for value in [
            "ticket",
            "vault",
            "parent-id",
            "smaller-id",
            "saved-content",
            "output-digest",
            "1234",
        ] {
            assert!(receipt.contains(value));
        }
    }
    Ok(())
}

fn sizing_text(data: &Value) -> String {
    let preview = data.get("status").is_some();
    let mut lines = vec![t(if preview {
        "sizing-review"
    } else {
        "sizing-result"
    })];
    sizing_fields(&mut lines, data, false);
    if preview {
        lines.push(t(match data.get("status").and_then(Value::as_str) {
            Some("ready") => "sizing-effects",
            Some("no_space") => "sizing-no-space",
            Some(other) => quantizer_blocker(other),
            None => "sizing-unsupported",
        }));
    }
    lines.join("\n")
}

fn quantizer_blocker(status: &str) -> &'static str {
    match status {
        "unqualified" => "shrink-release-unqualified",
        "mismatch" => "shrink-release-mismatch",
        "cache_missing" => "run-release-no-cache",
        "no_budget" => "shrink-no-budget",
        _ => "sizing-unsupported",
    }
}

fn sizing_fields(lines: &mut Vec<String>, data: &Value, conversion: bool) {
    for (field, label) in [
        ("drive", "vault-id"),
        ("model", "copy-id"),
        ("content_id", "sizing-content"),
        ("release", "engine-release"),
        ("target", "engine-target"),
        ("signer_sha256", "engine-signer"),
        ("manifest_sha256", "diagnostic-runtime"),
        ("executable_sha256", "sizing-executable"),
        ("model_sha256", "shrink-matrix-model-digest"),
        ("imatrix_sha256", "shrink-matrix-digest"),
        ("private_sha256", "sizing-private"),
        ("private_bytes", "sizing-private-size"),
        ("context", "fit-context"),
        ("target_bytes", "sizing-target"),
        ("temporary_bytes", "sizing-temporary"),
        ("minimum_tensor_bytes", "sizing-minimum"),
        ("maximum_tensor_bytes", "sizing-maximum"),
        ("id", "agent-plan-id"),
    ] {
        if !conversion || field != "temporary_bytes" {
            quantizer_field(lines, data, field, label);
        }
    }
}

fn quantizer_field(lines: &mut Vec<String>, data: &Value, field: &str, label: &str) {
    if let Some(value) = data
        .get(field)
        .filter(|v| !v.is_null() && v.as_str() != Some(""))
    {
        let shown = value
            .as_str()
            .map(safe)
            .unwrap_or_else(|| value.to_string());
        lines.push(format!("{}  {shown}", t(label)));
    }
}

fn conversion_text(data: &Value) -> String {
    let mut lines = Vec::new();
    if let Some(sizing) = data.get("sizing") {
        lines.push(t("convert-review"));
        sizing_fields(&mut lines, sizing, true);
        for (field, label) in [
            ("build", "convert-build"),
            ("original_bytes", "convert-original"),
            ("temporary_bytes", "convert-temporary"),
            ("vault_bytes", "convert-vault"),
            ("hash", "diagnostic-hash"),
        ] {
            quantizer_field(&mut lines, data, field, label);
        }
        if let Some(shared) = data.get("shared_volume").and_then(Value::as_bool) {
            lines.push(t(if shared {
                "convert-shared"
            } else {
                "convert-separate"
            }));
        }
        lines.push(t("convert-effects"));
        if data.get("requantize").and_then(Value::as_bool) == Some(true) {
            lines.push(t("convert-requantize"));
        }
        lines.push(t(match data.get("status").and_then(Value::as_str) {
            Some("ready") => "convert-ready",
            Some("writer_unqualified") => "convert-writer",
            Some("no_space") => "convert-no-space",
            Some("unsupported") | None => "convert-unsupported",
            Some(other) => quantizer_blocker(other),
        }));
    } else {
        lines.push(t(
            if data.get("created").and_then(Value::as_bool) == Some(true) {
                "convert-created"
            } else {
                "convert-reused"
            },
        ));
        for (field, label) in [
            ("id", "agent-plan-id"),
            ("drive", "vault-id"),
            ("parent", "convert-parent"),
            ("model", "convert-child"),
            ("content_id", "convert-content"),
            ("sha256", "convert-digest"),
            ("bytes", "convert-bytes"),
        ] {
            quantizer_field(&mut lines, data, field, label);
        }
    }
    lines.push(t("convert-quality"));
    lines.join("\n")
}

fn client_change_text(data: &Value) -> String {
    let field = |key: &str| safe(data.get(key).and_then(Value::as_str).unwrap_or_default());
    let mut rows = vec![
        format!("{}  {}", t("ask-client"), field("client")),
        format!("{}  {}", t("vault-id"), field("vault_id")),
    ];
    if let Some(expiry) = data.get("expires_at").and_then(Value::as_i64) {
        rows.push(format!("{}  {}", t("destination"), field("destination")));
        rows.push(t(
            if data.get("inventory_before") == Some(&Value::Bool(true)) {
                "client-has-access"
            } else {
                "client-no-access"
            },
        ));
        rows.push(t(match field("change").as_str() {
            "enable" => "client-inventory",
            "disable" => "client-empty",
            _ => "client-disconnect",
        }));
        rows.push(format!("{}  {expiry}", t("agent-expiry")));
        rows.push(t("client-close"));
    } else {
        rows.push(t(match field("change").as_str() {
            "enable" => "client-enabled",
            "disable" => "client-disabled",
            _ => "client-disconnected",
        }));
    }
    rows.join("\n")
}

fn provider_answer(report: &Value) -> String {
    let mut lines = Vec::new();
    if let Some(actions) = report.get("inspections").and_then(Value::as_array) {
        for action in actions.iter().filter_map(Value::as_str) {
            lines.push(format!("{}  {}", t("ask-read"), safe(action)));
        }
    }
    lines.push(
        match (
            report.get("kind").and_then(Value::as_str),
            report.get("text").and_then(Value::as_str),
        ) {
            (Some("limit"), Some("")) => t("ask-limit"),
            (Some("answer" | "question"), Some(reply)) if !reply.trim().is_empty() => {
                format!("{}  {}", t("ask-generated"), safe(reply))
            }
            _ => t("ask-stop"),
        },
    );
    lines.join("\n")
}

fn recovery_estimate_text(data: &Value) -> Option<String> {
    let mut lines = vec![t("proof-match")];
    for (key, label) in [
        ("allocation_unit", "kit-estimate-unit"),
        ("payload_bytes", "kit-estimate-payload"),
        ("peak_bytes", "kit-estimate-peak"),
        ("reserve_bytes", "reserve_bytes"),
        ("required_bytes", "kit-estimate-total"),
    ] {
        let bytes = data.get(key)?.as_u64()?;
        lines.push(format!("{}  {bytes} {}", t(label), t("agent-usage-unit")));
    }
    Some(lines.join("\n"))
}

fn output(value: &Value, json: bool, details: bool) -> String {
    if json {
        value.to_string()
    } else {
        let mut lines = vec![];
        if let Some(w) = value.get("warnings").and_then(Value::as_array) {
            lines.extend(w.iter().filter_map(Value::as_str).map(String::from));
        }
        if let Some(v) = value.get("data") {
            lines.push(
                if value.get("action").and_then(Value::as_str) == Some("mcp.change") {
                    client_change_text(v)
                } else if value.get("action").and_then(Value::as_str) == Some("approvals.estimate")
                {
                    approval_estimate(v).unwrap_or_else(|| t("agent-approvals-unavailable"))
                } else if value.get("action").and_then(Value::as_str) == Some("recovery.estimate") {
                    recovery_estimate_text(v).unwrap_or_else(|| t("kit-estimate-invalid"))
                } else if value.get("action").and_then(Value::as_str) == Some("shrink.sizing") {
                    sizing_text(v)
                } else if value.get("action").and_then(Value::as_str) == Some("shrink.convert") {
                    conversion_text(v)
                } else if matches!(
                    value.get("action").and_then(Value::as_str),
                    Some("ollama-ask" | "lmstudio-ask")
                ) && v.get("kind").is_some()
                {
                    provider_answer(v)
                } else {
                    presentation::render(v, details)
                },
            );
        }
        if let Some(items) = value.get("sealed").and_then(Value::as_array) {
            for source in items.iter().filter_map(Value::as_str) {
                lines.push(format!("{}  {}", t("entry-sealed"), safe(source)));
            }
        }
        if let Some(e) = value.get("error") {
            for k in ["code", "message", "safe"] {
                if let Some(s) = e.get(k).and_then(Value::as_str) {
                    lines.push(s.into());
                }
            }
            if let Some(scan) = e.get("inspection") {
                lines.push(presentation::render(scan, details));
            }
            if let Some(p) = e.get("plan") {
                lines.push(presentation::render(p, details));
            }
            for command in e
                .get("next")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                lines.push(format!("{}  {}", t("try-command"), safe(command)));
            }
        }
        lines.join("\n")
    }
}
// The Windows main stack can overflow in the debug build of the derived
// command parser, even with no arguments. Keep Unix signal handling on main.
#[cfg(any(windows, test))]
fn with_cli_stack(run: fn() -> ExitCode) -> ExitCode {
    match std::thread::Builder::new().stack_size(8 << 20).spawn(run) {
        Ok(worker) => worker.join().unwrap_or(ExitCode::FAILURE),
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(unix)]
#[test]
fn ollama_copy_choice_is_exclusive() {
    let run = [
        "rlq",
        "run",
        "id",
        "--engine",
        "ollama",
        "--provider-folder",
        "/models",
    ];
    let memory = [
        "rlq",
        "ollama-memory",
        "load",
        "id",
        "--context",
        "512",
        "--provider-folder",
        "/models",
    ];
    let ask = [
        "rlq",
        "ollama-ask",
        "id",
        "question",
        "--context",
        "512",
        "--provider-folder",
        "/models",
    ];
    for command in [&run[..], &memory[..], &ask[..]] {
        let parse = |args: &[&str]| Options::try_parse_from(command.iter().chain(args).copied());
        assert!(parse(&["--find-copy"]).is_ok());
        assert!(parse(&["--provider-item", "exact"]).is_ok());
        assert!(parse(&["--find-copy", "--provider-item", "exact"]).is_err());
    }
    assert!(Options::try_parse_from(memory).is_err());
    assert!(Options::try_parse_from(ask).is_err());
    for scope in ["--allow-models", "--allow-drives", "--allow-inventory"] {
        let args = ask.into_iter().chain(["--find-copy", scope]);
        assert!(Options::try_parse_from(args.clone()).is_ok());
        for other in [
            "--allow-models",
            "--allow-drives",
            "--allow-inventory",
            "--allow-log",
        ] {
            assert!(Options::try_parse_from(args.clone().chain([other])).is_err());
        }
    }
    assert!(Options::try_parse_from(run.into_iter().chain(["--find-copy", "--browser"])).is_ok());
    assert!(
        Options::try_parse_from(run.into_iter().chain(["--find-copy", "--connected-drive"]))
            .is_err()
    );
    for choice in [&["--find-copy"][..], &["--provider-item", "item"][..]] {
        let check = run.into_iter().chain(choice.iter().copied()).chain([
            "--context",
            "512",
            "--check-loaded",
        ]);
        assert!(Options::try_parse_from(check.clone()).is_ok());
        for invalid in [
            &["--browser"][..],
            &["--connected-drive"][..],
            &["--verify-key", "key"][..],
        ] {
            assert!(Options::try_parse_from(check.clone().chain(invalid.iter().copied())).is_err());
        }
    }
    assert!(
        Options::try_parse_from(["rlq", "run", "id", "--engine", "ollama", "--find-copy"]).is_err()
    );
}

#[cfg(unix)]
#[test]
fn lmstudio_ask_accepts_only_a_folder_and_one_optional_scope() {
    let parse = |extra: &[&str]| {
        Options::try_parse_from(
            [
                "rlq",
                "lmstudio-ask",
                "id",
                "question",
                "--provider-folder",
                "/publisher/model",
                "--context",
                "512",
            ]
            .into_iter()
            .chain(extra.iter().copied()),
        )
    };
    assert!(parse(&[]).is_ok());
    for scope in ["--allow-models", "--allow-drives", "--allow-inventory"] {
        assert!(parse(&[scope]).is_ok());
        for other in [
            "--allow-models",
            "--allow-drives",
            "--allow-inventory",
            "--allow-log",
        ] {
            assert!(parse(&[scope, other]).is_err());
        }
    }
    assert!(parse(&["--find-copy"]).is_err());
    assert!(parse(&["--provider-item", "exact"]).is_err());
    assert!(parse(&["--connected-drive"]).is_err());
    for missing in [
        &["--context", "512"][..],
        &["--provider-folder", "/publisher/model"][..],
    ] {
        assert!(
            Options::try_parse_from(
                ["rlq", "lmstudio-ask", "id", "question"]
                    .into_iter()
                    .chain(missing.iter().copied())
            )
            .is_err()
        );
    }
}

#[test]
fn provider_ask_escapes_generated_text_even_with_details() {
    for action in ["ollama-ask", "lmstudio-ask"] {
        for kind in ["question", "answer"] {
            let data =
                json!({"kind":kind,"text":"visible\u{1b}\u{202e}","inspections":["list_models"]});
            let shown = output(&success(action, data, &[]), false, true);
            assert_eq!(
                shown,
                format!(
                    "{}  list_models\n{}  visible\\u001b\\u202e",
                    t("ask-read"),
                    t("ask-generated")
                )
            );
        }
    }
    assert_eq!(
        provider_answer(&json!({"kind":"limit","text":"","inspections":[]})),
        t("ask-limit")
    );
}

#[test]
fn parse_from_small_entry_stack() -> std::io::Result<()> {
    let entry = std::thread::Builder::new().stack_size(1 << 20).spawn(|| {
        with_cli_stack(|| {
            if Options::try_parse_from(["rlq"]).is_ok()
                && Kit::try_parse_from(["rlq-recover", "verify", "sample"]).is_ok()
            {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        })
    })?;
    assert_eq!(entry.join().ok(), Some(ExitCode::SUCCESS));
    Ok(())
}

pub fn main() -> ExitCode {
    #[cfg(windows)]
    return with_cli_stack(run_cli);
    #[cfg(not(windows))]
    run_cli()
}
#[cfg(any(unix, windows))]
fn search_request(
    o: &Options,
    stored: bool,
    action: &mut &'static str,
) -> Result<Option<(u8, Value)>> {
    if let Some(Cmd::Save(args)) = &o.command
        && let Some(term) = args.folder.as_deref()
        && !term.contains('/')
        && args.variant.is_none()
        && args.resume_check.is_none()
    {
        *action = "search";
        if stored
            || o.kit.is_some()
            || o.yes
            || o.dry_run
            || o.permanently
            || args.name.is_some()
            || args.use_hf_token
            || args.allow_hf_token_file
            || args.revision != "main"
            || !args.include.is_empty()
            || !args.exclude.is_empty()
            || args.limit.is_some()
            || args.between.is_some()
            || args.alternative_for.is_some()
            || args.sha256.is_some()
        {
            return Err(Fault::Invalid);
        }
        let search = search_public(term, o.offline)?;
        return Ok(Some((0, success(action, json!(search), &[]))));
    }
    Ok(None)
}

fn run_cli() -> ExitCode {
    #[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--quantize-worker")])
    {
        return std::process::ExitCode::from(rlq_actions::quantize_worker(false));
    }
    #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--runtime-diagnostic-worker")])
    {
        return ExitCode::from(rlq_actions::diagnostic_worker(false));
    }
    #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--runtime-serving-worker")])
    {
        return ExitCode::from(rlq_actions::serving_worker(false));
    }
    #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--runtime-relay-worker")])
    {
        return ExitCode::from(rlq_actions::relay_worker(false));
    }
    #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--runtime-comparison-worker")])
    {
        return ExitCode::from(rlq_actions::comparison_worker());
    }
    #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--runtime-chat-worker")])
    {
        return ExitCode::from(rlq_actions::vault_chat_worker());
    }
    let help = if cfg!(windows) {
        "help-windows"
    } else {
        "help"
    };
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--import-channel-probe")])
    {
        return ExitCode::from(import_probe_exit());
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--runtime-network-probe")])
    {
        return ExitCode::from(network_probe_exit());
    }
    #[cfg(target_os = "macos")]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--quantizer-isolation-probe")])
    {
        return ExitCode::from(quantizer_probe_exit());
    }
    #[cfg(all(unix, feature = "mcp"))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--agent-worker")])
    {
        return match local::home_path().and_then(|home| Review::worker(home, io::stdin().lock())) {
            Ok(()) => ExitCode::SUCCESS,
            Err(f) => ExitCode::from(f.status().0),
        };
    }
    let json = std::env::args_os().any(|a| a == "--json");
    #[cfg(any(unix, windows))]
    let mut action = "cli";
    #[cfg(not(any(unix, windows)))]
    let action = "cli";
    let mut details = false;
    let options = Options::try_parse();
    #[cfg(all(unix, feature = "mcp"))]
    if let Ok(o) = &options
        && matches!(o.command, Some(Cmd::Mcp { install: None, .. }))
    {
        return match mcp::run(o) {
            Ok(()) => ExitCode::SUCCESS,
            Err(f) => {
                let _ = emit(true, &t("agent-invalid"));
                ExitCode::from(f.status().0)
            }
        };
    }
    let result = options.map_err(|_| Fault::Invalid).and_then(|o| {
        details = o.details;
        if o.help || o.version {
            return Ok((
                0,
                success(
                    "help",
                    json!(t(if o.version { "version" } else { help })),
                    &[],
                ),
            ));
        }
        #[cfg(any(unix, windows))]
        if let Some(Cmd::VerifyPrograms { from, verify_key }) = o.command {
            action = "programs.verify";
            if o.yes || o.permanently || o.apply_plan.is_some() || o.kit.is_some() {
                return Err(Fault::Invalid);
            }
            let report = verify_programs(o.vault.ok_or(Fault::Invalid)?, from, &verify_key)?;
            return Ok((0, success(action, json!(report), &[t("programs-boundary")])));
        }
        #[cfg(any(unix, windows))]
        if matches!(
            &o.command,
            Some(Cmd::Fit {
                list_devices_stdin: true,
                ..
            })
        ) {
            action = "fit.devices";
            if o.kit.is_some() || o.yes || o.permanently || o.dry_run || o.apply_plan.is_some() {
                return Err(Fault::Invalid);
            }
            if io::stdin().is_terminal() {
                return Err(Fault::DeviceListing);
            }
            return Ok((
                0,
                success(
                    "fit.devices",
                    json!(device_inventory(io::stdin().lock())?),
                    &[],
                ),
            ));
        }
        #[cfg(windows)]
        if matches!(
            &o.command,
            Some(Cmd::Engines {
                action: EngineCmd::List { .. }
            })
        ) {
            action = "engines.list";
            return windows_engines(&o);
        }
        #[cfg(windows)]
        if let Some(Cmd::Open { verify_key }) = &o.command {
            action = "open";
            return windows_open(&o, verify_key.as_deref());
        }
        #[cfg(windows)]
        if let Some(result) = search_request(&o, o.apply_plan.is_some(), &mut action)? {
            return Ok(result);
        }
        #[cfg(windows)]
        if let Some(Cmd::Fit {
            model,
            on,
            context,
            device_stdin,
            device_memory,
            remember: false,
            clear_remembered: false,
            probe_nvidia: None,
            nvidia_device: None,
            list_devices_stdin: false,
        }) = &o.command
        {
            action = "fit";
            if o.yes || o.permanently || o.dry_run || o.apply_plan.is_some() || o.kit.is_some() {
                return Err(Fault::Invalid);
            }
            let root = o.vault.as_deref().ok_or(Fault::Invalid)?;
            let mut input = io::stdin().lock();
            let supplied = match device_stdin {
                Some(_) if input.is_terminal() || on.is_some() == device_memory.is_some() => {
                    return Err(Fault::DeviceListing);
                }
                Some(id) => Some(SuppliedDevice {
                    id,
                    placement: device_memory.as_deref(),
                    input: &mut input,
                }),
                None if device_memory.is_some() => return Err(Fault::Invalid),
                None => None,
            };
            let report = portable_fit(root, model.as_deref(), on.as_deref(), *context, supplied)?;
            return Ok((0, success(action, json!(report), &[])));
        }
        #[cfg(windows)]
        if let Some(Cmd::Vault {
            action: Drive::Kits { verify_key, id },
        }) = &o.command
        {
            action = "vault.kits";
            if o.yes || o.permanently || o.dry_run || o.apply_plan.is_some() || o.kit.is_some() {
                return Err(Fault::Invalid);
            }
            let root = o.vault.as_deref().ok_or(Fault::Invalid)?;
            let data = portable_kits(root, id.as_deref(), verify_key.as_deref())?;
            return Ok((0, success(action, data, &[t("kit-read-only")])));
        }
        #[cfg(windows)]
        if let Some(Cmd::List {
            model,
            verify_backup,
        }) = &o.command
        {
            action = "list";
            if o.yes || o.permanently || o.dry_run || o.apply_plan.is_some() || o.kit.is_some() {
                return Err(Fault::Invalid);
            }
            if !verify_backup.is_empty() {
                return Err(Fault::Unsupported);
            }
            let root = o.vault.as_deref().ok_or(Fault::Invalid)?;
            let data = portable_list(root, model.as_deref())?;
            return Ok((0, success(action, data, &[])));
        }
        #[cfg(windows)]
        if let Some(Cmd::Check {
            drill: true,
            verify_key,
            engine_version,
            ..
        }) = &o.command
        {
            action = "check.drill";
            if o.yes || o.permanently || o.dry_run || o.apply_plan.is_some() || o.kit.is_some() {
                return Err(Fault::Invalid);
            }
            if verify_key.is_some() || engine_version.is_some() {
                return Err(Fault::Unsupported);
            }
            let report = portable_drill(o.vault.as_deref().ok_or(Fault::Invalid)?)?;
            return Ok(drill_result(report, "rlq --help"));
        }
        #[cfg(windows)]
        if let Some(Cmd::Check {
            model,
            no_repair,
            from,
            restore_to,
            quick,
            drill: false,
            sources: false,
            verify_key: None,
            engine_version: None,
        }) = &o.command
        {
            action = "check";
            if o.yes
                || o.permanently
                || o.dry_run
                || o.apply_plan.is_some()
                || o.kit.is_some()
                || !from.is_empty()
                || restore_to.is_some()
            {
                return Err(Fault::Invalid);
            }
            if !quick && !no_repair {
                return Err(Fault::Unsupported);
            }
            let root = o.vault.as_deref().ok_or(Fault::Invalid)?;
            let Some(model) = model else {
                return Ok(inspection_report(portable_inspect_all(root)?));
            };
            if *quick {
                return Ok(quick_result(portable_quick(root, model)?));
            }
            let scan = portable_inspect(root, model)?;
            let fault = scan.fault().ok_or(Fault::UnknownIdentity)?;
            return Ok(inspection_error(json!(scan), fault));
        }
        #[cfg(any(unix, windows))]
        if let Some(Cmd::Recovery {
            action:
                Recovery::Verify {
                    folder,
                    identity_sha256,
                },
        }) = &o.command
        {
            action = "recovery.verify";
            if o.yes || o.dry_run || o.permanently || o.apply_plan.is_some() || o.kit.is_some() {
                return Err(Fault::Invalid);
            }
            return Ok((
                0,
                success(
                    action,
                    verify_evidence_against(folder, identity_sha256.as_deref())?,
                    &[t("independent")],
                ),
            ));
        }
        #[cfg(unix)]
        {
            local::dispatch(o, &mut action)
        }
        #[cfg(not(unix))]
        {
            if o.command.is_none() {
                Ok((0, success("help", json!(t(help)), &[])))
            } else {
                Err(Fault::Unsupported)
            }
        }
    });
    let (code, value) = result.unwrap_or_else(|f| error(action, f));
    let msg = output(&value, json, details);
    if emit(!json && code != 0, &msg).is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::from(code)
}

#[derive(Subcommand)]
enum Recovery {
    DiscardRepair {
        job: String,
    },
    DiscardTails {
        model: String,
    },
    ExportTails {
        model: String,
        #[arg(long)]
        to: String,
    },
    Adopt {
        model: String,
        #[arg(long)]
        evidence: String,
        #[arg(long)]
        identity_sha256: String,
    },
    Export {
        model: String,
        #[arg(long)]
        to: String,
        #[arg(long)]
        with_index: bool,
    },
    Verify {
        folder: String,
        #[arg(long)]
        identity_sha256: Option<String>,
    },
}

#[derive(Parser)]
#[command(disable_help_flag = true)]
struct Kit {
    #[arg(value_parser=["verify","restore","estimate"])]
    verb: String,
    model: String,
    #[arg(long, requires = "identity_sha256")]
    vault: Option<String>,
    #[arg(long, requires = "vault")]
    from_vault: Vec<String>,
    #[arg(long, group = "identity_input")]
    evidence: Option<String>,
    #[arg(long, group = "identity_input", requires = "identity_sha256")]
    allocation_unit: Option<String>,
    #[arg(long, requires = "identity_input")]
    identity_sha256: Option<String>,
    #[arg(long, requires = "identity_sha256")]
    test_recovery: bool,
    #[arg(long)]
    to: Option<String>,
    #[arg(long)]
    from: Vec<String>,
    #[arg(long)]
    json: bool,
    #[arg(long)]
    plain: bool,
    #[arg(long)]
    offline: bool,
    #[arg(long, conflicts_with = "dry_run")]
    yes: bool,
    #[arg(long)]
    dry_run: bool,
    #[arg(long, requires = "yes")]
    apply_plan: Option<String>,
}
#[cfg(any(unix, windows))]
fn recovery(k: Kit) -> Result<(u8, Value)> {
    if (k.test_recovery || k.vault.is_some()) && k.verb != "verify" {
        return Err(Fault::Invalid);
    }
    if k.verb == "estimate" {
        if k.evidence.is_some()
            || k.to.is_some()
            || !k.from.is_empty()
            || k.yes
            || k.dry_run
            || k.apply_plan.is_some()
            || (k.json && k.plain)
        {
            return Err(Fault::Invalid);
        }
        let data = estimate_recovery(
            &k.model,
            k.identity_sha256.as_deref().ok_or(Fault::Invalid)?,
            k.allocation_unit.as_deref().ok_or(Fault::Invalid)?,
        );
        return Ok(match data {
            Ok(estimate) => (
                0,
                success("recovery.estimate", estimate, &[t("kit-estimate-limits")]),
            ),
            Err(f) => error("recovery.estimate", f),
        });
    }
    if k.allocation_unit.is_some() {
        return Err(Fault::Invalid);
    }
    if k.verb == "verify" {
        if k.to.is_some() || k.yes || k.dry_run || k.apply_plan.is_some() {
            return Err(Fault::Invalid);
        }
        let report = if let Some(vault) = k.vault.as_deref() {
            independent_vault_group(
                vault,
                &k.model,
                k.evidence.as_deref().ok_or(Fault::Invalid)?,
                k.identity_sha256.as_deref().ok_or(Fault::Invalid)?,
                &k.from,
                &k.from_vault,
                k.test_recovery,
            )?
        } else {
            match (k.evidence.as_deref(), k.from.is_empty()) {
                (Some(path), _) if k.test_recovery => independent_recovery_test(
                    &k.model,
                    path,
                    k.identity_sha256.as_deref().ok_or(Fault::Invalid)?,
                    &k.from,
                )?,
                (None, false) => return Err(Fault::Invalid),
                (Some(path), false) => independent_check_with_donors(
                    &k.model,
                    path,
                    k.identity_sha256.as_deref().ok_or(Fault::Invalid)?,
                    &k.from,
                )?,
                (Some(path), true) => {
                    independent_check(&k.model, path, k.identity_sha256.as_deref())?
                }
                (None, true) => match inspect_unconfirmed_model(&k.model) {
                    Ok(report) => report,
                    Err(fault) => return Ok(error("recovery.verify", fault)),
                },
            }
        };
        if report.get("intact") != Some(&Value::Bool(true)) {
            let fault = if report.get("altered") == Some(&Value::Bool(true)) {
                Fault::Altered
            } else if report.get("integrity_matches") == Some(&Value::Bool(true)) {
                Fault::UnknownIdentity
            } else {
                Fault::Damage
            };
            let (code, mut value) = error("recovery.verify", fault);
            if let Some(e) = value.get_mut("error").and_then(Value::as_object_mut) {
                e.insert("inspection".into(), report);
            }
            return Ok((code, value));
        }
        return Ok((0, success("recovery.verify", report, &[t("independent")])));
    }
    #[cfg(windows)]
    {
        Err(Fault::Unsupported)
    }
    #[cfg(unix)]
    {
        restore(k)
    }
}
#[cfg(all(test, any(unix, windows)))]
#[test]
fn donor_checks_require_independent_evidence_before_filesystem_access() -> Result<()> {
    let args = [
        "rlq-recover",
        "verify",
        "model",
        "--from",
        "first",
        "--from",
        "second",
    ];
    let verify = |extra: &[&str]| -> Result<Kit> {
        Kit::try_parse_from(args.iter().chain(extra).copied()).map_err(|_| Fault::Invalid)
    };
    assert_eq!(recovery(verify(&[])?), Err(Fault::Invalid));
    assert_eq!(
        recovery(verify(&["--evidence", "proof"])?),
        Err(Fault::Invalid)
    );
    assert!(verify(&["--identity-sha256", &"0".repeat(64)]).is_err());
    let kit = verify(&["--evidence", "proof", "--identity-sha256", &"0".repeat(64)])?;
    assert_eq!(kit.from, ["first", "second"]);
    let flags = [
        "--evidence",
        "proof",
        "--identity-sha256",
        &"0".repeat(64),
        "--from-vault",
        "backup",
        "--from-vault",
        "other",
    ];
    assert!(verify(&flags).is_err());
    let with_vault = Kit::try_parse_from(
        args.iter()
            .chain(&flags)
            .copied()
            .chain(["--vault", "primary"]),
    )
    .map_err(|_| Fault::Invalid)?;
    assert_eq!(with_vault.from_vault, ["backup", "other"]);
    assert!(verify(&["--test-recovery", "--evidence", "proof"]).is_err());
    assert!(verify(&["--test-recovery", "--identity-sha256", &"0".repeat(64)]).is_err());
    Ok(())
}
#[cfg(unix)]
fn restore(k: Kit) -> Result<(u8, Value)> {
    let input = Input::Restore {
        model: k.model,
        to: k.to.ok_or(Fault::Invalid)?,
        evidence: k.evidence.ok_or(Fault::Invalid)?,
        identity_sha256: k.identity_sha256,
        from: k.from,
    };
    let p = match k.apply_plan {
        Some(path) => local::load(&path)?,
        None => Emergency::preview(input.clone())?.plan().clone(),
    };
    let warnings = [t("independent"), t("independence"), t("restore-intent")];
    if k.dry_run {
        return Ok((0, success(input.id(), json!(p), &warnings)));
    }
    if !k.yes {
        return Ok((
            4,
            json!({"schema":1,"ok":false,"action":input.id(),"error":{"code":"NEEDS_APPROVAL","message":t("approval"),"plan":p,"safe":t("safe"),"next":["rlq-recover --help"]},"warnings":warnings}),
        ));
    }
    let data = Emergency::apply(input, &p, Approval::script(&p))?;
    Ok((0, success("recovery.restore", data, &warnings)))
}
pub fn recover() -> ExitCode {
    #[cfg(windows)]
    return with_cli_stack(run_recovery);
    #[cfg(not(windows))]
    run_recovery()
}
fn run_recovery() -> ExitCode {
    let json = std::env::args_os().any(|a| a == "--json");
    let result = if std::env::args_os().any(|a| a == "--help" || a == "--version") {
        let key = if std::env::args_os().any(|a| a == "--version") {
            "version"
        } else if cfg!(windows) {
            "kit-windows"
        } else {
            "kit"
        };
        Ok((0, success("help", json!(t(key)), &[])))
    } else {
        #[cfg(any(unix, windows))]
        {
            Kit::try_parse()
                .map_err(|_| Fault::Invalid)
                .and_then(recovery)
        }
        #[cfg(not(any(unix, windows)))]
        {
            Err(Fault::Unsupported)
        }
    };
    let (code, value) = result.unwrap_or_else(|f| error("recovery", f));
    let message = output(&value, json, false);
    if emit(!json && code != 0, &message).is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::from(code)
}

#[derive(clap::Args)]
struct SaveArgs {
    #[arg(long,requires_all=["plan","verify_key"],conflicts_with_all=["folder","later"])]
    engine_version: Option<String>,
    #[arg(long,requires_all=["plan","engine_version"],conflicts_with_all=["folder","later"])]
    verify_key: Option<String>,
    #[arg(long,requires="engine_version",conflicts_with_all=["folder","later"])]
    engine_from: Option<PathBuf>,
    #[arg(long,requires="engine_version",conflicts_with_all=["folder","later","all_engines"])]
    engine_target: Option<String>,
    #[arg(long,requires="engine_version",conflicts_with_all=["folder","later"])]
    all_engines: bool,
    #[arg(long, requires = "folder")]
    resume_check: Option<String>,
    #[arg(long, requires = "folder")]
    limit: Option<String>,
    #[arg(long, requires = "folder")]
    between: Option<String>,
    #[arg(long)]
    sha256: Option<String>,
    #[arg(long)]
    alternative_for: Option<String>,
    #[arg(long)]
    variant: Option<String>,
    #[arg(long)]
    use_hf_token: bool,
    #[arg(long, requires = "use_hf_token")]
    allow_hf_token_file: bool,
    #[arg(long, default_value = "main")]
    revision: String,
    #[arg(long)]
    include: Vec<String>,
    #[arg(long)]
    exclude: Vec<String>,
    #[arg(long,conflicts_with_all=["folder","plan","name","variant","sha256","alternative_for","include","exclude","use_hf_token"])]
    later: Option<String>,
    #[arg(required_unless_present_any=["plan","later"])]
    folder: Option<String>,
    #[arg(long,requires="uses",conflicts_with_all=["folder","name","variant","sha256","alternative_for","include","exclude","use_hf_token"])]
    plan: Option<String>,
    #[arg(long = "for", requires = "plan")]
    uses: Option<String>,
    #[arg(long, requires = "plan")]
    broader: bool,
    #[arg(long, requires = "plan")]
    to: Option<String>,
    #[arg(long)]
    name: Option<String>,
}

#[test]
fn release_gaps_are_visible_with_a_complete_standard_set() {
    let display = text(&serde_json::json!({"engine_versions":[], "latest":{
        "tag":"v1.2.3","standard":{"complete":true},
        "extended":{"missing":["linux-arm64-cpu"], "without_digest":["windows-x64-cpu"]}
    }}));
    assert!(display.contains("linux-arm64-cpu"));
    assert!(display.contains("windows-x64-cpu"));
    assert!(display.contains(&t("engines-unavailable")));
    assert!(display.contains(&t("engines-no-digest")));
}

#[test]
fn release_comparison_distinguishes_unavailable_evidence_and_conflict() {
    for (status, label) in [
        ("sha256_matched", "engine-checksum-matched"),
        ("no_digest", "engine-checksum-absent"),
        ("unlisted", "engine-unlisted"),
    ] {
        let display = text(
            &serde_json::json!({"engine_versions":[{"version":"v1.2.3","source_commit_matched":true,
            "inventories":[{"target":"macos-arm64-metal","release_comparison":status,"publisher_digest":true}]}]}),
        );
        assert!(display.contains(&t("engine-source-matched")));
        assert!(display.contains(&t(label)));
        assert_eq!(
            display.contains(&t("engine-checksum-matched")),
            status == "sha256_matched"
        );
    }
    let (exit, report) = error("engines.list", Fault::EngineConflict);
    assert_eq!(exit, 6);
    assert_eq!(
        report.pointer("/error/code").and_then(Value::as_str),
        Some("ALTERED")
    );
}

#[test]
fn fat_limit_explains_drive_choice_and_data_loss() {
    let (status, value) = error("save", Fault::FatLimit);
    assert_eq!(status, 8);
    assert_eq!(
        value.pointer("/error/code").and_then(Value::as_str),
        Some("NOT_ENOUGH_SPACE")
    );
    let message = value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(
        message.contains("4 GiB")
            && message.contains("another drive")
            && message.contains("erases")
    );
    assert_eq!(error("save", Fault::FatWrite).0, 2);
}

#[test]
fn storage_errors_keep_the_public_code_and_distinct_advice() {
    use rlq_actions::StorageIssue::*;
    for (issue, key) in [
        (DeviceIo, "device-io"),
        (DeviceUnavailable, "device-unavailable"),
        (Permission, "device-permission"),
        (ReadOnly, "device-read-only"),
        (VaultMount, "device-vault-mount"),
        (VaultPermissions, "device-vault-permissions"),
    ] {
        let (status, report) = error("check", Fault::StorageIssue(issue));
        assert_eq!(status, 6);
        assert_eq!(
            report.pointer("/error/code"),
            Some(&json!("CHECK_INCOMPLETE"))
        );
        assert_eq!(report.pointer("/error/message"), Some(&json!(t(key))));
        assert_ne!(t(key), key);
        assert_eq!(json!(Fault::StorageIssue(issue)), json!("STORAGE"));
    }
}

#[test]
fn lower_bound_never_promises_a_memory_fit() {
    for (rating, label) in [
        ("graphics", "fit-graphics"),
        ("system", "fit-system"),
        ("too_large", "fit-large"),
    ] {
        for qualified in [true, false] {
            let output = text(&json!({"estimates":[{"estimate":{
                "rating":rating, "qualified":qualified, "kv_bytes":(!qualified).then_some(1024)
            }}]}));
            assert_eq!(
                output.contains(&t(label)),
                !qualified || rating == "too_large"
            );
            assert_eq!(
                output.matches(&t("fit-qualified")).count(),
                usize::from(qualified)
            );
        }
    }
}

#[test]
fn display_fields_keep_direction_and_line_controls_visible() -> serde_json::Result<()> {
    let raw =
        "模型\u{061c}\u{200e}\u{200f}\u{2028}\u{2029}\u{202e}\u{2066}\u{2069}\u{0085}\u{001b}é";
    let shown = safe(raw);
    assert_eq!(
        shown,
        r"模型\u061c\u200e\u200f\u2028\u2029\u202e\u2066\u2069\u0085\u001bé"
    );
    let data = json!({"name":raw,"other":"a\nb"});
    let pretty = safe_json(&data);
    assert!(pretty.contains(r"\u2028\u2029"));
    assert_eq!(serde_json::from_str::<Value>(&pretty)?, data);
    Ok(())
}

#[test]
fn preview_shortfall_has_exact_counts_and_localized_advice() {
    let (code, report) = error(
        "save",
        Fault::SpaceShortfall {
            needed_bytes: 6_000_000_001,
            free_bytes: 6_000_000_000,
        },
    );
    assert_eq!(code, 8);
    assert_eq!(
        report.pointer("/error/needed_bytes"),
        Some(&json!(6_000_000_001u64))
    );
    assert_eq!(
        report.pointer("/error/free_bytes"),
        Some(&json!(6_000_000_000u64))
    );
    assert_eq!(report.pointer("/error/shortfall_bytes"), Some(&json!(1)));
    let shown = output(&report, false, false);
    assert!(shown.contains("2 GiB") && shown.contains("Additional local space needed  1 B"));
    assert!(
        error("save", Fault::InsufficientSpace)
            .1
            .pointer("/error/shortfall_bytes")
            .is_none()
    );
}
