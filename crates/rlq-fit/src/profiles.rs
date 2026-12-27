//! Hypothetical capacities only. Never identify installed hardware by name.
use super::{Error, GIB, Hardware};
use schemars::JsonSchema;
use serde::Serialize;

const VERSION: u32 = 2;

// NVIDIA GeForce comparison tables, checked 2026-12-26.
// https://www.nvidia.com/en-us/geforce/graphics-cards/compare/
// https://www.nvidia.com/en-us/geforce/laptops/compare/
// Each row lists desktop and laptop configurations independently.
// No entry means unknown. Multiple sizes require explicit disambiguation.
const RTX: &[(&str, &[u64], &[u64])] = &[
    ("5090", &[32], &[24]),
    ("5080", &[16], &[16]),
    ("5070 ti", &[16], &[12]),
    ("5070", &[12], &[8, 12]),
    ("5060 ti", &[8, 16], &[]),
    ("5060", &[8], &[8]),
    ("5050", &[8], &[8]),
    ("4090", &[24], &[16]),
    ("4080 super", &[16], &[]),
    ("4080", &[16], &[12]),
    ("4070 ti super", &[16], &[]),
    ("4070 ti", &[12], &[]),
    ("4070 super", &[12], &[]),
    ("4070", &[12], &[8]),
    ("4060 ti", &[8, 16], &[]),
    ("4060", &[8], &[8]),
    ("4050", &[], &[6]),
];

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GraphicsProfile {
    Desktop,
    Laptop,
    Dedicated,
    Integrated,
}

fn capacity(text: &str) -> Result<u64, Error> {
    memory(text, false)
}
fn memory(text: &str, allow_zero: bool) -> Result<u64, Error> {
    let digits = text
        .strip_suffix("gib")
        .or_else(|| text.strip_suffix("gb"))
        .ok_or(Error::Unknown)?
        .trim_end();
    if allow_zero && digits == "0" {
        return Ok(0);
    }
    if !digits.bytes().all(|b| b.is_ascii_digit()) || digits.starts_with('0') {
        return Err(Error::Invalid);
    }
    digits
        .parse::<u64>()
        .ok()
        .filter(|n| (1..=65536).contains(n))
        .ok_or(Error::Invalid)
}

fn graphics(text: &str, host: &str) -> Result<(GraphicsProfile, u64), Error> {
    if text == "integrated" {
        return Ok((GraphicsProfile::Integrated, 0));
    }
    if let Some(size) = text.strip_suffix(" vram") {
        return Ok((GraphicsProfile::Dedicated, capacity(size)? * GIB));
    }
    let text = text.strip_prefix("nvidia ").unwrap_or(text);
    let text = text.strip_prefix("geforce ").unwrap_or(text);
    let model = text.strip_prefix("rtx ").ok_or(Error::Unknown)?;
    let portable = model
        .strip_suffix(" laptop gpu")
        .or_else(|| model.strip_suffix(" laptop"));
    if portable.is_some() && host == "pc" {
        return Err(Error::Invalid);
    }
    let laptop = portable.is_some() || host == "laptop";
    let model = portable.unwrap_or(model);
    let (model, requested) = if model.ends_with("gb") || model.ends_with("gib") {
        let end = model
            .strip_suffix("gib")
            .or_else(|| model.strip_suffix("gb"))
            .ok_or(Error::Unknown)?
            .trim_end();
        let (name, _) = end.rsplit_once(' ').ok_or(Error::Unknown)?;
        let size = model.strip_prefix(name).ok_or(Error::Unknown)?.trim_start();
        (name, Some(capacity(size)?))
    } else {
        (model, None)
    };
    let (_, desktop, mobile) = RTX
        .iter()
        .find(|(name, _, _)| *name == model)
        .ok_or(Error::Unknown)?;
    let (profile, sizes) = if laptop {
        (GraphicsProfile::Laptop, *mobile)
    } else {
        (GraphicsProfile::Desktop, *desktop)
    };
    let gb = match (requested, sizes) {
        (Some(n), values) if values.contains(&n) => n,
        (None, [n]) => *n,
        _ => return Err(Error::Unknown),
    };
    Ok((profile, gb * GIB))
}

impl Hardware {
    pub fn parse(raw: &str) -> Result<Self, Error> {
        if raw.len() > 128 || raw.bytes().any(|b| !b.is_ascii() || b.is_ascii_control()) {
            return Err(Error::Invalid);
        }
        let normalized = raw
            .split_ascii_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        let (gpu, host) = match normalized.split_once('+') {
            Some((gpu, host)) => (Some(gpu.trim()), host.trim()),
            None => (None, normalized.as_str()),
        };
        let (size, kind) = match host.rsplit_once(' ') {
            Some((size, kind @ ("mac" | "pc" | "laptop"))) => (size, kind),
            _ => (host, ""),
        };
        let total_bytes = capacity(size)? * GIB;
        let mut result = Self {
            total_bytes,
            available_bytes: None,
            graphics_bytes: 0,
            graphics_free_bytes: None,
            shared_graphics_limit: None,
            graphics_profile: None,
            unified: kind == "mac",
            table_version: VERSION,
        };
        if let Some(gpu) = gpu {
            if result.unified {
                return Err(Error::Invalid);
            }
            let (gpu, free) = match gpu.split_once(" (") {
                Some((name, free)) => (
                    name,
                    Some(memory(free.strip_suffix(" free)").ok_or(Error::Invalid)?, true)? * GIB),
                ),
                None => (gpu, None),
            };
            let (profile, bytes) = graphics(gpu, kind)?;
            if free.is_some_and(|f| bytes == 0 || f > bytes) {
                return Err(Error::Invalid);
            }
            result.graphics_profile = Some(profile);
            result.graphics_bytes = bytes;
            result.graphics_free_bytes = free;
        }
        Ok(result)
    }
}
