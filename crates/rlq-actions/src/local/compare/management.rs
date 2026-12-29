//! Owner-only operations on private comparison bundles. Directory names
//! and timestamps never cross the gallery boundary.
use super::*;
use rlq_vault::fsx::Stamp;
use std::{collections::BTreeMap, time::Instant};

const PAGE: usize = 16;
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Saved,
    Trashed,
    Purging,
}
impl State {
    fn label(self) -> &'static str {
        match self {
            Self::Saved => "saved",
            Self::Trashed => "trashed",
            Self::Purging => "purging",
        }
    }
    fn prefix(self) -> &'static str {
        match self {
            Self::Saved => "comparison-",
            Self::Trashed => ".trash-comparison-",
            Self::Purging => ".purging-comparison-",
        }
    }
    fn folder(self, id: Uuid) -> String {
        format!("{}{id}", self.prefix())
    }
    fn next(self, action: &str) -> Result<Self> {
        match (self, action) {
            (Self::Saved, "trash") => Ok(Self::Trashed),
            (Self::Trashed, "restore") => Ok(Self::Saved),
            (Self::Trashed | Self::Purging, "purge") => Ok(Self::Purging),
            _ => Err(Fault::Invalid),
        }
    }
}
const STATES: [State; 3] = [State::Saved, State::Trashed, State::Purging];
fn token(id: Uuid) -> Result<String> {
    digest(&("comparison-owner-v1", id))
}
fn validate(id: &str) -> Result<()> {
    if id.len() != 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(Fault::Invalid);
    }
    Ok(())
}
type Index = BTreeMap<String, Option<(Uuid, State)>>;
fn index(local: &Directory) -> Result<Index> {
    local.require_local_write()?;
    let mut ids = Index::new();
    for (name, is_dir) in local.entries()? {
        for state in STATES {
            if let Some(raw) = name.strip_prefix(state.prefix())
                && let Ok(id) = records::id(raw)
            {
                ids.entry(token(id)?)
                    .and_modify(|v| *v = None)
                    .or_insert(is_dir.then_some((id, state)));
            }
        }
    }
    local.verify()?;
    Ok(ids)
}
fn selected(local: &Directory, ticket: &str) -> Result<(Uuid, State)> {
    index(local)?
        .remove(ticket)
        .ok_or(Fault::Missing)?
        .ok_or(Fault::Damage)
}
#[derive(PartialEq)]
struct Observed {
    bytes: u64,
    binding: String,
    files: BTreeMap<String, Stamp>,
    stamp: Stamp,
}
fn observe(local: &Directory, id: Uuid, state: State) -> Result<Observed> {
    let folder = local.child(&state.folder(id))?;
    let stamp = folder.comparison_stamp()?;
    let (bytes, binding, files) = receipt::verify(local, id, &folder, state == State::Purging)?;
    if folder.comparison_stamp()? != stamp {
        return Err(Fault::Changed);
    }
    Ok(Observed {
        bytes,
        binding,
        files,
        stamp,
    })
}

pub struct ReportChange {
    local: Directory,
    home: PathBuf,
    host: Uuid,
    id: Uuid,
    path: PathBuf,
    state: State,
    target: State,
    action: String,
    ticket: String,
    seen: Observed,
    preview: Value,
    hash: String,
    start: Instant,
    created: i64,
}
impl ReportChange {
    pub fn list(home: PathBuf, offset: usize) -> Result<Value> {
        if offset > 100_000 || !offset.is_multiple_of(PAGE) {
            return Err(Fault::Invalid);
        }
        let home = host_path(home)?;
        let Some(local) = optional(Directory::absolute(&home))? else {
            return Ok(json!({"reports":[],"offset":offset,"next_offset":null,"unavailable":0}));
        };
        let ids = index(&local)?;
        let mut reports = Vec::new();
        let mut unavailable = 0;
        let next = (ids.len() > offset + PAGE).then_some(offset + PAGE);
        for (ticket, entry) in ids.iter().skip(offset).take(PAGE) {
            if let Some((id, state)) = entry
                && let Ok(row) = observe(&local, *id, *state)
            {
                reports.push(json!({"id":ticket,"bytes":row.bytes,"state":state.label()}));
            } else {
                unavailable += 1;
            }
        }
        if index(&local)? != ids {
            return Err(Fault::Changed);
        }
        Ok(json!({"reports":reports,"offset":offset,"unavailable":unavailable,"next_offset":next}))
    }
    pub fn locate(home: PathBuf, ticket: &str) -> Result<PathBuf> {
        Self::checked_location(home, ticket, None)
    }
    /// Native reveal requests must still match the state displayed to the owner.
    pub fn locate_in(home: PathBuf, ticket: &str, state: &str) -> Result<PathBuf> {
        let expected = match state {
            "saved" => State::Saved,
            "trashed" => State::Trashed,
            _ => return Err(Fault::Invalid),
        };
        Self::checked_location(home, ticket, Some(expected))
    }
    fn checked_location(home: PathBuf, ticket: &str, expected: Option<State>) -> Result<PathBuf> {
        validate(ticket)?;
        let home = host_path(home)?;
        let local = Directory::absolute(&home)?;
        let (id, state) = selected(&local, ticket)?;
        if expected.is_some_and(|s| s != state) {
            return Err(Fault::Changed);
        }
        if state == State::Purging {
            return Err(Fault::Invalid);
        }
        let host = local.local_id(false)?;
        let seen = observe(&local, id, state)?;
        let current = Directory::absolute(&home)?;
        if current.identity() != local.identity()
            || current.local_id(false)? != host
            || selected(&current, ticket)? != (id, state)
            || observe(&current, id, state)? != seen
        {
            return Err(Fault::Changed);
        }
        current.require_local_write()?;
        Ok(home.join(state.folder(id)))
    }
    pub fn review(home: PathBuf, ticket: &str, action: &str) -> Result<Self> {
        validate(ticket)?;
        if !matches!(action, "trash" | "restore" | "purge") {
            return Err(Fault::Invalid);
        }
        let home = host_path(home)?;
        let local = Directory::absolute(&home)?;
        let (id, state) = selected(&local, ticket)?;
        let target = state.next(action)?;
        let host = local.local_id(false)?;
        let seen = observe(&local, id, state)?;
        let created = Timestamp::now().as_second();
        let hash = digest(&(
            "comparison-change-v1",
            Uuid::now_v7(),
            created,
            host,
            &home,
            local.identity(),
            ticket,
            state.label(),
            action,
            &seen.binding,
            seen.stamp,
        ))?;
        let preview = json!({"id":ticket,"bytes":seen.bytes,"state":state.label(),"action":action,"hash":hash});
        let path = home.join(state.folder(id));
        Ok(Self {
            local,
            home,
            host,
            id,
            path,
            state,
            target,
            action: action.into(),
            ticket: ticket.into(),
            seen,
            preview,
            hash,
            start: Instant::now(),
            created,
        })
    }
    pub fn preview(&self) -> &Value {
        &self.preview
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    fn owner(&self) -> Result<()> {
        if self.start.elapsed().as_secs() >= 300
            || !Timestamp::now()
                .as_second()
                .checked_sub(self.created)
                .is_some_and(|n| (0..300).contains(&n))
        {
            return Err(Fault::Expired);
        }
        self.local.require_local_write()?;
        if Directory::absolute(&self.home)?.identity() != self.local.identity()
            || self.local.local_id(false)? != self.host
        {
            return Err(Fault::Changed);
        }
        Ok(())
    }
    pub fn approve(self, hash: &str, confirmation: &str) -> Result<Value> {
        if self.hash != hash {
            return Err(Fault::Changed);
        }
        if confirmation != format!("{} {}", self.action.to_ascii_uppercase(), self.ticket) {
            return Err(Fault::Cancelled);
        }
        self.owner()?;
        let local = &self.local;
        let lock = local.lock(self.host)?;
        let owner = || -> Result<()> {
            lock.verify()?;
            self.owner()
        };
        let exact = || -> Result<()> {
            owner()?;
            if selected(local, &self.ticket)? != (self.id, self.state)
                || observe(local, self.id, self.state)? != self.seen
            {
                return Err(Fault::Changed);
            }
            owner()
        };
        exact()?;
        let target = self.target.folder(self.id);
        let invalid = |_: Fault| Failure::io(ErrorKind::InvalidData);
        if self.state != self.target {
            let source = self.state.folder(self.id);
            let folder = local.child(&source)?;
            local.promote_guarded(&source, folder.identity(), local, &target, || {
                exact().map_err(invalid)
            })?;
        }
        owner()?;
        let current = observe(local, self.id, self.target)?;
        if selected(local, &self.ticket)? != (self.id, self.target)
            || current.binding != self.seen.binding
            || current.files != self.seen.files
        {
            return Err(Fault::Changed);
        }
        if self.target == State::Purging {
            let folder = local.child(&target)?;
            if folder.comparison_stamp()? != current.stamp {
                return Err(Fault::Changed);
            }
            folder.purge_comparison(&current.files, || {
                owner().map_err(invalid)?;
                let remaining = observe(local, self.id, self.target).map_err(invalid)?;
                if remaining
                    .files
                    .iter()
                    .any(|(name, s)| current.files.get(name) != Some(s))
                {
                    return Err(invalid(Fault::Changed));
                }
                Ok(())
            })?;
            if index(local)?.contains_key(&self.ticket) {
                return Err(Fault::Changed);
            }
        }
        owner()?;
        Ok(json!({"id":self.ticket,"action":self.action,"done":true}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> Result<(PathBuf, Directory)> {
        let parent = std::env::temp_dir()
            .canonicalize()
            .map_err(|_| Fault::Storage)?;
        let name = format!("reports-test-{}", Uuid::now_v7());
        let local = Directory::absolute(&parent)?.mkdir(&name)?;
        local.local_id(true)?;
        Ok((parent.join(name), local))
    }
    fn issue(local: &Directory) -> Result<(Uuid, String)> {
        let id = Uuid::now_v7();
        let dir = local.mkdir(&delivery::name(id))?;
        let data = [
            ("report.json", br#"{"prompt":"private-sentinel"}"#.to_vec()),
            ("report.html", b"<p>answer-sentinel</p>".to_vec()),
        ];
        let mut stamps = vec![];
        for (name, bytes) in &data {
            dir.put_new(name, bytes)?;
            stamps.push(Stamp::read(&dir.read(name)?)?);
        }
        receipt::issue(local, id, &dir, &stamps, &data)?;
        Ok((id, token(id)?))
    }
    #[test]
    fn reports_reveal_only_the_selected_state_and_verified_files() -> Result<()> {
        let (home, local) = setup()?;
        let (id, key) = issue(&local)?;
        let locate = |state| ReportChange::locate_in(home.clone(), &key, state);
        assert_eq!(locate("saved")?, home.join(State::Saved.folder(id)));
        assert_eq!(locate("trashed"), Err(Fault::Changed));
        for state in ["", "SAVED", "trash", "purging", "../saved"] {
            assert_eq!(locate(state), Err(Fault::Invalid));
        }
        let trash = State::Trashed.folder(id);
        let saved = State::Saved.folder(id);
        local.promote(&saved, local.child(&saved)?.identity(), &local, &trash)?;
        assert_eq!(locate("saved"), Err(Fault::Changed));
        assert_eq!(locate("trashed")?, home.join(&trash));
        assert_eq!(ReportChange::locate(home.clone(), &key)?, home.join(&trash));
        local.child(&trash)?.put_new("extra", b"unknown")?;
        assert!(locate("trashed").is_err());
        std::fs::remove_dir_all(home).map_err(|_| Fault::Storage)
    }
    #[test]
    fn reports_bind_lifetime_membership_and_interrupted_purge() -> Result<()> {
        let (home, local) = setup()?;
        let (id, key) = issue(&local)?;
        let review = |action| ReportChange::review(home.clone(), &key, action);
        let apply = |change: ReportChange| {
            let hash = change.hash.clone();
            let phrase = format!("{} {key}", change.action.to_ascii_uppercase());
            change.approve(&hash, &phrase)
        };
        assert!(review("purge").is_err());
        let mut expired = review("trash")?;
        expired.created -= 300;
        assert_eq!(apply(expired), Err(Fault::Expired));
        let stale = review("trash")?;
        apply(review("trash")?)?;
        apply(review("restore")?)?;
        assert!(apply(stale).is_err());
        apply(review("trash")?)?;
        let pending = State::Purging.folder(id);
        let trash = State::Trashed.folder(id);
        local.promote(&trash, local.child(&trash)?.identity(), &local, &pending)?;
        let first = review("purge")?;
        std::fs::remove_file(home.join(&pending).join("report.json"))
            .map_err(|_| Fault::Storage)?;
        assert!(apply(first).is_err());
        assert!(review("restore").is_err());
        apply(review("purge")?)?;
        assert!(!home.join(&pending).exists());
        let (second, key) = issue(&local)?;
        let stale = ReportChange::review(home.clone(), &key, "trash")?;
        let path = home.join(delivery::name(second)).join("report.html");
        let original = std::fs::read(&path).map_err(|_| Fault::Storage)?;
        std::fs::remove_file(&path).map_err(|_| Fault::Storage)?;
        local
            .child(&delivery::name(second))?
            .put_new("report.html", &original)?;
        let hash = stale.hash.clone();
        assert!(stale.approve(&hash, &format!("TRASH {key}")).is_err());
        assert!(ReportChange::locate(home.clone(), &key).is_err());
        assert_eq!(
            ReportChange::list(home.clone(), 0)?.get("unavailable"),
            Some(&json!(1))
        );
        std::fs::remove_dir_all(home).map_err(|_| Fault::Storage)
    }
    #[test]
    fn reports_page_unsigned_or_colliding_folders_without_authority() -> Result<()> {
        let (home, local) = setup()?;
        for _ in 0..17 {
            local.mkdir(&delivery::name(Uuid::now_v7()))?;
        }
        let (id, key) = issue(&local)?;
        local.mkdir(&State::Trashed.folder(id))?;
        assert!(ReportChange::review(home.clone(), &key, "trash").is_err());
        for (offset, n, next) in [(0, 16, Some(16)), (16, 2, None)] {
            let view = ReportChange::list(home.clone(), offset)?;
            assert_eq!(
                view,
                json!({"offset":offset,"reports":[],"unavailable":n,"next_offset":next})
            );
        }
        assert!(ReportChange::list(home.clone(), 1).is_err());
        std::fs::remove_dir_all(home).map_err(|_| Fault::Storage)
    }
    #[test]
    #[ignore = "requires built CLI, gallery worker and Python, optionally a native Mac window"]
    fn reports_interfaces() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let (root, base) = setup().map_err(|e| format!("{e:?}"))?;
        let home = root.join("private");
        let local = base.mkdir("private")?;
        local.local_id(true)?;
        let (_, key) = issue(&local).map_err(|e| format!("{e:?}"))?;
        let status = std::process::Command::new("python3")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
            .args(["-B", "tests/reports.py"])
            .arg(&home)
            .arg(key)
            .status()?;
        std::fs::remove_dir_all(root)?;
        assert!(status.success());
        Ok(())
    }
}
