//! Static dependency names and image layouts. Never ask a host loader to inspect a bundle.
mod layout;
use super::{Manifest, Role, macho};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    os::unix::fs::FileExt,
};

fn number<const N: usize>(b: &[u8], i: usize) -> Option<[u8; N]> {
    b.get(i..i.checked_add(N)?)?.try_into().ok()
}
fn short(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(number(b, i)?))
}
fn word(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(number(b, i)?))
}
fn long(b: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes(number(b, i)?))
}
fn string(b: &[u8]) -> Option<&str> {
    let n = b.iter().take(513).position(|x| *x == 0)?;
    let value = b.get(..n)?;
    if n == 0 || !value.iter().all(u8::is_ascii_graphic) {
        return None;
    }
    std::str::from_utf8(value).ok()
}

struct Segment {
    address: u64,
    offset: u64,
    length: u64,
}
struct Image<'a> {
    file: &'a File,
    length: u64,
    remaining: &'a mut usize,
    segments: Vec<Segment>,
}
impl Image<'_> {
    fn read(&mut self, offset: u64, len: usize) -> Option<Vec<u8>> {
        if offset.checked_add(len as u64)? > self.length || len > 4 << 20 {
            return None;
        }
        *self.remaining = self.remaining.checked_sub(len)?;
        let mut buf = Vec::new();
        buf.try_reserve_exact(len).ok()?;
        buf.resize(len, 0);
        self.file.read_exact_at(&mut buf, offset).ok()?;
        Some(buf)
    }
    fn segment(&mut self, address: u64, offset: u64, length: u64) -> Option<()> {
        let end = address.checked_add(length)?;
        if offset.checked_add(length)? > self.length
            || self
                .segments
                .iter()
                .any(|s| address < s.address + s.length && end > s.address)
        {
            return None;
        }
        self.segments.push(Segment {
            address,
            offset,
            length,
        });
        Some(())
    }
    fn map(&self, address: u64) -> Option<(u64, u64)> {
        self.segments.iter().find_map(|s| {
            let delta = address.checked_sub(s.address)?;
            (delta < s.length).then(|| (s.offset + delta, s.length - delta))
        })
    }
    fn mapped(&mut self, address: u64, len: u64) -> Option<Vec<u8>> {
        let (offset, available) = self.map(address)?;
        if len > available {
            return None;
        }
        self.read(offset, usize::try_from(len).ok()?)
    }
}

pub(super) enum Review<'a> {
    Apple(macho::Review<'a>),
    Other(Imports<'a>),
}
pub(super) struct Imports<'a> {
    windows: bool,
    arm: bool,
    libraries: BTreeMap<String, &'a str>,
    programs: BTreeSet<&'a str>,
    remaining: usize,
}
impl<'a> Review<'a> {
    pub(super) fn new(m: &'a Manifest) -> Option<Self> {
        if m.target == "macos-arm64-metal" {
            return Some(Self::Apple(macho::Review::new(m, Role::Server)?));
        }
        let windows = m.target.starts_with("windows-");
        if !windows && !m.target.starts_with("linux-") {
            return None;
        }
        let mut data = Imports {
            windows,
            arm: m.target.contains("-arm64-"),
            libraries: BTreeMap::new(),
            programs: BTreeSet::new(),
            remaining: 64 << 20,
        };
        for f in &m.files {
            match f.role {
                Role::Library => {
                    let leaf = f.path.rsplit('/').next()?;
                    let key = if windows {
                        leaf.to_ascii_lowercase()
                    } else {
                        leaf.to_owned()
                    };
                    if data.system(&key) || data.libraries.insert(key, &f.path).is_some() {
                        return None;
                    }
                }
                Role::Server | Role::Cli | Role::Quantizer => {
                    data.programs.insert(&f.path);
                }
                Role::Notice => {}
            }
        }
        Some(Self::Other(data))
    }
    pub(super) fn inspect(&mut self, path: &str, file: &File) -> Option<BTreeSet<&'a str>> {
        let data = match self {
            Self::Apple(a) => return a.inspect(path, file),
            Self::Other(d) => d,
        };
        let program = data.programs.contains(path);
        let leaf = path.rsplit('/').next()?;
        let name = if data.windows {
            leaf.to_ascii_lowercase()
        } else {
            leaf.to_owned()
        };
        if !program && data.libraries.get(&name).copied() != Some(path) {
            return Some(BTreeSet::new());
        }
        let mut remaining = data.remaining;
        let mut image = Image {
            file,
            length: file.metadata().ok()?.len(),
            remaining: &mut remaining,
            segments: vec![],
        };
        let required = if data.windows {
            data.pe(&mut image, path, program)?
        } else {
            data.elf(&mut image, path, program)?
        };
        data.remaining = remaining;
        Some(required)
    }
}
fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

impl<'a> Imports<'a> {
    fn system(&self, leaf: &str) -> bool {
        if self.windows {
            matches!(
                leaf,
                "kernel32.dll"
                    | "user32.dll"
                    | "advapi32.dll"
                    | "shell32.dll"
                    | "ole32.dll"
                    | "ws2_32.dll"
                    | "bcrypt.dll"
                    | "ntdll.dll"
                    | "ucrtbase.dll"
                    | "msvcrt.dll"
            )
        } else {
            super::ELF_SYSTEM.contains(&leaf)
        }
    }

    fn elf(&self, image: &mut Image<'_>, path: &str, program: bool) -> Option<BTreeSet<&'a str>> {
        // ELF64 little-endian. Use PT_LOAD and PT_DYNAMIC, never section
        // names or assumed file offsets for virtual addresses.
        let h = image.read(0, 64)?;
        if h.get(..7)? != b"\x7fELF\x02\x01\x01"
            || !matches!(h.get(7)?, 0 | 3)
            || short(&h, 18)? != if self.arm { 183 } else { 62 }
            || word(&h, 20)? != 1
            || short(&h, 52)? != 64
            || short(&h, 54)? != 56
            || !(short(&h, 16)? == 3 || (program && short(&h, 16)? == 2))
        {
            return None;
        }
        let count = short(&h, 56)?;
        if !(1..=256).contains(&count) {
            return None;
        }
        let headers = image.read(long(&h, 32)?, usize::from(count) * 56)?;
        layout::elf(image, &h, &headers, self.arm, program)?;
        let mut dynamic = None;
        let mut interpreter = false;
        for row in headers.chunks_exact(56) {
            let (offset, address, size) = (long(row, 8)?, long(row, 16)?, long(row, 32)?);
            match word(row, 0)? {
                2 if dynamic.is_none() => dynamic = Some((address, offset, size)),
                2 => return None,
                3 => {
                    let expected: &[u8] = if self.arm {
                        b"/lib/ld-linux-aarch64.so.1\0"
                    } else {
                        b"/lib64/ld-linux-x86-64.so.2\0"
                    };
                    if !program
                        || interpreter
                        || size != expected.len() as u64
                        || image.read(offset, expected.len())? != expected
                    {
                        return None;
                    }
                    interpreter = true;
                }
                _ => {}
            }
        }
        if interpreter != program {
            return None;
        }
        let (address, offset, size) = dynamic?;
        if size > 4096 * 16 || size % 16 != 0 || image.map(address)?.0 != offset {
            return None;
        }
        let table = image.mapped(address, size)?;
        let mut entries = BTreeMap::new();
        let mut needed = Vec::new();
        let mut ended = false;
        for row in table.chunks_exact(16) {
            let (tag, n) = (long(row, 0)?, long(row, 8)?);
            if ended && (tag != 0 || n != 0) {
                return None;
            }
            match tag {
                0 => ended = true,
                1 if needed.len() < 512 => needed.push(n),
                // Reject text relocations in either encoding.
                22 => return None,
                30 if n & 4 != 0 => return None,
                // Do not accept audit, filter, auxiliary or legacy RPATH entries.
                2..=14
                | 16..=21
                | 23..=30
                | 32..=37
                | 0x6fff_fef5
                | 0x6fff_fff0
                | 0x6fff_fff9..=0x6fff_ffff => {
                    if entries.insert(tag, n).is_some() {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        if !ended {
            return None;
        }
        let names = image.mapped(*entries.get(&5)?, *entries.get(&10)?)?;
        let lookup = |i: u64| string(names.get(usize::try_from(i).ok()?..)?);
        if let Some(n) = entries.get(&14)
            && (program || lookup(*n)? != path.rsplit('/').next()?)
        {
            return None;
        }
        let mut roots = BTreeSet::new();
        if let Some(n) = entries.get(&29) {
            for token in lookup(*n)?.split(':') {
                let dir = match token {
                    "$ORIGIN" => folder(path).to_owned(),
                    _ => macho::local(folder(path), token.strip_prefix("$ORIGIN/")?)?,
                };
                if roots.len() >= 16 || !roots.insert(dir) {
                    return None;
                }
            }
        }
        let mut imports = BTreeSet::new();
        let mut required = BTreeSet::new();
        for n in needed {
            let leaf = lookup(n)?;
            if !imports.insert(leaf) || !rlq_vault::paths::component(leaf) {
                return None;
            }
            if !self.system(leaf) {
                let other = *self.libraries.get(leaf)?;
                required.insert(other);
                if path == other || !roots.contains(folder(other)) {
                    return None;
                }
            }
        }
        Some(required)
    }
}

impl<'a> Imports<'a> {
    fn pe(&self, image: &mut Image<'_>, path: &str, program: bool) -> Option<BTreeSet<&'a str>> {
        let dos = image.read(0, 64)?;
        if dos.get(..2)? != b"MZ" {
            return None;
        }
        let pos = u64::from(word(&dos, 60)?);
        if pos < 64 {
            return None;
        }
        let h = image.read(pos, 24)?;
        let flags = short(&h, 22)?;
        let sections = short(&h, 6)?;
        if h.get(..4)? != b"PE\0\0"
            || short(&h, 4)? != if self.arm { 0xaa64 } else { 0x8664 }
            || !(1..=96).contains(&sections)
            || flags & 2 == 0
            || (flags & 0x2000 != 0) == program
            || short(&h, 20)? != 240
        {
            return None;
        }
        let opt = image.read(pos + 24, 240)?;
        if short(&opt, 0)? != 0x20b || word(&opt, 108)? != 16 {
            return None;
        }
        let directory = |i: usize| -> Option<(u64, u64)> {
            let n = 112 + i * 8;
            Some((word(&opt, n)?.into(), word(&opt, n + 4)?.into()))
        };
        // Bound imports, delayed imports and managed code need separate
        // resolution policies. Never report a partial match for those.
        for i in [11, 13, 14] {
            if directory(i)? != (0, 0) {
                return None;
            }
        }
        let raw = image.read(pos + 264, usize::from(sections) * 40)?;
        layout::pe(
            image,
            &opt,
            &raw,
            pos + 264 + raw.len() as u64,
            self.arm,
            program,
        )?;
        // Exported forwarders can introduce another DLL without an import.
        let (exports, size) = directory(0)?;
        if (exports, size) != (0, 0) {
            if size < 40 {
                return None;
            }
            let table = image.mapped(exports, 40)?;
            let count = u64::from(word(&table, 20)?);
            if count > 65536 {
                return None;
            }
            if count != 0 {
                let functions = image.mapped(word(&table, 28)?.into(), count * 4)?;
                for item in functions.chunks_exact(4) {
                    if (exports..exports.checked_add(size)?).contains(&u64::from(word(item, 0)?)) {
                        return None;
                    }
                }
            }
        }
        let (imports, size) = directory(1)?;
        if (imports, size) == (0, 0) {
            return Some(BTreeSet::new());
        }
        if !(20..=513 * 20).contains(&size) || size % 20 != 0 {
            return None;
        }
        let table = image.mapped(imports, size)?;
        let mut seen = BTreeSet::new();
        let mut required = BTreeSet::new();
        let mut rows = table.chunks_exact(20);
        while let Some(row) = rows.next() {
            if row.iter().all(|b| *b == 0) {
                return rows.all(|r| r.iter().all(|b| *b == 0)).then_some(required);
            }
            if word(row, 4)? != 0 || word(row, 8)? != 0 || word(row, 16)? == 0 {
                return None;
            }
            let (off, available) = image.map(word(row, 12)?.into())?;
            let name = string(&image.read(off, available.min(513) as usize)?)?.to_ascii_lowercase();
            if !rlq_vault::paths::component(&name)
                || !name.ends_with(".dll")
                || !seen.insert(name.clone())
            {
                return None;
            }
            if !self.system(&name) {
                let other = *self.libraries.get(&name)?;
                required.insert(other);
                if path == other || self.programs.iter().any(|exe| folder(exe) != folder(other)) {
                    return None;
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_ambiguous_segments_and_unbounded_reads() -> std::io::Result<()> {
        let file = File::open(std::env::current_exe()?)?;
        let mut remaining = 8;
        let mut image = Image {
            file: &file,
            length: file.metadata()?.len(),
            remaining: &mut remaining,
            segments: vec![],
        };
        assert!(image.segment(4096, 16, 16).is_some());
        assert!(image.segment(4095, 64, 2).is_none());
        assert!(image.segment(4100, 64, 16).is_none());
        assert!(image.segment(u64::MAX, 0, 4).is_none());
        assert!(image.segment(8192, u64::MAX, 2).is_none());
        assert!(image.mapped(4108, 5).is_none());
        assert!(image.mapped(4096, 8).is_some());
        assert!(image.mapped(4096, 1).is_none());
        assert!(string(b"missing terminator").is_none());
        assert!(string(b"bad\nname\0").is_none());
        assert!(string(&[1; 514]).is_none());
        assert_eq!(string(b"good\0more"), Some("good"));
        Ok(())
    }
}
