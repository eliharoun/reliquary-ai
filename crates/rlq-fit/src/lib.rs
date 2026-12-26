#![forbid(unsafe_code)]
//! Read-only memory estimates. No executable discovery or speed claims.
use rlq_model::Facts;
use schemars::JsonSchema;
use serde::Serialize;

#[cfg(test)]
mod tests;

const GIB: u64 = 1 << 30;
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Overflow,
    Unknown,
}
#[derive(Serialize, JsonSchema)]
pub struct Hardware {
    pub total_bytes: u64,
    pub available_bytes: Option<u64>,
    pub graphics_bytes: u64,
    pub unified: bool,
    pub table_version: u32,
}
impl Hardware {
    pub fn detect() -> Result<Self, Error> {
        let mut system = sysinfo::System::new().map_err(|_| Error::Unknown)?;
        system.refresh_memory();
        let total = system.total_memory();
        if total == 0 {
            return Err(Error::Unknown);
        }
        Ok(Self {
            total_bytes: total,
            available_bytes: Some(system.available_memory().min(total)),
            graphics_bytes: 0,
            unified: cfg!(all(target_os = "macos", target_arch = "aarch64")),
            table_version: 1,
        })
    }
    pub fn parse(raw: &str) -> Result<Self, Error> {
        let low = raw.trim().to_ascii_lowercase();
        let (capacity, graphics_bytes) = if let Some(rest) = low.strip_prefix("rtx 4090 + ") {
            (rest, 24 * GIB)
        } else {
            (low.as_str(), 0)
        };
        let (size, kind) = capacity.split_once("gb").ok_or(Error::Unknown)?;
        let unified = match kind {
            "" | " laptop" | " pc" => false,
            " mac" if graphics_bytes == 0 => true,
            _ => return Err(Error::Unknown),
        };
        let gb = size.trim_end().parse::<u64>().map_err(|_| Error::Invalid)?;
        if !(1..=65536).contains(&gb) {
            return Err(Error::Invalid);
        }
        Ok(Self {
            total_bytes: gb * GIB,
            graphics_bytes,
            unified,
            available_bytes: None,
            table_version: 1,
        })
    }
}
pub fn device_memory(line: &str) -> Result<(u64, u64), Error> {
    if line.len() > 512 || line.chars().any(char::is_control) {
        return Err(Error::Invalid);
    }
    let (name, details) = line.split_once(": ").ok_or(Error::Invalid)?;
    if !["Vulkan", "CUDA", "Metal"].iter().any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|n| n.parse::<u16>().is_ok())
    }) {
        return Err(Error::Unknown);
    }
    let (label, pair) = details.rsplit_once(" (").ok_or(Error::Invalid)?;
    if label.is_empty() {
        return Err(Error::Invalid);
    }
    let (total, free) = pair
        .strip_suffix(" MiB free)")
        .and_then(|p| p.split_once(" MiB, "))
        .ok_or(Error::Invalid)?;
    let bytes = |s: &str| {
        s.parse::<u64>()
            .ok()
            .and_then(|n| n.checked_mul(1 << 20))
            .ok_or(Error::Invalid)
    };
    let (total, free) = (bytes(total)?, bytes(free)?);
    if total == 0 || free > total {
        return Err(Error::Invalid);
    }
    Ok((total, free))
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Rating {
    Graphics,
    System,
    TooLarge,
}
#[derive(Serialize, JsonSchema)]
pub struct Estimate {
    pub weights_bytes: u64,
    pub auxiliary_bytes: u64,
    pub context: u64,
    pub kv_bytes: Option<u64>,
    pub minimum_bytes: u64,
    pub usable_system_bytes: u64,
    pub usable_graphics_bytes: u64,
    pub qualified: bool,
    pub rating: Rating,
    pub shortfall_bytes: u64,
    pub shorter_context: Option<u64>,
}

fn cache(f: &Facts) -> Result<Option<u64>, Error> {
    if f.nonstandard_attention
        || !matches!(
            f.architecture.as_deref(),
            Some("llama" | "qwen2" | "qwen3" | "mistral")
        )
    {
        return Ok(None);
    }
    let Some(layers) = f.layers else {
        return Ok(None);
    };
    if layers == 0 || layers > 65536 {
        return Err(Error::Invalid);
    }
    let mut sum = 0u64;
    for i in 0..layers as usize {
        let get = |name: &str| -> Result<Option<u64>, Error> {
            let Some(values) = f.dimensions.get(name) else {
                return Ok(None);
            };
            let n = match values.as_slice() {
                [x] => *x,
                xs if xs.len() == layers as usize => *xs.get(i).ok_or(Error::Invalid)?,
                _ => return Err(Error::Invalid),
            };
            if n == 0 {
                return Err(Error::Invalid);
            }
            Ok(Some(n))
        };
        let Some(heads) = get("attention.head_count")? else {
            return Ok(None);
        };
        let Some(kv) = get("attention.head_count_kv")? else {
            return Ok(None);
        };
        if !heads.is_multiple_of(kv) {
            return Err(Error::Invalid);
        }
        let key = if let Some(size) = get("attention.key_length")? {
            size
        } else {
            let Some(width) = get("embedding_length")? else {
                return Ok(None);
            };
            if !width.is_multiple_of(heads) {
                return Err(Error::Invalid);
            }
            width / heads
        };
        if get("attention.value_length")?.is_some_and(|v| v != key) {
            return Ok(None);
        }
        sum = sum
            .checked_add(
                kv.checked_mul(key)
                    .and_then(|n| n.checked_mul(4))
                    .ok_or(Error::Overflow)?,
            )
            .ok_or(Error::Overflow)?;
    }
    Ok(Some(sum))
}

pub fn estimate(
    weights: u64,
    aux: u64,
    facts: Option<&Facts>,
    requested: Option<u64>,
    host: &Hardware,
) -> Result<Estimate, Error> {
    let max = facts.and_then(|f| f.context).unwrap_or(u64::MAX);
    let context = requested.unwrap_or(max.min(8192));
    if weights == 0 || context == 0 || context > max || host.total_bytes == 0 {
        return Err(Error::Invalid);
    }
    let rate = facts.map(cache).transpose()?.flatten();
    let kv_bytes = rate
        .map(|n| n.checked_mul(context).ok_or(Error::Overflow))
        .transpose()?;
    let floor = weights
        .checked_add(weights.div_ceil(5))
        .and_then(|n| n.checked_add(aux))
        .ok_or(Error::Overflow)?;
    let base = weights
        .checked_add(aux)
        .and_then(|n| n.checked_add(GIB))
        .ok_or(Error::Overflow)?;
    let minimum_bytes = match kv_bytes {
        Some(k) => floor.max(base.checked_add(k).ok_or(Error::Overflow)?),
        None => floor,
    };
    let usable = host
        .total_bytes
        .saturating_sub((2 * GIB).max(host.total_bytes.div_ceil(10)));
    let system = host.available_bytes.unwrap_or(usable).min(usable);
    let graphics = if host.unified {
        (host.total_bytes - host.total_bytes.div_ceil(4)).min(system)
    } else {
        host.graphics_bytes.saturating_sub(GIB)
    };
    // No split allocation is assumed without an independently tested backend.
    let capacity = system.max(graphics);
    let rating = if minimum_bytes <= graphics {
        Rating::Graphics
    } else if minimum_bytes <= system {
        Rating::System
    } else {
        Rating::TooLarge
    };
    let shorter_context = rate
        .and_then(|n| capacity.saturating_sub(base).checked_div(n))
        .filter(|&n| n > 0 && n < context && floor <= capacity);
    Ok(Estimate {
        weights_bytes: weights,
        auxiliary_bytes: aux,
        context,
        kv_bytes,
        minimum_bytes,
        usable_system_bytes: system,
        usable_graphics_bytes: graphics,
        qualified: kv_bytes.is_none(),
        rating,
        shortfall_bytes: minimum_bytes.saturating_sub(capacity),
        shorter_context,
    })
}

/// Only compare outputs of the same verified tool, parent, host and settings.
/// A speed tier is separately measured, never inferred from a filename.
pub struct ShrinkCandidate {
    pub estimate: Estimate,
    pub measured_well: bool,
    pub workspace_bytes: u64,
    pub repair_bytes: u64,
}
pub fn choose_shrink(
    items: &[ShrinkCandidate],
    parent_bytes: u64,
    available: u64,
) -> Option<&ShrinkCandidate> {
    items
        .iter()
        .filter(|item| {
            let estimate = &item.estimate;
            let weights = estimate.weights_bytes;
            weights > 0
                && weights < parent_bytes
                && !estimate.qualified
                && !matches!(estimate.rating, Rating::TooLarge)
                && weights
                    .checked_add(item.workspace_bytes)
                    .and_then(|n| n.checked_add(item.repair_bytes))
                    .and_then(|n| n.checked_add(2 << 30))
                    .is_some_and(|peak| peak <= available)
        })
        .max_by_key(|item| (item.measured_well, item.estimate.weights_bytes))
}

/// Product versions are compared only within the OS family of the asset.
pub fn native_runtime() -> Option<(&'static str, String)> {
    let target = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "macos-arm64-metal",
        ("linux", "x86_64") if sysinfo::System::distribution_id() == "ubuntu" => "linux-x64-cpu",
        ("linux", "aarch64") if sysinfo::System::distribution_id() == "ubuntu" => "linux-arm64-cpu",
        _ => return None,
    };
    Some((target, sysinfo::System::os_version().ok()?))
}
