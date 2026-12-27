//! Parse complete output buffers without discovering or invoking tools.
//! Backend indices are scoped to this listing, never durable identities.
use super::{Error, GraphicsProfile, Hardware};
use std::collections::BTreeMap;

const LIMIT: usize = 16 * 1024;

fn number(s: &str) -> Result<u64, Error> {
    if !s.bytes().all(|b| b.is_ascii_digit()) || (s.starts_with('0') && s.len() > 1) {
        return Err(Error::Invalid);
    }
    s.parse().map_err(|_| Error::Invalid)
}

fn memory(total: &str, free: &str) -> Result<(u64, u64), Error> {
    let bytes = |s| number(s)?.checked_mul(1 << 20).ok_or(Error::Overflow);
    let (total, free) = (bytes(total)?, bytes(free)?);
    if total == 0 || total > 65536 * super::GIB || free > total {
        return Err(Error::Invalid);
    }
    Ok((total, free))
}

fn index(s: &str) -> Result<u16, Error> {
    number(s)?.try_into().map_err(|_| Error::Invalid)
}

pub fn device_memory(line: &str) -> Result<(u64, u64), Error> {
    if line.len() > 512 || line.chars().any(char::is_control) {
        return Err(Error::Invalid);
    }
    let (name, details) = line.split_once(": ").ok_or(Error::Invalid)?;
    let suffix = ["Vulkan", "CUDA", "Metal"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .ok_or(Error::Unknown)?;
    index(suffix)?;
    let (label, pair) = details.rsplit_once(" (").ok_or(Error::Invalid)?;
    if label.trim().is_empty() {
        return Err(Error::Invalid);
    }
    let (total, free) = pair
        .strip_suffix(" MiB free)")
        .and_then(|p| p.split_once(" MiB, "))
        .ok_or(Error::Invalid)?;
    memory(total, free)
}

#[derive(Clone, Debug, serde::Serialize, schemars::JsonSchema)]
pub struct DeviceMemory {
    pub id: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

/// Parse the entire listing before releasing even one row. Labels do not
/// leave the parser and backend-local IDs never imply distinct hardware.
pub fn inventory(raw: &[u8]) -> Result<Vec<DeviceMemory>, Error> {
    if raw.len() > LIMIT || !raw.ends_with(b"\n") {
        return Err(Error::Invalid);
    }
    let mut rows = std::str::from_utf8(raw)
        .map_err(|_| Error::Invalid)?
        .lines()
        .peekable();
    let csv = rows.peek() != Some(&"Available devices:");
    if !csv {
        rows.next();
    }
    let mut devices = BTreeMap::new();
    for line in rows {
        if devices.len() >= 32 || line.len() > 514 {
            return Err(Error::Invalid);
        }
        let (name, pair) = if csv {
            let mut fields = line.split(',').map(|field| field.trim_matches(' '));
            let name = fields.next().ok_or(Error::Invalid)?;
            index(name)?;
            let pair = memory(
                fields.next().ok_or(Error::Invalid)?,
                fields.next().ok_or(Error::Invalid)?,
            )?;
            if fields.next().is_some() {
                return Err(Error::Invalid);
            }
            (format!("nvidia{name}"), pair)
        } else {
            let line = line.strip_prefix("  ").ok_or(Error::Invalid)?;
            let name = line.split_once(": ").ok_or(Error::Invalid)?.0;
            (name.to_owned(), device_memory(line)?)
        };
        if devices.insert(name, pair).is_some() {
            return Err(Error::Invalid);
        }
    }
    if devices.is_empty() {
        return Err(Error::Invalid);
    }
    Ok(devices
        .into_iter()
        .map(|(id, (total_bytes, free_bytes))| DeviceMemory {
            id,
            total_bytes,
            free_bytes,
        })
        .collect())
}

fn select(raw: &[u8], id: &str) -> Result<(u64, u64), Error> {
    if id.len() > 16 {
        return Err(Error::Invalid);
    }
    inventory(raw)?
        .into_iter()
        .find(|row| row.id == id)
        .map(|row| (row.total_bytes, row.free_bytes))
        .ok_or(Error::Unknown)
}

impl Hardware {
    /// Descriptive data only. A reported device label cannot prove memory
    /// placement, installed hardware, executable trust or backend support.
    pub fn from_listing(description: &str, id: &str, raw: &[u8]) -> Result<Self, Error> {
        if description.len() > 128
            || description
                .bytes()
                .any(|b| !b.is_ascii() || b.is_ascii_control())
        {
            return Err(Error::Invalid);
        }
        let (kind, system) = match description.split_once('+') {
            Some((kind, _)) if kind.trim().is_empty() => return Err(Error::Invalid),
            Some((kind, system)) => (kind.trim().to_ascii_lowercase(), system.trim()),
            None => (String::new(), description),
        };
        let host = Self::parse(system)?;
        let placement = match (kind.as_str(), host.unified) {
            ("", true) => "unified",
            (name @ ("dedicated" | "integrated"), false) => name,
            _ => return Err(Error::Invalid),
        };
        host.with_listing(placement, id, raw)
    }

    pub fn with_listing(self, placement: &str, id: &str, raw: &[u8]) -> Result<Self, Error> {
        let (total, free) = select(raw, id)?;
        let mut host = self;
        if host.graphics_profile.is_some()
            || host.shared_graphics_limit.is_some()
            || host.graphics_bytes != 0
            || host.graphics_free_bytes.is_some()
        {
            return Err(Error::Invalid);
        }
        match (placement, host.unified, id.starts_with("Metal")) {
            ("unified", true, true) => {
                host.shared_graphics_limit = Some(free.min(host.total_bytes));
            }
            ("integrated", false, false) => {
                host.graphics_profile = Some(GraphicsProfile::Integrated)
            }
            ("dedicated", false, false) => {
                host.graphics_profile = Some(GraphicsProfile::Dedicated);
                host.graphics_bytes = total;
                host.graphics_free_bytes = Some(free);
            }
            _ => return Err(Error::Invalid),
        }
        Ok(host)
    }
}

/// Read through EOF or one byte beyond the parser limit.
pub fn read_listing(input: impl std::io::Read) -> Result<Vec<u8>, Error> {
    use std::io::Read;
    let mut bytes = Vec::new();
    input
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Invalid)?;
    if bytes.len() > LIMIT {
        return Err(Error::Invalid);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_stream_and_complete_inventory() -> Result<(), Error> {
        let mut source = std::io::Cursor::new(vec![0u8; LIMIT * 2]);
        assert_eq!(read_listing(&mut source), Err(Error::Invalid));
        assert_eq!(source.position(), LIMIT as u64 + 1);
        let mut listing = String::from("Available devices:\r\n");
        for i in 0..32 {
            listing.push_str(&format!("  CUDA{i}: label (8192 MiB, {i} MiB free)\r\n"));
        }
        assert_eq!(
            select(listing.as_bytes(), "CUDA31")?,
            (8192 << 20, 31 << 20)
        );
        listing.push_str("  CUDA32: label (8192 MiB, 4 MiB free)\n");
        assert!(select(listing.as_bytes(), "CUDA0").is_err());
        for csv in [
            "0, 67108865, 1\n",
            "0, 2, 0, 0\n",
            "0, 0, 0\n",
            "0, 3, 1\r\r\n",
        ] {
            assert!(select(csv.as_bytes(), "nvidia0").is_err());
        }
        Ok(())
    }
    #[test]
    fn supplied_device_never_stacks_or_replaces_system_memory() -> Result<(), Error> {
        let raw = b"0, 24576, 12800\n1, 8192, 2048\n";
        let mut pc = Hardware::parse("16GB PC")?;
        pc.available_bytes = Some(3 << 30);
        let host = pc.with_listing("dedicated", "nvidia1", raw)?;
        assert_eq!(host.available_bytes, Some(3 << 30));
        assert_eq!(host.graphics_bytes, 8 << 30);
        assert_eq!(host.graphics_free_bytes, Some(2 << 30));
        assert!(host.with_listing("dedicated", "nvidia0", raw).is_err());
        let integrated = Hardware::parse("16GB PC")?.with_listing("integrated", "nvidia1", raw)?;
        assert_eq!(integrated.graphics_bytes, 0);
        assert!(
            integrated
                .with_listing("dedicated", "nvidia0", raw)
                .is_err()
        );
        let mac = Hardware::parse("16GB Mac")?;
        assert!(mac.with_listing("dedicated", "nvidia0", raw).is_err());
        Ok(())
    }

    #[test]
    fn shared_memory_only_tightens_the_existing_budget() -> Result<(), Error> {
        let raw = b"Available devices:\n  Metal0: label (32768 MiB, 30000 MiB free)\n";
        let mut host = Hardware::from_listing("16GB Mac", "Metal0", raw)?;
        let allowance = |h: &Hardware| {
            super::super::estimate(1024, 0, None, None, h).map(|e| e.usable_graphics_bytes)
        };
        assert_eq!(allowance(&host)?, 12 << 30);
        host.available_bytes = Some(2 << 30);
        assert_eq!(allowance(&host)?, 2 << 30);
        assert!(Hardware::from_listing("+ 16GB Mac", "Metal0", raw).is_err());
        Ok(())
    }
}
