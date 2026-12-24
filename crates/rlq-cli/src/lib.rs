#![forbid(unsafe_code)]
use clap::{Parser, Subcommand};
use rlq_actions::*;
use serde_json::{Value, json};
#[cfg(unix)]
use std::io::{IsTerminal, Read};
use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

#[derive(Parser, Default)]
#[command(disable_help_flag = true, disable_help_subcommand = true)]
struct Options {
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
enum Cmd {
    Save {
        folder: String,
        #[arg(long)]
        name: Option<String>,
    },
    List {
        model: Option<String>,
    },
    Check {
        model: String,
        #[arg(long)]
        no_repair: bool,
        #[arg(long)]
        from: Vec<String>,
        #[arg(long)]
        restore_to: Option<String>,
    },
    Copy {
        drive: String,
        #[arg(long)]
        model: String,
    },
    Add {
        folder: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value = "folder")]
        source: String,
        #[arg(long)]
        item: Option<String>,
        #[arg(long)]
        discover: bool,
    },
    Remove {
        model: String,
    },
    Undo,
    Log,
    Trash {
        #[arg(value_parser=["list"])]
        action: String,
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
enum Drive {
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
        #[arg(value_parser=["priority"])]
        field: String,
        model: String,
        #[arg(value_parser=["high","normal"])]
        value: String,
    },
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
    s.chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .collect()
}
fn text(data: &Value) -> String {
    if let Some(s) = data.as_str() {
        return s.lines().map(safe).collect::<Vec<_>>().join("\n");
    }
    if let Some(models) = data.get("models").and_then(Value::as_array) {
        let mut out = if models.is_empty() {
            t("empty")
        } else {
            t("independence")
        };
        for m in models {
            if let (Some(name), Some(id), Some(size)) = (
                m.get("name").and_then(Value::as_str),
                m.get("id").and_then(Value::as_str),
                m.get("total_bytes").and_then(Value::as_u64),
            ) {
                out.push_str(&format!(
                    "\n{}  {:.2} MB\n  {}",
                    safe(name),
                    size as f64 / 1e6,
                    safe(id)
                ));
            }
        }
        if let Some(map) = data.get("remembered").and_then(Value::as_object) {
            out.push_str(&format!("\n{}", t("historical")));
            for (id, v) in map {
                out.push_str(&format!(
                    "\n{}  {}",
                    safe(id),
                    v.get("seen").unwrap_or(&Value::Null)
                ));
            }
        }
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
fn error(action: &str, f: Fault) -> (u8, Value) {
    let (status, code) = f.status();
    let msg = if f == Fault::Invalid {
        t("invalid")
    } else {
        t("failed")
    };
    (
        status,
        json!({"schema":1,"action":action,"ok":false,"error":{"code":code,"message":msg,"safe":t("safe"),"next":["reliquary --help"]},"warnings":[]}),
    )
}

#[cfg(unix)]
mod local;
pub fn main() -> ExitCode {
    let json = std::env::args_os().any(|a| a == "--json");
    #[cfg(unix)]
    let mut action = "cli";
    #[cfg(not(unix))]
    let action = "cli";
    let result = Options::try_parse()
        .map_err(|_| Fault::Invalid)
        .and_then(|o| {
            if o.help || o.version {
                return Ok((
                    0,
                    success(
                        "help",
                        json!(t(if o.version { "version" } else { "help" })),
                        &[],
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
                    Ok((0, success("help", json!(t("help")), &[])))
                } else {
                    Err(Fault::Unsupported)
                }
            }
        });
    let (code, value) = result.unwrap_or_else(|f| error(action, f));
    let msg = if json {
        value.to_string()
    } else {
        let mut lines = vec![];
        if let Some(w) = value.get("warnings").and_then(Value::as_array) {
            lines.extend(w.iter().filter_map(Value::as_str).map(String::from));
        }
        if let Some(v) = value.get("data") {
            lines.push(text(v));
        }
        if let Some(e) = value.get("error") {
            for k in ["code", "message", "safe"] {
                if let Some(s) = e.get(k).and_then(Value::as_str) {
                    lines.push(s.into());
                }
            }
            if let Some(p) = e.get("plan") {
                lines.push(text(p));
            }
        }
        lines.join("\n")
    };
    if emit(!json && code != 0, &msg).is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::from(code)
}
