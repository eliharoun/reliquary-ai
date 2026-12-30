#![forbid(unsafe_code)]
//! Read-only memory estimates. No executable discovery or speed claims.
use rlq_model::Facts;
use schemars::JsonSchema;
use serde::Serialize;

mod devices;
pub use devices::{DeviceMemory, device_memory, inventory, read_listing};
mod profiles;
#[cfg(test)]
mod tests;
pub use profiles::GraphicsProfile;

const GIB: u64 = 1 << 30;
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Overflow,
    Unknown,
}
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Hardware {
    pub total_bytes: u64,
    pub available_bytes: Option<u64>,
    pub graphics_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graphics_profile: Option<GraphicsProfile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graphics_free_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_graphics_limit: Option<u64>,
    pub unified: bool,
    pub table_version: u32,
}
impl Hardware {
    fn system_ceiling(&self) -> u64 {
        self.total_bytes
            .saturating_sub((2 * GIB).max(self.total_bytes.div_ceil(10)))
    }

    /// Runtime admission requires an observation, even when an offline
    /// estimate could fall back to the machine's total memory.
    pub fn live_system_budget(&self) -> Option<u64> {
        self.available_bytes.map(|n| n.min(self.system_ceiling()))
    }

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
            graphics_profile: None,
            graphics_free_bytes: None,
            shared_graphics_limit: None,
            unified: cfg!(all(target_os = "macos", target_arch = "aarch64")),
            table_version: 1,
        })
    }
}
#[derive(Clone, Debug, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Rating {
    Graphics,
    System,
    TooLarge,
}
#[derive(Clone, Debug, Serialize, JsonSchema)]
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
    estimate_with_profile(weights, aux, facts, requested, host, false)
}

/// A confirmed single-file manifest can identify an exact hybrid layout.
/// A digest declaration is descriptive only. Execution still requires a
/// fresh check of all signed bytes and the selected runtime.
pub fn estimate_entry(
    weights: u64,
    aux: u64,
    facts: &Facts,
    requested: Option<u64>,
    host: &Hardware,
    digest: &str,
) -> Result<Estimate, Error> {
    let pinned = digest == "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223"
        && weights == 1_280_835_840
        && facts.architecture.as_deref() == Some("qwen35")
        && facts.nonstandard_attention
        && facts.split.is_none()
        && facts.layers == Some(24)
        && facts.context == Some(262144)
        && [
            ("embedding_length", 2048),
            ("attention.head_count", 8),
            ("attention.head_count_kv", 2),
            ("attention.key_length", 256),
            ("attention.value_length", 256),
        ]
        .iter()
        .all(|(k, n)| {
            facts
                .dimensions
                .get(*k)
                .is_some_and(|d| d.as_slice() == [*n])
        });
    estimate_with_profile(weights, aux, Some(facts), requested, host, pinned)
}

fn estimate_with_profile(
    weights: u64,
    aux: u64,
    facts: Option<&Facts>,
    requested: Option<u64>,
    host: &Hardware,
    qwen35_2b: bool,
) -> Result<Estimate, Error> {
    let max = facts.and_then(|f| f.context).unwrap_or(u64::MAX);
    let context = requested.unwrap_or(max.min(8192));
    if weights == 0 || context == 0 || context > max || host.total_bytes == 0 {
        return Err(Error::Invalid);
    }
    // llama.cpp b11232, one sequence. Every fourth block uses F16 K/V.
    // The other blocks keep FP32 convolution history and delta-rule state.
    let (rate, fixed, alignment) = if qwen35_2b {
        let state = 18 * 4 * ((4 - 1) * (2048 + 2 * 16 * 128) + 128 * 2048);
        (Some(6 * 2 * 256 * 4), state, 256)
    } else {
        (facts.map(cache).transpose()?.flatten(), 0, 1)
    };
    let kv_bytes = rate
        .map(|n| {
            context
                .checked_next_multiple_of(alignment)
                .and_then(|tokens| n.checked_mul(tokens))
                .and_then(|bytes| bytes.checked_add(fixed))
                .ok_or(Error::Overflow)
        })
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
    let system = host
        .live_system_budget()
        .unwrap_or_else(|| host.system_ceiling());
    let graphics = if host.unified {
        (host.total_bytes - host.total_bytes.div_ceil(4))
            .min(system)
            .min(host.shared_graphics_limit.unwrap_or(system))
    } else {
        host.graphics_free_bytes
            .unwrap_or(host.graphics_bytes)
            .min(host.graphics_bytes)
            .saturating_sub(GIB)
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
        .and_then(|n| {
            capacity
                .saturating_sub(base)
                .saturating_sub(fixed)
                .checked_div(n)
        })
        .map(|n| n - n % alignment)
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

impl Estimate {
    /// Largest strictly smaller weight size under the same context and
    /// attention geometry. Unknown cache requirements have no safe result.
    pub fn shrink_ceiling(&self) -> Option<u64> {
        let kv = self.kv_bytes?;
        let room = self
            .usable_system_bytes
            .max(self.usable_graphics_bytes)
            .saturating_sub(self.auxiliary_bytes);
        // w + ceil(w / 5) <= room iff w <= floor(5 * room / 6).
        let floor_limit = room - room.div_ceil(6);
        Some(
            self.weights_bytes
                .saturating_sub(1)
                .min(floor_limit)
                .min(room.saturating_sub(GIB).saturating_sub(kv)),
        )
    }
}
