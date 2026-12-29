//! Recovery media is opaque, signed data. A desktop selection cannot be attached
//! to a different operation or treated as permission to run the archive.
use super::*;

impl Context {
    pub(in crate::local) fn kit_source_binding(source: &Path, key: &str) -> Result<String> {
        use rlq_vault::fsx::Stamp;
        records::public(key).map_err(|_| Fault::UnknownIdentity)?;
        let dir = Directory::absolute(source).map_err(kit_identity_error)?;
        let stamp = |name| Stamp::read(&dir.read(name)?);
        let members = ["kit.json", "kit.sig", "kit.tar.gz"]
            .map(stamp)
            .into_iter()
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(kit_identity_error)?;
        let obj = dir.identity();
        digest(&(source, key, obj.device, obj.inode, members))
    }

    pub(in crate::local) fn desktop_kit_selected(&self) -> bool {
        self.caller == "desktop"
            && self.offline
            && self.desktop_kit_source.is_some()
            && self.kit.is_some()
    }

    pub(super) fn check_kit_plan(&self, plan: &Plan) -> Result<()> {
        let (source, key) = self.kit.as_ref().ok_or(Fault::Restricted)?;
        let kit = plan.kit.as_ref().ok_or(Fault::Restricted)?;
        if !self.desktop_kit_selected()
            || source.to_str() != Some(kit.source.as_str())
            || key != &kit.key
            || self.vault.to_str() != Some(plan.destination.as_str())
            || plan.copy_bytes != if kit.present { 0 } else { kit.bytes }
        {
            return Err(Fault::Restricted);
        }
        Ok(())
    }
}

impl DesktopReview {
    pub fn remove_kit(mut context: Context, id: String, key: String) -> Result<Self> {
        if !context.offline_desktop() {
            return Err(Fault::Restricted);
        }
        let input = context.kit_removal_input(id, key)?;
        let plan = context.plan(input)?;
        plan.confirmation()?;
        Ok(Self { context, plan })
    }
    pub fn add_kit(mut context: Context, folder: PathBuf, key: String) -> Result<Self> {
        if !context.offline_desktop() {
            return Err(Fault::Restricted);
        }
        context.select_kit(folder, key)?;
        let plan = context.plan(Input::AddKit)?;
        context.check_kit_plan(&plan)?;
        Ok(Self { context, plan })
    }
}

#[test]
fn desktop_recovery_kit_requires_the_reviewed_source_and_exact_id() -> Result<()> {
    use serde_json::{Value, json};
    use std::fs;

    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let cli = || Context::new(root.join("private"), root.join("vault"), true);
    let source = root.join("source");
    let dir = Directory::absolute(&root)?.mkdir("source")?;
    let kit: Value =
        serde_json::from_str(include_str!("../../../../../tests/contracts/kit-v1.json"))
            .map_err(|_| Fault::Invalid)?;
    let field = |name: &str| kit.get(name).and_then(Value::as_str).ok_or(Fault::Invalid);
    for name in ["kit.json", "kit.sig"] {
        dir.put_new(name, field(name)?.as_bytes())?;
    }
    dir.put_new("kit.tar.gz", b"inert")?;
    let id = field("id")?;
    let key = field("key")?;
    let add = |cx| DesktopReview::add_kit(cx, source.clone(), key.to_owned());
    assert_eq!(cli()?.recovery_kits(None, None), Err(Fault::Missing));
    assert_eq!(
        desktop()?.recovery_kits(None, None)?,
        json!({"recovery_kits":[]})
    );
    assert_eq!(
        desktop()?.recovery_kits(Some(id), Some(key)),
        Err(Fault::Missing)
    );
    assert_eq!(
        desktop()?.recovery_kits(None, Some(key)),
        Err(Fault::Invalid)
    );
    assert_eq!(
        desktop()?.recovery_kits(Some(id), None),
        Err(Fault::Invalid)
    );
    assert!(matches!(add(cli()?), Err(Fault::Restricted)));
    let mut online = desktop()?;
    online.offline = false;
    assert!(online.recovery_kits(None, None).is_err());
    assert!(matches!(add(online), Err(Fault::Restricted)));
    assert!(matches!(
        DesktopReview::prepare(desktop()?, Input::AddKit),
        Err(Fault::Restricted)
    ));
    let mut selected = desktop()?;
    selected.select_kit(source.clone(), key.to_owned())?;
    assert!(selected.recovery_kits(None, None).is_err());
    assert!(
        selected
            .plan(Input::Create {
                name: "other".into()
            })
            .is_err()
    );
    assert!(
        selected
            .plan(Input::CopyAll {
                to: root.join("backup").to_string_lossy().into()
            })
            .is_err()
    );
    assert!(matches!(
        DesktopReview::prepare(selected, Input::Register),
        Err(Fault::Restricted)
    ));

    let review = add(desktop()?)?;
    let p = review.plan();
    assert!(p.trust_change && p.offline && !p.network && !p.execution);
    assert_eq!(p.input, Input::AddKit);
    assert_eq!(p.kit.as_ref().map(|k| k.id.as_str()), Some(id));
    assert!(matches!(Approval::desktop(p), Err(Fault::Restricted)));
    let mut script = cli()?;
    script.select_kit(source.clone(), key.to_owned())?;
    assert_eq!(
        script.apply(&p.input, p, Approval::script(p), |_| {}).err(),
        Some(Fault::Changed)
    );
    for typed in [None, Some(key), Some(&p.plan_id), id.get(..8)] {
        let rejected = add(desktop()?)?;
        let hash = rejected.plan().plan_hash.clone();
        assert_eq!(
            rejected.approve_typed(&hash, typed, |_| {}).err(),
            Some(Fault::Restricted)
        );
    }
    let hash = p.plan_hash.clone();
    fs::rename(source.join("kit.sig"), root.join("saved")).map_err(|_| Fault::Storage)?;
    dir.put_new("kit.sig", field("kit.sig")?.as_bytes())?;
    assert_eq!(
        review.approve_typed(&hash, Some(id), |_| {}).err(),
        Some(Fault::Changed)
    );
    assert_eq!(
        desktop()?.recovery_kits(None, None)?,
        json!({"recovery_kits":[]})
    );
    let install = add(desktop()?)?;
    let plan = install.plan().clone();
    install.approve_typed(&plan.plan_hash, Some(id), |_| {})?;
    assert_eq!(
        desktop()?.recovery_kits(None, None)?,
        json!({"recovery_kits":[{"id":id,"verified":false}]})
    );
    let verified = desktop()?.recovery_kits(Some(id), Some(key))?;
    assert_eq!(verified, cli()?.recovery_kits(None, Some(key))?);
    assert_eq!(
        verified.pointer("/recovery_kits/0/verified"),
        Some(&Value::Bool(true))
    );
    let again = add(desktop()?)?;
    assert!(again.plan().kit.as_ref().is_some_and(|k| k.present));
    assert_eq!(again.plan().copy_bytes, 0);
    let hash = again.plan().plan_hash.clone();
    again.approve_typed(&hash, Some(id), |_| {})?;
    // Simulate interruption between retirement and the final unlink. The
    // persisted signed selection is evidence only, never a reusable grant.
    let cx = desktop()?;
    let v = cx.open()?;
    let local = cx.local(false)?.ok_or(Fault::Missing)?;
    let owner = local.identity_key(false)?;
    let target = disk::KitRemoval::review(&v, id, key, None, &owner)?;
    let operation = Uuid::now_v7();
    let ticket = target.ticket(&v, operation, &owner)?;
    let mut catalogue = cx.catalogue()?;
    let persist = |c: &mut Catalogue, raw: String| {
        c.kit_removals
            .entry(v.id.to_string())
            .or_default()
            .insert(id.to_owned(), raw);
        persist_catalogue(&local, c)
    };
    let remove = || DesktopReview::remove_kit(desktop()?, id.into(), key.into());
    persist(&mut catalogue, ticket.clone())?;
    let installed = format!("kit-{id}");
    let stage = format!("remove-kit-{operation}");
    assert!(
        !remove()?
            .plan()
            .kit_removal
            .as_ref()
            .ok_or(Fault::Invalid)?
            .staged
    );
    assert!(matches!(add(desktop()?), Err(Fault::Changed)));
    v.recovery.promote(
        &installed,
        v.recovery.child(&installed)?.identity(),
        &v.staging,
        &stage,
    )?;
    let staged = root.join("vault/.reliquary/staging").join(&stage);
    fs::remove_file(staged.join("kit.json")).map_err(|_| Fault::Storage)?;
    assert_eq!(
        cli()?.recovery_kits(None, None)?,
        json!({"pending_kit_removals":[id],"recovery_kits":[]})
    );
    assert!(matches!(add(desktop()?), Err(Fault::Changed)));
    persist(&mut catalogue, format!("{ticket}!"))?;
    assert!(remove().is_err());
    persist(&mut catalogue, ticket)?;
    let pending = remove()?;
    let p = pending.plan().clone();
    assert!(p.kit_removal.as_ref().is_some_and(|r| r.staged && r.last));
    assert_eq!(p.files.len(), 2);
    assert!(matches!(Approval::desktop(&p), Err(Fault::Restricted)));
    assert!(matches!(
        pending.approve(&p.plan_hash, |_| {}),
        Err(Fault::Restricted)
    ));
    let ready = remove()?;
    let hash = ready.plan().plan_hash.clone();
    ready.approve_typed(&hash, Some(id), |_| {})?;
    assert!(!staged.exists() && cx.catalogue()?.kit_removals.is_empty());
    assert_eq!(
        desktop()?.recovery_kits(None, None)?,
        json!({"recovery_kits":[]})
    );
    assert!(add(desktop()?).is_ok());
    fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}
