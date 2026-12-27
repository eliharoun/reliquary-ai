//! Bounded image identification during archive verification. No loader or extraction.
use super::Error;

const ARM: u32 = 0x0100_000c;
const INTEL: u32 = 0x0100_0007;

fn bytes<const N: usize>(v: &[u8], start: usize) -> Option<[u8; N]> {
    v.get(start..start.checked_add(N)?)?.try_into().ok()
}
fn word(v: &[u8], start: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes(v, start)?))
}
fn short(v: &[u8], start: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes(v, start)?))
}
fn big(v: &[u8], start: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes(v, start)?))
}

struct Slice {
    cpu: u32,
    subtype: u32,
    start: u64,
    size: u64,
    header: Vec<u8>,
}

// Only the two desktop architectures, with distinct, aligned and disjoint ranges.
// The longest supported universal header is 8 + 2 * 32 bytes.
fn universal(data: &[u8], wide: bool) -> Option<Vec<Slice>> {
    if big(data, 4)? != 2 {
        return None;
    }
    let stride = if wide { 32 } else { 20 };
    let mut slices = Vec::new();
    for index in [8, 8 + stride] {
        let row = data.get(index..index + stride)?;
        let cpu = big(row, 0)?;
        let subtype = big(row, 4)?;
        let (start, size, align) = if wide {
            if big(row, 28)? != 0 {
                return None;
            }
            (
                u64::from_be_bytes(bytes(row, 8)?),
                u64::from_be_bytes(bytes(row, 16)?),
                big(row, 24)?,
            )
        } else {
            (
                u64::from(big(row, 8)?),
                u64::from(big(row, 12)?),
                big(row, 16)?,
            )
        };
        if !matches!(cpu, ARM | INTEL)
            || start < 72
            || size < 32
            || align > 31
            || !start.is_multiple_of(1u64 << align)
        {
            return None;
        }
        start.checked_add(size)?;
        slices.push(Slice {
            cpu,
            subtype,
            start,
            size,
            header: Vec::new(),
        });
    }
    slices.sort_by_key(|s| s.start);
    let [a, b] = slices.as_slice() else {
        return None;
    };
    (a.cpu != b.cpu && a.start + a.size <= b.start).then_some(slices)
}

fn mach(h: &[u8], length: u64, cpu: u32, program: bool) -> Option<()> {
    let cmds = word(h, 16)?;
    let size = word(h, 20)?;
    (word(h, 0)? == 0xfeed_facf
        && word(h, 4)? == cpu
        && if program {
            word(h, 12)? == 2
        } else {
            matches!(word(h, 12)?, 6 | 8)
        }
        && (1..=65536).contains(&cmds)
        && size >= 8 * cmds
        && size.is_multiple_of(8)
        && u64::from(size) + 32 <= length)
        .then_some(())
}

fn elf(h: &[u8], length: u64, arm: bool, program: bool) -> Option<()> {
    let start = u64::from_le_bytes(bytes(h, 32)?);
    let count = short(h, 56)?;
    (h.get(..7)? == b"\x7fELF\x02\x01\x01"
        && matches!(h.get(7)?, 0 | 3)
        && (short(h, 16)? == 3 || (program && short(h, 16)? == 2))
        && short(h, 18)? == if arm { 183 } else { 62 }
        && word(h, 20)? == 1
        && short(h, 52)? == 64
        && short(h, 54)? == 56
        && (1..=256).contains(&count)
        && start >= 64
        && start.checked_add(u64::from(count) * 56)? <= length)
        .then_some(())
}

fn pe(h: &[u8], length: u64, program: bool) -> Option<()> {
    let start = word(h, 60)?;
    if !h.starts_with(b"MZ") || start < 64 {
        return None;
    }
    let coff = h.get(start as usize..)?;
    let count = short(coff, 6)?;
    let flags = short(coff, 22)?;
    (coff.starts_with(b"PE\0\0")
        && short(coff, 4)? == 0x8664
        && (1..=96).contains(&count)
        && flags & 2 != 0
        && (flags & 0x2000 == 0) == program
        && short(coff, 20)? == 240
        && short(coff, 24)? == 0x20b
        && word(coff, 132)? == 16
        && u64::from(start) + 264 + 40 * u64::from(count) <= length)
        .then_some(())
}

pub(super) fn named_image(path: &str) -> bool {
    let name = path.to_ascii_lowercase();
    name.ends_with(".exe") || library(&name)
}
fn library(name: &str) -> bool {
    name.contains(".so.")
        || [".so", ".dylib", ".pyd", ".dll", ".bundle"]
            .iter()
            .any(|ext| name.ends_with(ext))
}

#[derive(Default)]
struct Probe {
    name: String,
    prefix: Vec<u8>,
    length: u64,
    slices: Vec<Slice>,
}
impl Probe {
    fn push(&mut self, chunk: &[u8]) -> Result<(), Error> {
        let start = self.length;
        self.length = start.checked_add(chunk.len() as u64).ok_or(Error::Limit)?;
        let n = (4096 - self.prefix.len()).min(chunk.len());
        self.prefix
            .extend_from_slice(chunk.get(..n).ok_or(Error::Content)?);
        if start < 72
            && self.length >= 72
            && let Some(magic @ (0xcafe_babe | 0xcafe_babf)) = big(&self.prefix, 0)
        {
            self.slices = universal(&self.prefix, magic == 0xcafe_babf).ok_or(Error::Content)?;
        }
        for slice in &mut self.slices {
            let pos = start.max(slice.start);
            let end = self.length.min(slice.start + 32);
            if pos < end {
                slice.header.extend_from_slice(
                    chunk
                        .get((pos - start) as usize..(end - start) as usize)
                        .ok_or(Error::Content)?,
                );
            }
        }
        Ok(())
    }
    fn verify(&self, target: &str, interpreter: Option<&str>, portable: bool) -> Option<()> {
        let h = &self.prefix;
        let name = self.name.to_ascii_lowercase();
        let program = interpreter == Some(&self.name) || name.ends_with(".exe");
        let native = program || library(&name);
        let image = h.starts_with(b"MZ")
            || h.starts_with(b"\x7fELF")
            || matches!(
                big(h, 0),
                Some(
                    0xcafe_babe
                        | 0xcafe_babf
                        | 0xfeed_face
                        | 0xfeed_facf
                        | 0xcefa_edfe
                        | 0xcffa_edfe
                        | 0xbeba_feca
                        | 0xbfba_feca
                )
            );
        if !native && !image {
            return Some(());
        }
        if portable || !native || (program && interpreter != Some(&self.name)) {
            return None;
        }
        let arm = target.starts_with("aarch64-");
        match target {
            "x86_64-pc-windows-msvc"
                if program || name.ends_with(".pyd") || name.ends_with(".dll") =>
            {
                pe(h, self.length, program)
            }
            "aarch64-unknown-linux-musl" | "x86_64-unknown-linux-musl"
                if program || name.ends_with(".so") || name.contains(".so.") =>
            {
                elf(h, self.length, arm, program)
            }
            "aarch64-apple-darwin" | "x86_64-apple-darwin"
                if program
                    || name.ends_with(".dylib")
                    || name.ends_with(".so")
                    || name.ends_with(".bundle") =>
            {
                if self.slices.is_empty() {
                    return mach(h, self.length, if arm { ARM } else { INTEL }, program);
                }
                for s in &self.slices {
                    if s.start + s.size > self.length || word(&s.header, 8)? != s.subtype {
                        return None;
                    }
                    mach(&s.header, s.size, s.cpu, program)?;
                }
                Some(())
            }
            _ => None,
        }
    }
}

pub(super) struct Images<'a> {
    target: &'a str,
    interpreter: Option<&'a str>,
    portable: bool,
    probe: Probe,
}
impl<'a> Images<'a> {
    pub fn new(target: &'a str, interpreter: Option<&'a str>, portable: bool) -> Self {
        Self {
            target,
            interpreter,
            portable,
            probe: Probe::default(),
        }
    }
    pub fn block(&mut self, name: &str, data: &[u8]) -> Result<(), Error> {
        if name != self.probe.name {
            self.finish()?;
            self.probe = Probe {
                name: name.into(),
                ..Probe::default()
            };
        }
        self.probe.push(data)
    }
    pub fn finish(&self) -> Result<(), Error> {
        self.probe
            .verify(self.target, self.interpreter, self.portable)
            .ok_or(Error::Content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MAC: &str = "aarch64-apple-darwin";
    const LINUX: &str = "x86_64-unknown-linux-musl";
    const WIN: &str = "x86_64-pc-windows-msvc";

    fn check(
        target: &str,
        name: &str,
        data: &[u8],
        program: bool,
        portable: bool,
        chunk: usize,
    ) -> Result<(), Error> {
        let mut images = Images::new(target, program.then_some(name), portable);
        for part in data.chunks(chunk) {
            images.block(name, part)?;
        }
        images.finish()
    }
    fn thin(cpu: u32, kind: u32) -> Vec<u8> {
        [
            0xfeed_facf,
            cpu,
            0,
            kind,
            1,
            24,
            0,
            0,
            0x32,
            24,
            1,
            0xd0000,
            0xd0000,
            0,
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect()
    }
    #[test]
    fn universal_slices_use_their_own_headers() -> Result<(), Error> {
        for wide in [false, true] {
            let magic = if wide { 0xcafe_babfu32 } else { 0xcafe_babe };
            let mut file = magic.to_be_bytes().to_vec();
            file.extend(2u32.to_be_bytes());
            for (cpu, offset) in [(ARM, 8192u32), (INTEL, 4096)] {
                let fields = if wide {
                    vec![cpu, 0, 0, offset, 0, 56, 12, 0]
                } else {
                    vec![cpu, 0, offset, 56, 12]
                };
                file.extend(fields.into_iter().flat_map(u32::to_be_bytes));
            }
            file.resize(4096, 0);
            file.extend(thin(INTEL, 8));
            file.resize(8192, 0);
            file.extend(thin(ARM, 8));
            for size in [1, 31, 72, 4095, 65536] {
                check(MAC, "mod.so", &file, false, false, size)?;
                check("x86_64-apple-darwin", "mod.so", &file, false, false, size)?;
            }
            let bad = |v: &[u8]| check(MAC, "mod.so", v, false, false, 128).is_err();
            assert!(bad(file.get(..file.len() - 1).ok_or(Error::Content)?));
            for offset in [4, 8, 16, 4096, 4100, 8192, 8200] {
                let mut changed = file.clone();
                *changed.get_mut(offset).ok_or(Error::Content)? ^= 1;
                assert!(bad(&changed));
            }
        }
        Ok(())
    }

    #[test]
    fn identify_architecture_and_reject_disguised_code() -> Result<(), Error> {
        let mut elf = b"\x7fELF\x02\x01\x01\0".to_vec();
        elf.resize(16, 0);
        elf.extend([3u16, 62].into_iter().flat_map(u16::to_le_bytes));
        elf.extend(1u32.to_le_bytes());
        elf.extend(0u64.to_le_bytes());
        elf.extend(64u64.to_le_bytes());
        elf.resize(52, 0);
        elf.extend([64u16, 56, 1].into_iter().flat_map(u16::to_le_bytes));
        elf.resize(120, 0);
        let mut pe = b"MZ".to_vec();
        pe.resize(60, 0);
        pe.extend(128u32.to_le_bytes());
        pe.resize(128, 0);
        pe.extend(b"PE\0\0");
        pe.extend([0x8664u16, 1].into_iter().flat_map(u16::to_le_bytes));
        pe.resize(148, 0);
        pe.extend(
            [240u16, 0x2002, 0x20b]
                .into_iter()
                .flat_map(u16::to_le_bytes),
        );
        pe.resize(260, 0);
        pe.extend(16u32.to_le_bytes());
        pe.resize(432, 0);
        for (target, other, name, raw) in [
            (MAC, "x86_64-apple-darwin", "math.so", thin(ARM, 8)),
            (LINUX, "aarch64-unknown-linux-musl", "lib.so.3", elf),
            (WIN, LINUX, "module.pyd", pe),
        ] {
            check(target, name, &raw, false, false, 1)?;
            assert!(check(other, name, &raw, false, false, 2).is_err());
            assert!(check(target, "readme.txt", &raw, false, false, 3).is_err());
            assert!(check(target, name, &raw, false, true, 5).is_err());
            assert!(check(target, name, b"ordinary text", false, false, 1).is_err());
            let cut = raw.get(..raw.len() - 1).ok_or(Error::Content)?;
            assert!(check(target, name, cut, false, false, 1).is_err());
            let mut scan = Images::new(target, None, true);
            scan.block("pkg/data", &raw)?;
            assert!(scan.block("pkg/__init__.py", b"pass").is_err());
        }
        check(MAC, "python/bin/python3", &thin(ARM, 2), true, false, 3)?;
        assert!(check(MAC, "python/bin/python3", &thin(ARM, 6), true, false, 3).is_err());
        assert!(check(MAC, "pkg/lib.dylib", &thin(ARM, 2), false, false, 3).is_err());
        Ok(())
    }
}
