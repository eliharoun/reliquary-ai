//! Host-only transcript saves. The terminal supplies complete turns in memory.
//! Clear works independently of mounted vaults and never accepts caller paths.
use super::*;
use rlq_vault::fsx::{Object, Stamp};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const MAX_FILE: u64 = 2 << 20;
const FOLDER: &str = "chat-history";

struct Review {
    plan: Plan,
    folder: Option<Object>,
    stamps: BTreeMap<String, Stamp>,
}

fn snapshot(
    home: &Directory,
    data: Option<&[u8]>,
    selected: Option<&str>,
    id: Uuid,
    time: i64,
) -> Result<Review> {
    if let Some(chat) = selected {
        records::id(chat).map_err(|_| Fault::Invalid)?;
        if data.is_some() {
            return Err(Fault::Invalid);
        }
    }
    home.require_local_write()?;
    let host = home.local_id(false)?;
    let dir = optional(home.child(FOLDER))?;
    if let Some(folder) = &dir {
        folder.require_local_write()?;
    }
    let folder = dir.as_ref().map(Directory::identity);
    let mut stamps = BTreeMap::new();
    let mut files = vec![];
    let (unit, free) = home.available()?;
    let (input, peak_bytes, copy_bytes, effect) = if let Some(raw) = data {
        if preferences::history_flag(home)? != Some(true) {
            return Err(Fault::Restricted);
        }
        let size = raw.len() as u64;
        if size == 0 || size > MAX_FILE {
            return Err(Fault::Invalid);
        }
        let path = format!("chat-{id}.json");
        if let Some(d) = &dir {
            let items = d.entries()?;
            if items.len() >= 4096
                || items
                    .iter()
                    .any(|(n, _)| n == &path || n == &format!("chat-{id}.partial"))
            {
                return Err(Fault::Changed);
            }
        }
        let peak = (size.div_ceil(unit) + 4)
            .checked_mul(unit)
            .ok_or(Fault::Invalid)?;
        if peak.saturating_add(2 << 30) > free {
            return Err(Fault::InsufficientSpace);
        }
        files.push(Selection {
            path,
            size,
            sha256: records::digest(raw),
        });
        (Input::SaveChat, peak, size, Effect::Change)
    } else {
        let d = dir.as_ref().ok_or(Fault::Missing)?;
        let entries = d.entries().map_err(|_| Fault::Damage)?;
        if entries.is_empty() {
            return Err(Fault::Missing);
        }
        if entries.len() > 4096 {
            return Err(Fault::Unsupported);
        }
        for (path, is_dir) in entries {
            let uid = path
                .strip_prefix("chat-")
                .and_then(|p| {
                    p.strip_suffix(".json")
                        .or_else(|| p.strip_suffix(".partial"))
                })
                .ok_or(Fault::Damage)?;
            records::id(uid).map_err(|_| Fault::Damage)?;
            if is_dir {
                return Err(Fault::Damage);
            }
            if let Some(chat) = selected {
                if chat != uid {
                    continue;
                }
                if !files.is_empty() {
                    return Err(Fault::Damage);
                }
            }
            d.require_private_data(&path).map_err(|_| Fault::Damage)?;
            let mut file = d.read(&path)?;
            let stamp = Stamp::read(&file)?;
            if stamp.len > MAX_FILE {
                return Err(Fault::Damage);
            }
            let mut raw = Vec::new();
            (&mut file)
                .take(MAX_FILE + 1)
                .read_to_end(&mut raw)
                .map_err(|_| Fault::Storage)?;
            if raw.len() as u64 != stamp.len || Stamp::read(&d.read(&path)?)? != stamp {
                return Err(Fault::Changed);
            }
            stamps.insert(path.clone(), stamp);
            files.push(Selection {
                path,
                size: stamp.len,
                sha256: records::digest(&raw),
            });
        }
        d.verify()?;
        let input = if let Some(chat) = selected {
            let file = files.first().ok_or(Fault::Missing)?;
            Input::RemoveChat {
                chat: chat.to_owned(),
                partial: file.path.ends_with(".partial"),
            }
        } else {
            Input::ClearHistory
        };
        (input, 0, 0, Effect::Permanent)
    };
    let mut plan = Plan {
        kit: None,
        inverse: None,
        deletions: vec![],
        version: 1,
        plan_id: id.to_string(),
        created_at: time,
        expires_at: time.checked_add(1800).ok_or(Fault::Invalid)?,
        caller: "cli".into(),
        private_context: digest(&host)?,
        destination: "RELIQUARY_HOME/chat-history".into(),
        input,
        vault_id: None,
        device: home.identity().device,
        directory: home.identity().inode,
        baseline: digest(&(folder.map(|o| (o.device, o.inode)), &stamps))?,
        effect,
        offline: true,
        network: false,
        execution: false,
        disclosure: false,
        trust_change: false,
        permanent: data.is_none(),
        download_bytes: 0,
        engine_damage: vec![],
        dependent_kits: vec![],
        pack_items: vec![],
        remote: None,
        removal: None,
        backup: None,
        kit_removal: None,
        adoption: None,
        vault_contents: Default::default(),
        removal_history: vec![],
        evidence_storage: None,
        batch: vec![],
        web_retry_bytes: None,
        copy_bytes,
        peak_bytes,
        free_bytes: free,
        files,
        plan_hash: String::new(),
    };
    plan.plan_hash = plan.digest()?;
    Ok(Review {
        plan,
        folder,
        stamps,
    })
}
fn desktop_plan(plan: &mut Plan) -> Result<()> {
    if !matches!(plan.input, Input::ClearHistory | Input::RemoveChat { .. }) {
        return Err(Fault::Invalid);
    }
    plan.caller = "desktop".into();
    plan.plan_hash = plan.digest()?;
    Ok(())
}
pub fn desktop_clear_plan(home: &Path) -> Result<Plan> {
    let mut plan = clear_history_plan(home, None)?;
    desktop_plan(&mut plan)?;
    Ok(plan)
}
fn apply(home: &Directory, data: Option<&[u8]>, plan: &Plan, approval: Approval) -> Result<()> {
    let id = records::id(&plan.plan_id).map_err(|_| Fault::Invalid)?;
    if !approval.matches(plan) || plan.digest()? != plan.plan_hash {
        return Err(Fault::Changed);
    }
    let receipt = format!("{id}.receipt");
    let rebuild = || {
        let now = Timestamp::now().as_second();
        if now < plan.created_at || now >= plan.expires_at {
            return Err(Fault::Expired);
        }
        if optional(home.read(&receipt))?.is_some() {
            return Err(Fault::Replay);
        }
        let selected = match &plan.input {
            Input::RemoveChat { chat, .. } => Some(chat.as_str()),
            _ => None,
        };
        let mut review = snapshot(home, data, selected, id, plan.created_at)?;
        if plan.caller == "desktop" {
            desktop_plan(&mut review.plan)?;
        }
        if review.plan.plan_hash != plan.plan_hash {
            return Err(Fault::Changed);
        }
        Ok(review)
    };
    rebuild()?;
    let writer = home.lock(home.local_id(false)?)?;
    let review = rebuild()?;
    writer.verify()?;
    if Timestamp::now().as_second() >= plan.expires_at {
        return Err(Fault::Expired);
    }
    home.put_new(&receipt, plan.plan_hash.as_bytes())?;
    match data {
        Some(bytes) => writer.save_chat(id, bytes, review.folder)?,
        None => {
            let folder = review.folder.ok_or(Fault::Changed)?;
            if let Input::RemoveChat { chat, partial } = &review.plan.input {
                let [file] = review.plan.files.as_slice() else {
                    return Err(Fault::Invalid);
                };
                let stamp = review.stamps.get(&file.path).ok_or(Fault::Changed)?;
                writer.remove_chat(
                    folder,
                    records::id(chat).map_err(|_| Fault::Invalid)?,
                    *partial,
                    *stamp,
                )?;
            } else {
                writer.clear_chats(folder, &review.stamps)?;
            }
        }
    }
    Ok(())
}
pub fn clear_history_plan(home: &Path, stored: Option<&Plan>) -> Result<Plan> {
    deletion_plan(home, None, stored)
}

pub fn remove_chat_plan(home: &Path, chat: &str, stored: Option<&Plan>) -> Result<Plan> {
    records::id(chat).map_err(|_| Fault::Invalid)?;
    deletion_plan(home, Some(chat), stored)
}

pub fn desktop_remove_chat_plan(home: &Path, chat: &str, kind: &str, digest: &str) -> Result<Plan> {
    let mut plan = remove_chat_plan(home, chat, None)?;
    let partial = match kind {
        "partial" => true,
        "saved" => false,
        _ => return Err(Fault::Invalid),
    };
    if !matches!(plan.input, Input::RemoveChat {partial:p,..} if p == partial)
        || !matches!(plan.files.as_slice(), [file] if file.sha256 == digest)
    {
        return Err(Fault::Changed);
    }
    desktop_plan(&mut plan)?;
    Ok(plan)
}

/// Read-only fingerprint for a native Finder selection. Reuse the strict
/// single-file review without retaining an approval or publishing its plan.
pub fn desktop_chat_binding(
    home: &Path,
    chat: &str,
    sha256: &str,
) -> Result<(String, BTreeMap<String, String>)> {
    let dir = Directory::absolute(&host_path(home.to_owned())?)?;
    let Review {
        plan,
        folder,
        stamps,
    } = snapshot(
        &dir,
        None,
        Some(chat),
        Uuid::now_v7(),
        Timestamp::now().as_second(),
    )?;
    let folder = folder.ok_or(Fault::Missing)?;
    let [file] = plan.files.as_slice() else {
        return Err(Fault::Changed);
    };
    if file.size == 0 || file.path != format!("chat-{chat}.json") || file.sha256 != sha256 {
        return Err(Fault::Changed);
    }
    let stamp = stamps.get(&file.path).ok_or(Fault::Changed)?;
    let binding = digest(&(
        "chat-location-v1",
        chat,
        sha256,
        plan.device,
        plan.directory,
        plan.private_context,
        plan.baseline,
    ))?;
    // Describe the exact reviewed objects, never a second path lookup.
    // Decimal strings avoid loss of precision for native device/inode IDs.
    let identity = |device, inode| format!("{device}:{inode}");
    let time = |(seconds, nanos)| format!("{seconds}:{nanos}");
    let observed = BTreeMap::from([
        ("profile".into(), identity(plan.device, plan.directory)),
        ("history".into(), identity(folder.device, folder.inode)),
        ("file".into(), identity(stamp.device, stamp.inode)),
        ("size".into(), stamp.len.to_string()),
        ("modified".into(), time(stamp.modified)),
        ("changed".into(), time(stamp.changed)),
    ]);
    Ok((binding, observed))
}

pub fn saved_chats(home: &Path) -> Result<Value> {
    let plan = match clear_history_plan(home, None) {
        Err(Fault::Missing) => return Ok(json!({"chats":[]})),
        result => result?,
    };
    let mut rows = BTreeMap::new();
    for file in plan.files {
        let (name, suffix) = file.path.split_once('.').ok_or(Fault::Damage)?;
        let id = name.strip_prefix("chat-").ok_or(Fault::Damage)?;
        let row =
            json!({"id":id,"partial":suffix=="partial","size":file.size,"sha256":file.sha256});
        if rows.insert(id.to_owned(), row).is_some() {
            return Err(Fault::Damage);
        }
    }
    Ok(json!({"chats":rows.into_values().rev().collect::<Vec<_>>()}))
}

fn deletion_plan(home: &Path, selected: Option<&str>, stored: Option<&Plan>) -> Result<Plan> {
    let dir = Directory::absolute(&host_path(home.to_owned())?)?;
    if let Some(p) = stored {
        let id = records::id(&p.plan_id).map_err(|_| Fault::Invalid)?;
        let scope = match &p.input {
            Input::ClearHistory => None,
            Input::RemoveChat { chat, .. } => Some(chat.as_str()),
            _ => return Err(Fault::Changed),
        };
        if scope != selected || p.digest()? != p.plan_hash {
            return Err(Fault::Changed);
        }
        if optional(dir.read(&format!("{id}.receipt")))?.is_some() {
            return Err(Fault::Replay);
        }
        let now = Timestamp::now().as_second();
        if now < p.created_at || now >= p.expires_at {
            return Err(Fault::Expired);
        }
        let fresh = snapshot(&dir, None, selected, id, p.created_at)?;
        if p.plan_hash != fresh.plan.plan_hash {
            return Err(Fault::Changed);
        }
        return Ok(fresh.plan);
    }
    Ok(snapshot(
        &dir,
        None,
        selected,
        Uuid::now_v7(),
        Timestamp::now().as_second(),
    )?
    .plan)
}
pub fn clear_history(home: &Path, plan: &Plan, approval: Approval) -> Result<Value> {
    if !matches!(plan.input, Input::ClearHistory | Input::RemoveChat { .. }) {
        return Err(Fault::Invalid);
    }
    let dir = Directory::absolute(&host_path(home.to_owned())?)?;
    apply(&dir, None, plan, approval)?;
    Ok(json!({"removed":plan.files.len(),"operation_id":plan.plan_id}))
}

impl Context {
    /// Freeze the session preference before exchanging the one-time link.
    /// Each save must independently pass the local host's plan review.
    #[cfg(feature = "https")]
    pub async fn browser_session(
        &self,
        model: &str,
        no_history: bool,
        approve: impl FnMut(&Plan) -> Result<Approval> + Send + 'static,
    ) -> Result<rlq_engine::chat::http::Browser> {
        use rlq_engine::{
            chat::http::{Browser, Save},
            gateway::Denied,
        };
        let save = self.chat_saver(no_history, approve)?.map(|mut saver| {
            let callback: Save = Box::new(move |turns| saver(turns).map_err(|_| Denied::Forbidden));
            callback
        });
        Browser::bind_with_history(model, crate::chat_asset, save)
            .await
            .map_err(|_| Fault::Storage)
    }

    /// Bind /save to one host directory at session start. Enabling history
    /// mid-session cannot grant access to earlier messages.
    pub fn chat_saver<'a>(
        &self,
        no_history: bool,
        mut approve: impl FnMut(&Plan) -> Result<Approval> + Send + 'a,
    ) -> Result<Option<Box<crate::SaveTranscript<'a>>>> {
        if self.caller != "cli" {
            return Err(Fault::Restricted);
        }
        if !self.chat_history_enabled(no_history)? {
            return Ok(None);
        }
        let local = self.local(false)?.ok_or(Fault::Missing)?;
        if preferences::history_flag(&local)? != Some(true) {
            return Err(Fault::Restricted);
        }
        let path = self.home.clone();
        Ok(Some(Box::new(move |turns: &[[String; 2]]| {
            if turns.is_empty()
                || turns.len() > 16
                || turns.iter().any(|[q, a]| {
                    q.trim().is_empty()
                        || q.encode_utf16().count() > 16384
                        || a.trim().is_empty()
                        || a.len() > 1 << 20
                })
            {
                return Err(Fault::Invalid);
            }
            let raw = serde_json::to_vec(&json!({"version":1,"turns":turns}))
                .map_err(|_| Fault::Invalid)?;
            let check_home = || -> Result<()> {
                if Directory::absolute(&path)?.identity() != local.identity() {
                    return Err(Fault::Changed);
                }
                Ok(())
            };
            check_home()?;
            let review = snapshot(
                &local,
                Some(&raw),
                None,
                Uuid::now_v7(),
                Timestamp::now().as_second(),
            )?;
            let grant = approve(&review.plan)?;
            check_home()?;
            apply(&local, Some(&raw), &review.plan, grant)
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rlq_engine::gateway::Gateway;

    #[test]
    fn explicit_transcript_save_and_clear() -> Result<()> {
        let tmp = std::env::temp_dir()
            .canonicalize()
            .map_err(|_| Fault::Storage)?;
        let name = format!("rlq-chat-{}", Uuid::now_v7());
        let root = Directory::absolute(&tmp)?.mkdir(&name)?;
        let path = tmp.join(&name);
        let home = path.join("home");
        let vault = path.join("vault");
        let cx = Context::new(home.clone(), vault.clone(), true)?;
        let change = |input: Input| -> Result<()> {
            let p = cx.plan(input)?;
            cx.apply(&p.input, &p, Approval::script(&p), |_| {})?;
            Ok(())
        };
        change(Input::Create {
            name: "demo".into(),
        })?;
        let gateway = Gateway::new(8642, "sample").map_err(|_| Fault::Invalid)?;
        let run = |no_history: bool, accept: bool| -> Result<String> {
            let mut saver = cx.chat_saver(no_history, |p| {
                assert!(p.input == Input::SaveChat && !p.permanent && !p.disclosure && !p.network);
                assert!(!json!(p).to_string().contains("sentinel"));
                if !accept {
                    return Err(Fault::Cancelled);
                }
                Ok(Approval::script(p))
            })?;
            let mut output = vec![];
            crate::terminal_chat(
                &gateway,
                b"sentinel question\n/save\n/quit\n".as_slice(),
                &mut output,
                |_| {
                    Ok(std::iter::once(Ok(
                        json!({"choices":[{"delta":{"content":"visible answer","reasoning_content":"hidden"},"finish_reason":"stop"}]}),
                    )))
                },
                saver.as_deref_mut(),
                || false,
            )?;
            String::from_utf8(output).map_err(|_| Fault::Invalid)
        };
        assert!(run(false, false)?.contains("History is off"));
        change(Input::ChatHistory {
            enabled: Some(true),
        })?;
        assert!(run(true, false)?.contains("History is off"));
        assert_eq!(run(false, false), Err(Fault::Cancelled));
        let folder = home.join(FOLDER);
        assert!(!folder.exists());
        assert!(run(false, true)?.contains("Saved this conversation"));
        let plan = clear_history_plan(&home, None)?;
        assert_eq!(plan.files.len(), 1);
        let file = plan.files.first().ok_or(Fault::Missing)?;
        let saved = std::fs::read(folder.join(&file.path)).map_err(|_| Fault::Storage)?;
        assert_eq!(
            records::parse(&saved).map_err(|_| Fault::Invalid)?,
            json!({"version":1,"turns":[["sentinel question","visible answer"]]})
        );
        for item in root.child("home")?.entries()? {
            if !item.1 {
                let data = std::fs::read(home.join(item.0)).map_err(|_| Fault::Storage)?;
                assert!(!String::from_utf8_lossy(&data).contains("sentinel"));
            }
        }
        let mut saver = cx
            .chat_saver(false, |p| {
                change(Input::ChatHistory {
                    enabled: Some(false),
                })?;
                Ok(Approval::script(p))
            })?
            .ok_or(Fault::Invalid)?;
        assert_eq!(
            saver(&[["no".into(), "save".into()]]),
            Err(Fault::Restricted)
        );
        assert!(clear_history(&home, &plan, Approval::script(&plan)).is_err());
        assert!(folder.exists());
        clear_history(
            &home,
            &plan,
            Approval::permanent(&plan, plan.confirmation()?)?,
        )?;
        assert!(!folder.exists());
        assert!(home.join("identity.key").exists());
        assert_eq!(root.identity(), Directory::absolute(&path)?.identity());
        std::fs::remove_dir_all(path).map_err(|_| Fault::Storage)?;
        Ok(())
    }
}
