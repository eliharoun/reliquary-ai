//! Sequential repair streams share a budget across parity and both indexes.
use super::*;
use std::cell::Cell;

const INTERVAL: u64 = 8 << 20;

#[test]
fn stops_before_next_interval_and_refuses_changed_output() -> Result<()> {
    let temp = std::env::temp_dir().canonicalize()?;
    let leaf = crate::fsx::temporary()?;
    let root = Directory::absolute(&temp)?.mkdir(&leaf)?;
    let path = temp.join(&leaf);
    let remaining = Cell::new(INTERVAL + 2);
    let allowed = Cell::new(true);
    let check = || ensure(allowed.get());
    let mut a = root.repair_output("a", INTERVAL + 1, &remaining, &check)?;
    let mut b = root.repair_output("b", 1, &remaining, &check)?;
    b.write_all(b"x")?;
    assert!(b.write_all(b"y").is_err());
    b.finish()?;
    let block = [0; 65536];
    for _ in 0..INTERVAL / block.len() as u64 {
        a.write_all(&block)?;
    }
    assert_eq!(remaining.get(), 1);
    allowed.set(false);
    assert!(a.write_all(b"x").is_err());
    assert_eq!(root.read("a")?.metadata()?.len(), INTERVAL);
    allowed.set(true);
    std::fs::rename(path.join("a"), path.join("old"))?;
    root.put_new("a", b"replacement")?;
    assert!(a.write_all(b"x").is_err());
    assert!(a.finish().is_err());
    assert_eq!(root.read("old")?.metadata()?.len(), INTERVAL);
    assert_eq!(std::fs::read(path.join("a"))?, b"replacement");
    remaining.set(u64::MAX);
    let mut full = root.repair_output("full", 1, &remaining, &check)?;
    assert_eq!(
        full.write_all(b"x").err().map(|e| e.kind()),
        Some(io::ErrorKind::StorageFull)
    );
    assert_eq!(root.read("full")?.metadata()?.len(), 0);
    std::fs::remove_dir_all(path)?;
    Ok(())
}

pub(crate) struct RepairOutput<'a> {
    dir: &'a Directory,
    name: &'a str,
    file: File,
    length: u64,
    position: u64,
    until_check: u64,
    remaining: &'a Cell<u64>,
    verify: &'a dyn Fn() -> Result<()>,
}
impl Directory {
    pub(crate) fn repair_output<'a>(
        &'a self,
        name: &'a str,
        length: u64,
        remaining: &'a Cell<u64>,
        verify: &'a dyn Fn() -> Result<()>,
    ) -> Result<RepairOutput<'a>> {
        ensure(length <= remaining.get())?;
        verify()?;
        Ok(RepairOutput {
            dir: self,
            name,
            file: self.fresh(name)?,
            length,
            position: 0,
            until_check: 0,
            remaining,
            verify,
        })
    }
}
impl RepairOutput<'_> {
    fn check(&self) -> Result<()> {
        (self.verify)()?;
        self.dir.controlled()?;
        self.dir.check_private_file(self.name, &self.file)?;
        ensure(self.file.metadata()?.len() == self.position)?;
        let (unit, free) = self.dir.available()?;
        super::super::space([self.remaining.get()], unit, free, false)
            .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
        Ok(())
    }
    pub(crate) fn finish(self) -> Result<()> {
        ensure(self.position == self.length)?;
        self.check()?;
        self.dir.finish(self.name, self.file)?;
        self.dir.require_private_data(self.name)
    }
}
impl Write for RepairOutput<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let n = bytes.len() as u64;
        if n > self.length - self.position || n > self.remaining.get() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if self.until_check == 0 {
            self.check().map_err(|e| match e {
                // write_all retries Interrupted. A refused guard must stop the stream.
                Failure(io::ErrorKind::Interrupted, ..) => io::Error::other(e),
                Failure(_, _, Some(code)) => io::Error::from_raw_os_error(code),
                Failure(kind, ..) => kind.into(),
            })?;
            self.until_check = INTERVAL;
        }
        let part = bytes
            .get(..n.min(self.until_check) as usize)
            .ok_or(io::ErrorKind::InvalidData)?;
        let written = self.file.write(part)?;
        self.position += written as u64;
        self.until_check -= written as u64;
        self.remaining.set(self.remaining.get() - written as u64);
        Ok(written)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
