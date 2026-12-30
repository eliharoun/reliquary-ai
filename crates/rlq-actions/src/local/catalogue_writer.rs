//! One profile lock and a chain of reviewed catalogue revisions per operation.
//! Only a verified publication on the original handle can advance the chain.
use super::*;
use rlq_vault::fsx::{Stamp, Writer};
use std::cell::Cell;

#[cfg(test)]
mod tests;

pub(super) struct CatalogueWriter<'a> {
    local: &'a Directory,
    writer: &'a Writer<'a>,
    profile: &'a dyn Fn() -> Result<()>,
    revision: Cell<Option<Stamp>>,
}

impl<'a> CatalogueWriter<'a> {
    pub(super) fn capture(
        local: &'a Directory,
        writer: &'a Writer<'a>,
        profile: &'a dyn Fn() -> Result<()>,
    ) -> Result<Self> {
        profile()?;
        let revision = Cell::new(writer.catalogue_revision(local)?);
        Ok(Self {
            local,
            writer,
            profile,
            revision,
        })
    }

    pub(super) fn verify(&self) -> Result<()> {
        (self.profile)()?;
        if self.writer.catalogue_revision(self.local)? != self.revision.get() {
            return Err(Fault::Changed);
        }
        Ok(())
    }

    pub(super) fn save(&self, catalogue: &Catalogue) -> Result<()> {
        let raw = serde_json::to_vec(catalogue).map_err(|_| Fault::Invalid)?;
        records::parse(&raw).map_err(|_| Fault::Storage)?;
        self.verify()?;
        let stamp = self
            .writer
            .publish_catalogue(self.revision.get(), &raw, || {
                (self.profile)().map_err(|_| Failure::io(ErrorKind::InvalidData))
            })?;
        self.revision.set(Some(stamp));
        self.verify()
    }
}
