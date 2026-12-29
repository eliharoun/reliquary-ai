use rlq_actions::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env,
    io::{self, BufRead, Read, Write},
    path::PathBuf,
};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
enum Request {
    List {
        drive: Option<String>,
    },
    Specs {
        model: String,
    },
    Organize {
        revision: String,
        change: Organization,
    },
    Cancel,
    Approve {
        hash: String,
    },
    Create {
        folder: String,
        name: String,
    },
    Register {
        folder: String,
    },
    Save {
        folder: String,
        name: Option<String>,
    },
    Repair {
        model: String,
    },
    Copy {
        model: String,
        target: String,
        donor: Option<String>,
    },
    Inspect {
        model: String,
    },
    Verify {
        model: String,
        target: String,
    },
}
struct Session {
    home: PathBuf,
    drives: Vec<ConnectedVault>,
    selected: Option<String>,
    review: Option<DesktopReview>,
}
impl Session {
    fn path(&self, id: &str) -> Result<PathBuf> {
        self.drives
            .iter()
            .find(|d| d.id == id)
            .ok_or(Fault::Missing)?
            .confirm(&self.home)
    }
    fn current(&self) -> Result<Context> {
        Context::desktop(
            self.home.clone(),
            self.path(self.selected.as_deref().ok_or(Fault::Missing)?)?,
        )
    }
    fn list(&mut self, drive: Option<String>) -> Result<Value> {
        let catalogue = history(&self.home)?;
        self.drives.clear();
        let mut rows = vec![];
        for (id, d) in &catalogue.drives {
            let connected = connected_vaults(&self.home, std::slice::from_ref(id))
                .ok()
                .and_then(|mut v| v.pop());
            rows.push(
                json!({"id":id,"label":connected.as_ref().map(|c|&c.label).or(d.label.as_ref()),
                "path":d.path,"seen":d.seen,"free":connected.as_ref().map(|c|c.free_bytes)}),
            );
            self.drives.extend(connected);
        }
        self.selected = match drive {
            Some(id) => Some(id),
            None => match select_vault(
                &self.home,
                &env::current_exe().map_err(|_| Fault::Invalid)?,
                false,
            ) {
                Ok(VaultChoice::Known(path)) => self
                    .drives
                    .iter()
                    .find(|d| d.confirm(&self.home).ok().as_ref() == Some(&path))
                    .map(|d| d.id.clone()),
                _ => None,
            },
        };
        let mut data = json!({"drives":rows});
        if let Some(id) = &self.selected {
            let inventory = || -> Result<Value> {
                let cx = self.current()?;
                let (models, evidence) = cx.inventory()?;
                let groups = cx.protection(&models, &catalogue)?;
                let unfinished = cx.unfinished()?;
                self.path(id)?;
                Ok(
                    json!({"id":id,"organizer":cx.organizer().ok(),"evidence":evidence,"models":models,"groups":groups,"unfinished":unfinished}),
                )
            };
            data = match inventory() {
                Ok(collection) => json!({"drives":rows,"collection":collection}),
                Err(f) => json!({"drives":rows,"issue":f.status().1}),
            };
        }
        Ok(data)
    }
    fn handle(&mut self, req: Request) -> Result<Value> {
        let pending = self.review.take();
        let (cx, input) = match req {
            Request::List { drive } => return self.list(drive),
            Request::Specs { model } => return self.current()?.desktop_specs(&model),
            Request::Organize { revision, change } => {
                return self.current()?.organize(&revision, change);
            }
            Request::Cancel => return Ok(Value::Null),
            Request::Approve { hash } => {
                let review = pending.ok_or(Fault::Replay)?;
                let output = review.approve(&hash, |e| {
                    let message = translate(&e.message_key);
                    let _ = emit(&json!({"event":e,"message":message}));
                })?;
                return Ok(json!(output));
            }
            Request::Create { folder, name } => {
                if std::path::Path::new(&name).file_name() != Some(std::ffi::OsStr::new(&name)) {
                    return Err(Fault::Invalid);
                }
                (
                    Context::desktop(self.home.clone(), PathBuf::from(folder).join(&name))?,
                    Input::Create { name },
                )
            }
            Request::Register { folder } => (
                Context::desktop(self.home.clone(), folder.into())?,
                Input::Register,
            ),
            Request::Save { folder, name } => (
                self.current()?,
                Input::Add {
                    name: name.map_or_else(|| archive_name(&folder), Ok)?,
                    source: folder,
                    kind: "folder".into(),
                    item: None,
                },
            ),
            Request::Repair { model } => (self.current()?, Input::Check { model }),
            Request::Copy {
                model,
                target,
                donor,
            } => {
                let path = |id: String| {
                    self.path(&id)?
                        .into_os_string()
                        .into_string()
                        .map_err(|_| Fault::Invalid)
                };
                (
                    self.current()?,
                    Input::Copy {
                        model,
                        to: path(target)?,
                        from: donor.map(path).transpose()?.into_iter().collect(),
                    },
                )
            }
            Request::Inspect { model } => {
                let scan = self.current()?.inspect(&model)?;
                return Ok(json!({"scan":scan,"issue":scan.fault().map(|f|f.status().1)}));
            }
            Request::Verify { model, target } => {
                self.path(&target)?;
                return Ok(json!(self.current()?.verify_backup(Some(&model), &target)?));
            }
        };
        let review = DesktopReview::prepare(cx, input)?;
        let plan = json!(review.plan());
        self.review = Some(review);
        Ok(plan)
    }
}
fn emit(value: &Value) -> io::Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, value)?;
    out.write_all(b"\n")?;
    out.flush()
}
pub fn run() -> io::Result<()> {
    let home = env::var_os("RELIQUARY_HOME")
        .map(PathBuf::from)
        .map_or_else(default_home, Ok)
        .map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut session = Session {
        home,
        drives: vec![],
        selected: None,
        review: None,
    };
    let mut input = io::stdin().lock();
    loop {
        let mut line = Vec::new();
        if input.by_ref().take(65536).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if !line.ends_with(b"\n") {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let response = match serde_json::from_slice(&line) {
            Ok(request) => session.handle(request),
            Err(_) => {
                session.review = None;
                Err(Fault::Invalid)
            }
        };
        emit(&match response {
            Ok(v) => json!({"result":v}),
            Err(
                e @ Fault::SpaceShortfall {
                    needed_bytes,
                    free_bytes,
                },
            ) => json!({
                "error":e.status().1, "needed_bytes":needed_bytes, "free_bytes":free_bytes,
                "shortfall_bytes":needed_bytes.saturating_sub(free_bytes)
            }),
            Err(e) => json!({"error":e.status().1}),
        })?;
    }
}
