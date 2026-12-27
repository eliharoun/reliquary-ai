//! Static arm64 segment and section checks. The SDK's mach-o/loader.h
//! defines segment_command_64, section_64 and the file-relative LC_MAIN.
//! Do not map the image or size allocations from virtual address ranges.
use super::{BTreeSet, word};
use std::ops::Range;

fn wide(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        b.get(at..at.checked_add(8)?)?.try_into().ok()?,
    ))
}

fn label(b: &[u8], at: usize) -> Option<&str> {
    let field = b.get(at..at.checked_add(16)?)?;
    let end = field.iter().position(|c| *c == 0).unwrap_or(16);
    let name = field.get(..end)?;
    if name.is_empty()
        || !name.iter().all(u8::is_ascii_graphic)
        || field.get(end..)?.iter().any(|b| *b != 0)
    {
        return None;
    }
    std::str::from_utf8(name).ok()
}

struct Layout<'a> {
    names: BTreeSet<&'a str>,
    header_end: u64,
    file_end: u64,
    vm_end: u64,
    code: Option<Range<u64>>,
    link: Option<Range<u64>>,
}

impl<'a> Layout<'a> {
    fn segment(&mut self, cmd: &'a [u8], library: bool) -> Option<()> {
        let name = label(cmd, 8)?;
        let vm = wide(cmd, 24)?;
        let size = wide(cmd, 32)?;
        let offset = wide(cmd, 40)?;
        let len = wide(cmd, 48)?;
        let max = word(cmd, 56)?;
        let initial = word(cmd, 60)?;
        let flags = word(cmd, 68)?;
        let sections = cmd.get(72..)?;
        if self.link.is_some()
            || !self.names.insert(name)
            || vm < self.vm_end
            || size == 0
            || !vm.is_multiple_of(16384)
            || !size.is_multiple_of(16384)
            || !offset.is_multiple_of(16384)
            || len > size
            || (len > 0 && offset < self.file_end)
            || initial & !max != 0
            || flags & !0x10 != 0
            || sections.len() != usize::try_from(word(cmd, 64)?).ok()?.checked_mul(80)?
        {
            return None;
        }
        self.vm_end = vm.checked_add(size)?;
        let end = offset.checked_add(len)?;
        if len != 0 {
            self.file_end = end;
        }
        match name {
            "__PAGEZERO"
                if !library
                    && vm == 0
                    && offset == 0
                    && len == 0
                    && max == 0
                    && flags == 0
                    && sections.is_empty() =>
            {
                return Some(());
            }
            "__TEXT"
                if offset == 0
                    && len >= self.header_end
                    && max == 5
                    && initial == 5
                    && flags == 0
                    && (library || self.names.contains("__PAGEZERO")) => {}
            "__LINKEDIT"
                if self.code.is_some()
                    && len > 0
                    && max == 1
                    && initial == 1
                    && flags == 0
                    && sections.is_empty() =>
            {
                self.link = Some(offset..end);
                return Some(());
            }
            "__TEXT" | "__PAGEZERO" | "__LINKEDIT" => return None,
            _ if self.code.is_some() && matches!(max, 1 | 3) && initial & 1 != 0 => {}
            _ => return None,
        }
        let mut last = vm;
        for section in sections.chunks_exact(80) {
            let section_name = label(section, 0)?;
            let addr = wide(section, 32)?;
            let bytes = wide(section, 40)?;
            let position = u64::from(word(section, 48)?);
            let alignment = 1u64.checked_shl(word(section, 52)?)?;
            let attrs = word(section, 64)?;
            let kind = attrs & 0xff;
            last = addr
                .checked_add(bytes)
                .filter(|end| addr >= last && *end <= self.vm_end)?;
            if label(section, 16)? != name
                || !addr.is_multiple_of(alignment)
                || word(section, 60)? != 0
                || (attrs & 0x80000400 != 0 && name != "__TEXT")
            {
                return None;
            }
            if matches!(kind, 1 | 0xc | 0x12) {
                if position != 0 || name == "__TEXT" || addr < vm.checked_add(len)? {
                    return None;
                }
                continue;
            }
            let stop = position.checked_add(bytes)?;
            if position != offset.checked_add(addr.checked_sub(vm)?)?
                || position < self.header_end
                || stop > end
            {
                return None;
            }
            if section_name == "__text"
                && (name != "__TEXT"
                    || kind != 0
                    || attrs & 0x80000400 == 0
                    || bytes < 4
                    || !position.is_multiple_of(4)
                    || self.code.replace(position..stop).is_some())
            {
                return None;
            }
        }
        Some(())
    }
}

// File-backed linker tables must be disjoint and finish before the
// signature. Counts are entries for symtab/dysymtab and bytes elsewhere.
#[derive(Default)]
struct Tables {
    kinds: BTreeSet<u32>,
    regions: Vec<Range<u64>>,
    symbols: Option<u32>,
    symbol_limit: Option<u32>,
}

impl Tables {
    fn inspect(&mut self, kind: u32, cmd: &[u8]) -> Option<()> {
        let (start, widths): (usize, &[u64]) = match kind {
            2 => {
                self.symbols = Some(word(cmd, 12)?);
                (8, &[16, 1])
            }
            0xb => {
                let mut limit = 0;
                for at in [8, 16, 24] {
                    let index = word(cmd, at)?;
                    let count = word(cmd, at + 4)?;
                    if count > 0 {
                        if index < limit {
                            return None;
                        }
                        limit = index.checked_add(count)?;
                    }
                }
                self.symbol_limit = Some(limit);
                (32, &[8, 56, 4, 4, 8, 8])
            }
            0x22 | 0x80000022 => (8, &[1, 1, 1, 1, 1]),
            0x1e | 0x26 | 0x29 | 0x2b | 0x80000033 | 0x80000034 | 0x36 => (8, &[1]),
            _ => return Some(()),
        };
        if !self.kinds.insert(kind & 0x7fff_ffff) {
            return None;
        }
        for (i, width) in widths.iter().enumerate() {
            let at = start + i * 8;
            let offset = u64::from(word(cmd, at)?);
            let bytes = u64::from(word(cmd, at + 4)?).checked_mul(*width)?;
            if bytes != 0 {
                self.regions.push(offset..offset.checked_add(bytes)?);
            }
        }
        Some(())
    }
    fn check(mut self, mut start: u64, stop: u64) -> Option<()> {
        if let Some(limit) = self.symbol_limit
            && limit > self.symbols?
        {
            return None;
        }
        self.regions.sort_unstable_by_key(|r| r.start);
        for region in self.regions {
            if region.start < start || region.end > stop {
                return None;
            }
            start = region.end;
        }
        Some(())
    }
}

/// The import pass already validated command sizes, counts and allowed kinds.
/// Include the signature range in the layout check. Publisher validation is
/// a separate mandatory step in the watcher.
pub(super) fn verify(flags: u32, library: bool, mut commands: &[u8], file_len: u64) -> Option<()> {
    // Two-level dynamic linking. Reject executable stacks, force-flat
    // namespace, split segments and shared-cache images.
    if flags & 0x84 != 0x84 || flags & 0x8002_0120 != 0 || (!library && flags & 0x20_0000 == 0) {
        return None;
    }
    let mut layout = Layout {
        names: BTreeSet::new(),
        header_end: 32u64.checked_add(commands.len() as u64)?,
        file_end: 0,
        vm_end: 0,
        code: None,
        link: None,
    };
    let mut entry = None;
    let mut signature = None;
    let mut tables = Tables::default();
    while !commands.is_empty() {
        let size = word(commands, 4)? as usize;
        if size < 8 {
            return None;
        }
        let cmd = commands.get(..size)?;
        commands = commands.get(size..)?;
        match word(cmd, 0)? {
            0x19 => layout.segment(cmd, library)?,
            0x80000028 => entry = Some(wide(cmd, 8)?),
            0x1d => {
                let at = u64::from(word(cmd, 8)?);
                let len = u64::from(word(cmd, 12)?);
                if len == 0 || at.checked_add(len)? != file_len || signature.replace(at).is_some() {
                    return None;
                }
            }
            kind => tables.inspect(kind, cmd)?,
        }
    }
    let link = layout.link?;
    if link.end != file_len || !link.contains(&signature?) {
        return None;
    }
    tables.check(link.start, signature?)?;
    let code = layout.code?;
    match (library, entry) {
        (true, None) => Some(()),
        (false, Some(at))
            if at.is_multiple_of(4) && code.contains(&at) && at.checked_add(4)? <= code.end =>
        {
            Some(())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn linker_regions_cannot_alias_or_enter_signature() {
        let item = |at, len| words(&[0x26, 16, at, len]);
        let check = |at, len| {
            let mut tables = Tables::default();
            tables.inspect(0x26, &item(32, 16))?;
            tables.inspect(0x29, &item(at, len))?;
            tables.check(16, 64)
        };
        assert_eq!(check(16, 16), Some(()));
        assert_eq!(check(48, 16), Some(()));
        for (at, len) in [
            (0, 1),
            (31, 2),
            (32, 16),
            (47, 1),
            (48, 17),
            (u32::MAX, u32::MAX),
        ] {
            assert_eq!(check(at, len), None);
        }
        let mut tables = Tables::default();
        assert!(tables.inspect(0x26, &item(32, 0)).is_some());
        assert!(tables.inspect(0x26, &item(48, 8)).is_none());
    }

    #[test]
    fn text_requires_contained_instruction_bytes() {
        let text = |address: u64, max: u32, offset: u32| {
            let mut cmd = words(&[0x19, 152]);
            cmd.extend(b"__TEXT");
            cmd.resize(24, 0);
            cmd.extend(address.to_le_bytes());
            cmd.extend(words(&[16384, 0, 0, 0, 16384, 0, max, 5, 1, 0]));
            cmd.extend(b"__text");
            cmd.resize(88, 0);
            cmd.extend(b"__TEXT");
            cmd.resize(104, 0);
            cmd.extend(words(&[
                1024, 0, 32, 0, offset, 2, 0, 0, 0x80000400, 0, 0, 0,
            ]));
            let mut layout = Layout {
                names: BTreeSet::new(),
                header_end: 512,
                file_end: 0,
                vm_end: 0,
                code: None,
                link: None,
            };
            layout.segment(&cmd, true)?;
            layout.code
        };
        assert_eq!(text(0, 5, 1024), Some(1024..1056));
        assert_eq!(text(0, 7, 1024), None);
        assert_eq!(text(0, 5, 1028), None);
        assert_eq!(text(u64::MAX - 16383, 5, 1024), None);
    }
}
