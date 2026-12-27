use super::{Error, Facts, MAX, Result, Unique, check};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Weights,
    Projector,
    Adapter,
    Base,
    Helper,
    Tokenizer,
    Config,
    Template,
    Licence,
    Card,
    Index,
    Optional,
    Ambiguous,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Self::Weights => "weights",
            Self::Projector => "projector",
            Self::Adapter => "adapter",
            Self::Base => "base",
            Self::Helper => "helper",
            Self::Tokenizer => "tokenizer",
            Self::Config => "config",
            Self::Template => "template",
            Self::Licence => "licence",
            Self::Card => "card",
            Self::Index => "index",
            Self::Optional => "optional",
            Self::Ambiguous => "ambiguous",
        }
    }
}

/// Filename evidence is provisional. Conflicting metadata needs review.
pub fn role(path: &str, facts: Option<&Facts>) -> Role {
    use Role::*;
    if path.len() > 65535 {
        return Ambiguous;
    }
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or_default();
    let tokens = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .collect::<BTreeSet<_>>();
    let arch = facts.and_then(|f| f.architecture.as_deref());
    let kind = facts.and_then(|f| f.kind.as_deref());
    if !name.ends_with(".gguf")
        && !name.ends_with(".safetensors")
        && (name.starts_with("license")
            || name.starts_with("licence")
            || name.starts_with("copying")
            || name.starts_with("notice"))
    {
        return Licence;
    }
    if matches!(
        name,
        "readme" | "readme.md" | "readme.txt" | "readme.rst" | "modelcard.md"
    ) {
        return Card;
    }
    if name.ends_with(".index.json") {
        return Index;
    }
    if name.ends_with(".gguf") || name.ends_with(".safetensors") {
        let mut matches = Vec::new();
        if tokens.iter().any(|v| v.starts_with("mmproj"))
            || tokens.contains("projector")
            || arch == Some("clip")
            || kind == Some("mmproj")
        {
            matches.push(Projector)
        }
        if tokens.contains("adapter") || tokens.contains("lora") || kind == Some("adapter") {
            matches.push(Adapter)
        }
        if ["dflash", "mtp", "draft", "speculative", "eagle"]
            .iter()
            .any(|t| tokens.iter().any(|value| value.starts_with(t)))
            || arch.is_some_and(|a| a.contains("mtp") || a.contains("dflash"))
        {
            matches.push(Helper)
        }
        if tokens.contains("tokenizer") || facts.is_some_and(|f| f.tensors == 0) {
            matches.push(Tokenizer)
        }
        return match matches.as_slice() {
            [] if matches!(kind, None | Some("model")) => Weights,
            [one] => *one,
            _ => Ambiguous,
        };
    }
    if name.contains("chat_template") || name.ends_with(".jinja") {
        return Template;
    }
    if [
        "tokenizer",
        "vocab",
        "merges",
        "added_tokens",
        "special_tokens",
        "sentencepiece",
    ]
    .iter()
    .any(|s| name.starts_with(s))
    {
        return Tokenizer;
    }
    if name.ends_with("config.json") || name == "params.json" {
        return Config;
    }
    if name == "base_model" {
        return Base;
    }
    Optional
}

pub struct Candidate<'a> {
    pub path: &'a str,
    pub facts: Facts,
}
#[derive(Debug)]
pub struct Variant<'a> {
    pub paths: Vec<&'a str>,
    pub rank: u8,
}

fn labels(stem: &str) -> impl Iterator<Item = &str> {
    stem.rsplit('/')
        .next()
        .unwrap_or_default()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
}

fn rank(stem: &str) -> u8 {
    labels(stem)
        .map(|token| match token.to_ascii_uppercase().as_str() {
            "Q4_K_M" => 0,
            "Q4" | "Q4_0" | "Q4_1" | "Q4_K" | "Q4_K_S" | "IQ4_NL" | "IQ4_XS" => 1,
            "Q5" | "Q5_0" | "Q5_1" | "Q5_K" | "Q5_K_S" | "Q5_K_M" => 2,
            "Q8" | "Q8_0" | "Q8_1" | "Q8_K" => 3,
            _ => 4,
        })
        .min()
        .unwrap_or(4)
}

/// Choose a provisional primary from a pinned inventory. The caller must
/// validate the downloaded headers with variants before sealing this choice.
pub fn choose_gguf<'a>(
    paths: impl IntoIterator<Item = &'a str>,
    label: &str,
) -> Result<Vec<&'a str>> {
    check(!label.is_empty())?;
    let mut groups = BTreeMap::new();
    for path in paths {
        let Some((stem, ext)) = path.rsplit_once('.') else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("gguf") || role(path, None) != Role::Weights {
            continue;
        }
        let (prefix, i, n) = parse_shard(stem)?;
        let (total, parts) = groups.entry(prefix).or_insert_with(|| (n, BTreeMap::new()));
        check(*total == n && parts.insert(i, path).is_none())?;
    }
    let mut options = Vec::new();
    for (prefix, (total, parts)) in groups {
        let auto = label.eq_ignore_ascii_case("gguf");
        if !auto
            && !parts.values().any(|p| *p == label)
            && !labels(prefix).any(|s| s.eq_ignore_ascii_case(label))
        {
            continue;
        }
        check(parts.len() as u64 == total)?;
        options.push(Variant {
            paths: parts.into_values().collect(),
            rank: if auto { rank(prefix) } else { 0 },
        });
    }
    Ok(preferred(&options)?.paths.clone())
}

fn parse_shard(stem: &str) -> Result<(&str, u64, u64)> {
    let basename = stem.rsplit('/').next().ok_or(Error::Invalid)?;
    if !basename.contains("-of-") {
        return Ok((stem, 1, 1));
    }
    let Some((before, total)) = stem.rsplit_once("-of-") else {
        return Ok((stem, 1, 1));
    };
    let (prefix, number) = before.rsplit_once('-').ok_or(Error::Invalid)?;
    let parse = |s: &str| -> Result<u64> {
        check(s.len() == 5 && s.bytes().all(|b| b.is_ascii_digit()))?;
        s.parse().map_err(|_| Error::Invalid)
    };
    let i = parse(number)?;
    let n = parse(total)?;
    check(i > 0 && i <= n && !prefix.is_empty())?;
    Ok((prefix, i, n))
}

/// Track names across split weight files in a single model. Different
/// quantizations can legitimately reuse every tensor name. The parser
/// already checks uniqueness within a file, so retain only split names.
#[derive(Default)]
pub struct ShardNames<'a> {
    sets: BTreeMap<&'a str, BTreeSet<String>>,
    count: usize,
}

impl<'a> ShardNames<'a> {
    pub fn observe(&mut self, path: &'a str, names: BTreeSet<String>) -> Result<()> {
        let (stem, ext) = path.rsplit_once('.').ok_or(Error::Invalid)?;
        check(ext.eq_ignore_ascii_case("gguf"))?;
        let (prefix, _, total) = parse_shard(stem)?;
        if total == 1 {
            return Ok(());
        }
        check(!names.is_empty())?;
        self.count = self.count.checked_add(names.len()).ok_or(Error::Limit)?;
        if self.count > super::TENSORS as usize {
            return Err(Error::Limit);
        }
        let seen = self.sets.entry(prefix).or_default();
        check(names.into_iter().all(|name| seen.insert(name)))
    }
}

#[test]
fn split_names_are_unique_within_one_variant() -> Result<()> {
    let mut sets = ShardNames::default();
    let one = || BTreeSet::from(["weight".to_owned()]);
    sets.observe("a-00002-of-00002.gguf", one())?;
    sets.observe("b-00001-of-00002.gguf", one())?;
    sets.observe("nested/a-00001-of-00002.gguf", one())?;
    assert_eq!(
        sets.observe("a-00001-of-00002.GGUF", one()),
        Err(Error::Invalid)
    );
    let mut limit = ShardNames {
        count: super::TENSORS as usize,
        ..Default::default()
    };
    assert_eq!(
        limit.observe("a-00002-of-00002.gguf", one()),
        Err(Error::Limit)
    );
    Ok(())
}

pub fn variants<'a>(files: &[Candidate<'a>]) -> Result<Vec<Variant<'a>>> {
    let mut groups = BTreeMap::new();
    for f in files {
        let Some((stem, ext)) = f.path.rsplit_once('.') else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("gguf") {
            continue;
        }
        match role(f.path, Some(&f.facts)) {
            Role::Weights => {}
            Role::Ambiguous => return Err(Error::Invalid),
            _ => continue,
        }
        let (prefix, i, n) = parse_shard(stem)?;
        check(match f.facts.split {
            Some(pair) => pair == (i - 1, n),
            None => n == 1,
        })?;
        let group = groups.entry((prefix, n)).or_insert_with(BTreeMap::new);
        check(group.insert(i, f).is_none())?;
    }
    let mut output = Vec::new();
    let mut seen = BTreeSet::new();
    for ((prefix, n), group) in groups {
        check(seen.insert(prefix) && group.len() as u64 == n)?;
        let first = group.get(&1).ok_or(Error::Invalid)?;
        let tensors = group.values().try_fold(0u64, |sum, f| {
            sum.checked_add(f.facts.tensors).ok_or(Error::Limit)
        })?;
        check(
            tensors <= super::TENSORS
                && group
                    .values()
                    .all(|f| f.facts.split_tensors.is_none_or(|total| total == tensors)),
        )?;
        check(group.values().all(|f| {
            f.facts.architecture == first.facts.architecture
                && f.facts.kind == first.facts.kind
                && (f.facts.layers.is_none() || f.facts.layers == first.facts.layers)
                && (f.facts.context.is_none() || f.facts.context == first.facts.context)
                && f.facts
                    .dimensions
                    .iter()
                    .all(|(k, v)| first.facts.dimensions.get(k) == Some(v))
        }))?;
        output.push(Variant {
            paths: group.values().map(|f| f.path).collect(),
            rank: rank(prefix.rsplit('/').next().unwrap_or_default()),
        });
    }
    output.sort_by_key(|v| v.rank);
    Ok(output)
}
pub fn preferred<'a, 'b>(options: &'b [Variant<'a>]) -> Result<&'b Variant<'a>> {
    let best = options
        .iter()
        .min_by_key(|v| v.rank)
        .ok_or(Error::Invalid)?;
    check(options.iter().filter(|v| v.rank == best.rank).count() == 1)?;
    Ok(best)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WeightIndex {
    weight_map: Unique<String>,
    #[serde(rename = "metadata")]
    _metadata: Option<Unique<serde::de::IgnoredAny>>,
}
/// Shard names must be validated vault-relative paths supplied by the host.
pub fn validate_index(bytes: &[u8], shards: &BTreeMap<&str, Vec<String>>) -> Result<()> {
    check(bytes.len() as u64 <= MAX)?;
    super::json_budget(bytes)?;
    let index: WeightIndex = serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
    let mut expected = index.weight_map.0;
    check(!expected.is_empty())?;
    for (path, names) in shards {
        check(
            path.ends_with(".safetensors")
                && !path.contains(['\\', ':'])
                && !path.split('/').any(|s| matches!(s, "" | "." | ".."))
                && !names.is_empty(),
        )?;
        for name in names {
            check(expected.remove(name).as_deref() == Some(*path))?;
        }
    }
    check(expected.is_empty())
}

/// Evidence missing from a selected primary and its matching companions.
/// This is an inventory check only. It cannot confer runtime compatibility.
pub fn assess(primary: &Facts, companions: &[Role], vision: bool) -> Vec<Role> {
    use Role::*;
    let mut missing = Vec::new();
    if primary.tensors == 0 || primary.architecture.is_none() {
        missing.push(Weights);
    }
    for (role, needed) in [
        (Licence, true),
        (Card, true),
        (Tokenizer, !primary.tokenizer),
        (Template, !primary.template),
        (Projector, vision),
    ] {
        if needed && !companions.contains(&role) {
            missing.push(role);
        }
    }
    missing
}

/// Input is restricted to companions already matched to this model by provenance.
pub fn projector<'a>(compatible: &[&'a str]) -> Result<&'a str> {
    let mut ranked = BTreeMap::<u8, Vec<&str>>::new();
    for &path in compatible {
        check(role(path, None) == Role::Projector)?;
        let upper = path.to_ascii_uppercase();
        let rank = if upper.contains("F16") && !upper.contains("BF16") {
            0
        } else if upper.contains("Q8") {
            1
        } else {
            2
        };
        ranked.entry(rank).or_default().push(path);
    }
    let (_, choices) = ranked.first_key_value().ok_or(Error::Invalid)?;
    match choices.as_slice() {
        [path] => Ok(path),
        _ => Err(Error::Invalid),
    }
}

#[derive(Debug, PartialEq)]
pub enum Selection {
    Keep,
    Redundant,
    ArchiveOnly,
    Review,
}

pub fn original(path: &str, has_safe: bool, required: bool) -> Selection {
    let lower = path.to_ascii_lowercase();
    let inert_only = [
        ".pkl", ".pickle", ".pt", ".pth", ".bin", ".ckpt", ".ipynb", ".py", ".sh", ".exe", ".dll",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext));
    let alternative = [".bin", ".pt", ".pth", ".ckpt", ".h5", ".msgpack", ".onnx"]
        .iter()
        .any(|ext| lower.ends_with(ext))
        || lower.starts_with("original/")
        || lower.starts_with("metal/");
    if has_safe && alternative && !required {
        return Selection::Redundant;
    }
    if inert_only {
        return Selection::ArchiveOnly;
    }
    match role(path, None) {
        Role::Ambiguous => Selection::Review,
        Role::Optional
            if !required
                && ![".md", ".txt", ".json", ".yaml", ".yml", ".toml"]
                    .iter()
                    .any(|ext| lower.ends_with(ext)) =>
        {
            Selection::Review
        }
        _ => Selection::Keep,
    }
}
