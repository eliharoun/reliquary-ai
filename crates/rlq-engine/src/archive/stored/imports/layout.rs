//! Check virtual memory independently of the shorter ranges used for
//! file-backed import lookups. Allocate only per bounded header, never page.
use super::{Image, long, short, word};

struct Regions {
    entry: u64,
    arm: bool,
    entry_seen: bool,
    executable: bool,
    file_end: u64,
    memory_end: u64,
}

impl Regions {
    fn new(entry: u64, arm: bool, program: bool) -> Option<Self> {
        if (program && entry == 0) || (arm && !entry.is_multiple_of(4)) {
            return None;
        }
        Some(Self {
            entry,
            arm,
            entry_seen: false,
            executable: false,
            file_end: 0,
            memory_end: 0,
        })
    }

    fn add(
        &mut self,
        image: &mut Image<'_>,
        address: u64,
        offset: u64,
        memory: u64,
        raw: u64,
        execute: bool,
    ) -> Option<()> {
        if memory == 0 || address < self.memory_end {
            return None;
        }
        self.memory_end = address
            .checked_add(memory)?
            .checked_next_multiple_of(4096)?;
        if raw == 0 {
            return (!execute).then_some(());
        }
        if offset < self.file_end {
            return None;
        }
        self.file_end = offset.checked_add(raw)?;
        if self.file_end > image.length {
            return None;
        }
        let backed = memory.min(raw);
        image.segment(address, offset, backed)?;
        if execute {
            self.executable = true;
            let width = if self.arm { 4 } else { 1 };
            if self.entry >= address
                && self.entry.checked_add(width)? <= address.checked_add(backed)?
            {
                self.entry_seen = true;
            }
        }
        Some(())
    }

    fn finish(&self) -> Option<()> {
        (self.executable && (self.entry == 0 || self.entry_seen)).then_some(())
    }
}

pub(super) fn elf(
    image: &mut Image<'_>,
    header: &[u8],
    headers: &[u8],
    arm: bool,
    program: bool,
) -> Option<()> {
    let mut regions = Regions::new(long(header, 24)?, arm, program)?;
    let mut stack = false;
    let mut interp = None;
    let mut phdr = None;
    let table = long(header, 32)?;
    if table < 64 || !table.is_multiple_of(8) {
        return None;
    }
    for row in headers.chunks_exact(56) {
        let kind = word(row, 0)?;
        let flags = word(row, 4)?;
        let offset = long(row, 8)?;
        let address = long(row, 16)?;
        let raw = long(row, 32)?;
        let memory = long(row, 40)?;
        let align = long(row, 48)?;
        if flags & !7 != 0
            || (kind != 1 && flags & 1 != 0)
            || raw > memory
            || offset.checked_add(raw)? > image.length
        {
            return None;
        }
        match kind {
            1 => {
                if !matches!(flags, 4..=6)
                    || !align.is_power_of_two()
                    || align < 4096
                    || offset % align != address % align
                {
                    return None;
                }
                regions.add(image, address, offset, memory, raw, flags == 5)?;
            }
            2 if !matches!(flags, 4 | 6) || raw != memory => return None,
            3 => interp = Some((address, offset, raw)),
            6 if flags == 4
                && offset == table
                && raw == headers.len() as u64
                && raw == memory
                && image.segments.is_empty()
                && phdr.is_none() =>
            {
                phdr = Some(address)
            }
            6 => return None,
            0x6474_e551 => {
                if stack || flags != 6 || raw != 0 {
                    return None;
                }
                stack = true;
            }
            _ => {}
        }
    }
    if !stack {
        return None;
    }
    // Review the very same program headers and interpreter that the load
    // segments describe, including full containment of the header table.
    let first = image.segments.first()?;
    let header_end = table.checked_add(headers.len() as u64)?;
    if first.offset != 0
        || header_end > first.length
        || phdr.is_some_and(|address| address.checked_sub(first.address) != Some(table))
        || (regions.entry != 0 && image.map(regions.entry)?.0 < header_end)
    {
        return None;
    }
    if let Some((address, offset, size)) = interp {
        let (mapped, available) = image.map(address)?;
        if mapped != offset || available < size {
            return None;
        }
    }
    regions.finish()
}

pub(super) fn pe(
    image: &mut Image<'_>,
    opt: &[u8],
    rows: &[u8],
    header_end: u64,
    arm: bool,
    program: bool,
) -> Option<()> {
    let mut regions = Regions::new(word(opt, 16)?.into(), arm, program)?;
    let section = u64::from(word(opt, 32)?);
    let file = u64::from(word(opt, 36)?);
    let size = u64::from(word(opt, 56)?);
    let headers = u64::from(word(opt, 60)?);
    // Require dynamic base, NX compatibility and ordinary executable-image
    // alignment. A DLL may omit its process entry point.
    if short(opt, 70)? & 0x140 != 0x140
        || !section.is_power_of_two()
        || section < 4096
        || !file.is_power_of_two()
        || !(512..=65536).contains(&file)
        || file > section
        || headers < header_end
        || !headers.is_multiple_of(file)
        || headers > image.length
        || !size.is_multiple_of(section)
    {
        return None;
    }
    regions.file_end = headers;
    regions.memory_end = headers.checked_next_multiple_of(section)?;
    for row in rows.chunks_exact(40) {
        let memory = u64::from(word(row, 8)?);
        let address = u64::from(word(row, 12)?);
        let raw = u64::from(word(row, 16)?);
        let offset = u64::from(word(row, 20)?);
        let flags = word(row, 36)?;
        let executable = flags & 0x2000_0000 != 0;
        if !address.is_multiple_of(section)
            || !raw.is_multiple_of(file)
            || !offset.is_multiple_of(file)
            || flags & 0x4000_0000 == 0
            || executable != (flags & 0x20 != 0)
            || (executable && flags & 0x8000_0000 != 0)
            || raw > memory.checked_next_multiple_of(section)?
        {
            return None;
        }
        regions.add(image, address, offset, memory, raw, executable)?;
    }
    if regions.memory_end.checked_next_multiple_of(section)? != size {
        return None;
    }
    for i in 0..16 {
        let at = 112 + i * 8;
        let address = u64::from(word(opt, at)?);
        let len = u64::from(word(opt, at + 4)?);
        if (address, len) == (0, 0) {
            continue;
        }
        if address == 0 || len == 0 {
            return None;
        }
        if i == 4 {
            // The certificate directory alone uses file offsets.
            if !address.is_multiple_of(8)
                || address < regions.file_end
                || address.checked_add(len)? > image.length
            {
                return None;
            }
        } else if image.map(address)?.1 < len {
            return None;
        }
    }
    regions.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn entry_requires_backing_and_arm_instruction_alignment() -> std::io::Result<()> {
        let file = std::fs::File::open(std::env::current_exe()?)?;
        let check = |entry, arm, program| {
            let mut budget = 0;
            let mut image = Image {
                file: &file,
                length: 16384,
                remaining: &mut budget,
                segments: vec![],
            };
            let mut r = Regions::new(entry, arm, program)?;
            r.add(&mut image, 4096, 0, 4096, 15, true)?;
            r.add(&mut image, 8192, 4096, 4096, 64, false)?;
            r.finish()
        };
        assert!(check(4096, true, true).is_some());
        assert!(check(4110, false, true).is_some());
        assert!(check(0, true, false).is_some());
        for entry in [0, 4097, 4108, 4112, 8192, u64::MAX - 3] {
            assert!(check(entry, true, true).is_none())
        }
        Ok(())
    }

    #[test]
    fn virtual_padding_and_file_padding_both_count() -> std::io::Result<()> {
        let file = std::fs::File::open(std::env::current_exe()?)?;
        let check = |addr, offset| {
            let mut budget = 0;
            let mut image = Image {
                file: &file,
                length: 16384,
                remaining: &mut budget,
                segments: vec![],
            };
            let mut r = Regions::new(4096, false, true)?;
            r.add(&mut image, 4096, 0, 32, 512, true)?;
            r.add(&mut image, addr, offset, 8192, 512, false)?;
            r.finish()
        };
        for (address, offset) in [
            (4128, 512),
            (8192, 32),
            (8192, 16383),
            (u64::MAX, 512),
            (8192, u64::MAX),
        ] {
            assert!(check(address, offset).is_none())
        }
        assert!(check(8192, 512).is_some());
        Ok(())
    }
}
