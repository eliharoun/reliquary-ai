//! A temporary content-addressed nonce tests provider visibility. It never
//! includes a model digest, user path or data from the vault.
use super::*;
use crate::records;

impl Directory {
    fn blobs(&self) -> Result<Directory> {
        self.controlled()?;
        let dir = self.child("blobs")?;
        let meta = dir.file.metadata()?;
        ensure(meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & 0o022 == 0)?;
        Ok(dir)
    }
    pub fn ollama_store(&self) -> Result<Object> {
        Ok(self.blobs()?.identity())
    }

    pub fn probe_ollama(
        &self,
        expected: Object,
        mut visible: impl FnMut(&str) -> Option<bool>,
    ) -> Result<()> {
        let dir = self.blobs()?;
        ensure(dir.identity() == expected)?;
        let mut nonce = [0u8; 32];
        getrandom::fill(&mut nonce).map_err(|_| INVALID)?;
        let hash = records::digest(&nonce);
        let name = format!("sha256-{hash}");
        ensure(visible(&hash) == Some(false) && self.ollama_store()? == expected)?;
        let mut file = dir.open(&name, OFlags::RDWR | OFlags::CREATE | OFlags::EXCL)?;
        let written = (|| -> Result<()> {
            file.write_all(&nonce)?;
            file.sync_all()?;
            dir.same(&name, &file)?;
            dir.file.sync_all()?;
            Ok(())
        })();
        let stamp = Stamp::read(&file)?;
        let observed = written.is_ok() && visible(&hash) == Some(true);
        // Even on transport failure remove only the unchanged file we hold.
        ensure(self.ollama_store()? == expected && stamp == Stamp::read(&file)?)?;
        dir.same(&name, &file)?;
        fs::unlinkat(&dir.file, &name, AtFlags::empty())?;
        dir.file.sync_all()?;
        written?;
        ensure(observed && visible(&hash) == Some(false) && self.ollama_store()? == expected)
    }
}

#[test]
fn visibility_and_guarded_removal() -> Result<()> {
    let temp = std::env::temp_dir().canonicalize()?;
    let leaf = crate::fsx::temporary()?;
    let root = Directory::absolute(&temp)?.mkdir(&leaf)?;
    let blobs = root.mkdir("blobs")?;
    let id = root.ollama_store()?;
    let path = temp.join(&leaf).join("blobs");
    for replies in [
        [Some(false), Some(true), Some(false)],
        [Some(false), None, None],
        [Some(false), Some(false), None],
        [Some(false), Some(true), Some(true)],
        [Some(true), None, None],
    ] {
        let mut iter = replies.into_iter().enumerate();
        let ok = root.probe_ollama(id, |hash| {
            let (index, reply) = iter.next()?;
            let probe = path.join(format!("sha256-{hash}"));
            assert_eq!(probe.exists(), index == 1);
            if index == 1 {
                let bytes = std::fs::read(probe).ok()?;
                assert_eq!(bytes.len(), 32);
                assert_eq!(records::digest(&bytes), hash);
            }
            reply
        });
        assert_eq!(
            ok.is_ok(),
            replies == [Some(false), Some(true), Some(false)]
        );
        assert!(blobs.entries()?.is_empty());
    }
    let mut first = true;
    assert!(
        root.probe_ollama(id, |hash| {
            if first {
                first = false;
                return Some(false);
            }
            let probe = path.join(format!("sha256-{hash}"));
            std::fs::rename(&probe, path.join("original")).ok()?;
            std::fs::write(&probe, b"keep").ok()?;
            Some(true)
        })
        .is_err()
    );
    assert_eq!(blobs.entries()?.len(), 2);
    std::fs::remove_dir_all(temp.join(leaf))?;
    Ok(())
}
