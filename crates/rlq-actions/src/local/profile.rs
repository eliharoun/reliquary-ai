//! An approval follows one profile, or one absent child of a held parent.
use super::*;

pub(super) struct Profile {
    dir: Directory,
    absent: bool,
    host: Option<Uuid>,
}

impl Profile {
    pub(super) fn capture(cx: &Context) -> Result<Self> {
        match cx.local(false)? {
            Some(dir) => Ok(Self {
                host: optional(dir.local_id(false))?,
                dir,
                absent: false,
            }),
            None => Ok(Self {
                dir: parent(&cx.home)?.0,
                absent: true,
                host: None,
            }),
        }
    }

    pub(super) fn binding(&self, cx: &Context) -> Result<String> {
        let id = self.dir.identity();
        digest(&(
            "rlq-profile-v1",
            &cx.home,
            &cx.vault,
            self.absent,
            id.device,
            id.inode,
            self.host,
        ))
    }

    pub(super) fn verify(&self, cx: &Context, expected: &str) -> Result<()> {
        self.dir.verify().map_err(|_| Fault::Changed)?;
        if self.binding(cx)? != expected || Self::capture(cx)?.binding(cx)? != expected {
            return Err(Fault::Changed);
        }
        Ok(())
    }

    /// Only used to make a fresh preview hint after an interrupted first write.
    /// A receipt is not permission to resume or evidence about staged bytes.
    pub(super) fn retry_binding(mut self, cx: &Context, p: &Plan) -> Result<String> {
        let current = self.binding(cx)?;
        if current == p.private_context {
            return Ok(current);
        }
        if self.absent || self.host.is_none() {
            return Err(Fault::Changed);
        }
        let id = records::id(&p.plan_id).map_err(|_| Fault::Invalid)?;
        let mut receipt = Vec::new();
        self.dir
            .read(&format!("{id}.receipt"))?
            .take(65)
            .read_to_end(&mut receipt)
            .map_err(Failure::from)?;
        if receipt != p.plan_hash.as_bytes() {
            return Err(Fault::Changed);
        }
        self.verify(cx, &current)?;
        self.host = None;
        if self.binding(cx)? != p.private_context {
            self.dir = parent(&cx.home)?.0;
            self.absent = true;
            if self.binding(cx)? != p.private_context {
                return Err(Fault::Changed);
            }
        }
        Ok(current)
    }

    pub(super) fn activate(
        mut self,
        cx: &Context,
        plan: &Plan,
    ) -> Result<(Directory, Uuid, String)> {
        self.verify(cx, &plan.private_context)?;
        let init = matches!(
            plan.input,
            Input::Adopt {
                initialize: true,
                ..
            } | Input::CacheEngine {
                initialize: true,
                ..
            }
        );
        if init
            && (!self.absent
                || (self.dir.identity().device, self.dir.identity().inode)
                    != (plan.device, plan.directory))
        {
            return Err(Fault::Changed);
        }
        if self.absent {
            let (_, name) = parent(&cx.home)?;
            self.dir = self.dir.mkdir(name)?;
            self.dir.require_local_write()?;
            self.absent = false;
        }
        if self.host.is_none() {
            let host = Uuid::now_v7();
            self.dir.put_new("host.id", host.to_string().as_bytes())?;
            self.host = Some(host);
        }
        let binding = self.binding(cx)?;
        self.verify(cx, &binding)?;
        Ok((self.dir, self.host.ok_or(Fault::Changed)?, binding))
    }
}
