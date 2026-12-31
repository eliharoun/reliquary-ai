//! Embedded editorial estimates are read-only. Only a new source plan can
//! check current access, observed hashes, costs and approval.
use crate::contract::*;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Guide {
    format: u32,
    pub observed_utc: String,
    pub(crate) uses: BTreeMap<String, Vec<String>>,
    pub(crate) models: Vec<Entry>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    pub(crate) repo: String,
    pub(crate) revision: String,
    pub(crate) licence: String,
    pub(crate) reason: String,
    alias: String,
    maker: String,
    original: String,
    original_revision: String,
    trusted_uploaders: Vec<String>,
    pub(crate) ratings: BTreeMap<String, u8>,
    pub(crate) files: Vec<RemoteItem>,
}

impl Guide {
    pub fn load() -> Result<Self> {
        let guide: Self = toml::from_str(include_str!("../../../data/models.toml"))
            .map_err(|_| Fault::Invalid)?;
        let mut names = BTreeSet::new();
        if guide.format != 1
            || guide.observed_utc.parse::<jiff::civil::Date>().is_err()
            || !(1..=12).contains(&guide.models.len())
            || guide.uses.len() != 5
            || guide.uses.iter().any(|(use_name, aliases)| {
                std::iter::once(use_name).chain(aliases).any(|s| {
                    s.is_empty()
                        || !s.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
                        || !names.insert(s)
                })
            })
        {
            return Err(Fault::Invalid);
        }
        let mut aliases = BTreeSet::new();
        for entry in &guide.models {
            validate(&entry.repo)?;
            validate(&entry.original)?;
            if entry.alias.is_empty()
                || entry.licence.is_empty()
                || entry.reason.is_empty()
                || entry.ratings.is_empty()
                || !entry
                    .alias
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b".-".contains(&c))
                || !aliases.insert(&entry.alias)
                || entry.repo == entry.original
                || !hex(&entry.revision, 40)
                || !hex(&entry.original_revision, 40)
                || entry.original.split_once('/').map(|v| v.0) != Some(entry.maker.as_str())
                || !entry
                    .trusted_uploaders
                    .iter()
                    .any(|u| entry.repo.split_once('/').is_some_and(|v| v.0 == u))
            {
                return Err(Fault::Invalid);
            }
        }
        Ok(guide)
    }
}
pub(crate) fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[cfg(feature = "https")]
impl Entry {
    #[cfg(unix)]
    pub(crate) fn recommended_request(
        &self,
        limit: Option<String>,
        between: Option<String>,
    ) -> Result<Input> {
        let images = self.files.iter().any(|f| f.role == "projector");
        if images != self.ratings.contains_key("vision")
            || !(1..=128).contains(&self.files.len())
            || !rlq_vault::paths::distinct(self.files.iter().map(|f| f.path.as_str()))
        {
            return Err(Fault::Invalid);
        }
        let mut input = self.request(false, images)?;
        let Input::Hub {
            limit: rate,
            between: hours,
            ..
        } = &mut input
        else {
            return Err(Fault::Invalid);
        };
        *rate = limit;
        *hours = between;
        Ok(input)
    }

    #[cfg(unix)]
    pub(crate) fn verify_recommendation(&self, plan: &RemotePlan) -> Result<()> {
        // The catalogue describes the selected archive, not all variants in
        // the repository. Compare full records, including Git evidence for
        // companion files. The live licence remains part of the review.
        if plan.revision != self.revision
            || plan.source_url
                != format!(
                    "https://huggingface.co/{}/tree/{}",
                    self.repo, self.revision
                )
            || self
                .repo
                .split_once('/')
                .is_none_or(|(owner, _)| owner != plan.uploader)
            || plan.variant != "gguf"
            || plan.selected.len() != self.files.len()
            || !self.files.iter().all(|file| plan.selected.contains(file))
        {
            return Err(Fault::Changed);
        }
        Ok(())
    }

    fn image_pair(&self, plan: &RemotePlan) -> Result<u64> {
        let mut extra = None;
        for role in ["weights", "projector"] {
            let expected = self
                .files
                .iter()
                .find(|item| item.role == role)
                .ok_or(Fault::Invalid)?;
            let mut found = plan.selected.iter().filter(|item| item.role == role);
            if expected.algorithm != "sha256"
                || found.next() != Some(expected)
                || found.next().is_some()
            {
                return Err(Fault::Changed);
            }
            if role == "projector" {
                extra = Some(expected.size)
            }
        }
        extra.ok_or(Fault::Changed)
    }
    fn request(&self, original: bool, images: bool) -> Result<Input> {
        let mut include = Vec::new();
        let (repo, revision, variant) = if original {
            (&self.original, &self.original_revision, "original")
        } else {
            let file = |role: &str| -> Result<&str> {
                let mut matches = self.files.iter().filter(|f| f.role == role);
                let item = matches.next().ok_or(Fault::Invalid)?;
                if matches.next().is_some()
                    || rlq_model::role(&item.path, None).label() != role
                    || !rlq_vault::paths::valid(&item.path)
                {
                    return Err(Fault::Invalid);
                }
                Ok(&item.path)
            };
            if images {
                include.push(file("projector")?.into())
            }
            (&self.repo, &self.revision, file("weights")?)
        };
        Ok(Input::Hub {
            repo: repo.clone(),
            revision: revision.clone(),
            name: crate::archive_name(repo)?,
            variant: Some(variant.into()),
            include,
            exclude: vec![],
            expected: vec![],
            use_hf_token: false,
            cached_token: false,
            limit: None,
            between: None,
        })
    }
}

#[cfg(feature = "https")]
#[cfg(any(unix, test))]
pub(crate) fn family_requests(alias: &str, variant: &str) -> Result<Vec<Input>> {
    let entry = Guide::load()?
        .models
        .into_iter()
        .find(|m| m.alias == alias)
        .ok_or(Fault::Invalid)?;
    match variant {
        "chat" => Ok(vec![entry.request(false, false)?]),
        "images" => Ok(vec![entry.request(false, true)?]),
        "original" => Ok(vec![entry.request(true, false)?]),
        "both" => Ok(vec![
            entry.request(false, false)?,
            entry.request(true, false)?,
        ]),
        _ => Err(Fault::Invalid),
    }
}

#[cfg(feature = "https")]
pub(crate) fn curated(term: &str, offline: bool) -> Result<Option<Search>> {
    curated_for(term, offline, false)
}

#[cfg(feature = "https")]
pub(crate) fn curated_for(term: &str, offline: bool, scoped: bool) -> Result<Option<Search>> {
    let Some(entry) = Guide::load()?
        .models
        .into_iter()
        .find(|m| m.alias.eq_ignore_ascii_case(term))
    else {
        return Ok(None);
    };
    let mut choices = Vec::new();
    let mut both_bytes = 0u64;
    let mut images_extra_bytes = None;
    for original in [false, true] {
        let images = !original && entry.files.iter().any(|f| f.role == "projector");
        let request = entry.request(original, images)?;
        let (_, _, plan) = if scoped {
            crate::remote::resolve_for(&request, offline, true)?
        } else {
            crate::remote::resolve(&request, offline)?
        };
        let extra = if images {
            let extra = entry.image_pair(&plan)?;
            images_extra_bytes = Some(extra);
            extra
        } else {
            0
        };
        let bytes = plan.bytes.checked_sub(extra).ok_or(Fault::Invalid)?;
        both_bytes = both_bytes.checked_add(bytes).ok_or(Fault::Invalid)?;
        choices.push(Choice {
            repo: if original {
                entry.original.clone()
            } else {
                entry.repo.clone()
            },
            unofficial: plan.uploader != entry.maker,
            creator: Some(entry.maker.clone()),
            uploader: plan.uploader,
            licence: plan.licence,
            licence_review: Some(plan.licence_review),
            revision: Some(plan.revision),
            bytes: Some(bytes),
            restricted: false,
        });
    }
    Ok(Some(Search {
        choices,
        family: Some(FamilyOffer {
            alias: entry.alias,
            both_bytes,
            images_extra_bytes,
        }),
    }))
}

#[cfg(feature = "https")]
impl Guide {
    #[cfg(unix)]
    pub(crate) fn recommendation(repo: &str, revision: &str) -> Result<Entry> {
        if !hex(revision, 40) {
            return Err(Fault::Invalid);
        }
        let mut entries = Self::load()?.models.into_iter().filter(|e| e.repo == repo);
        let entry = entries.next().ok_or(Fault::Invalid)?;
        if entries.next().is_some() || entry.revision != revision {
            return Err(Fault::Changed);
        }
        Ok(entry)
    }

    #[cfg(unix)]
    pub(crate) fn verify_image_pair(alias: &str, plan: &RemotePlan) -> Result<()> {
        let guide = Self::load()?;
        let entry = guide
            .models
            .iter()
            .find(|item| item.alias == alias)
            .ok_or(Fault::Invalid)?;
        entry.image_pair(plan)?;
        Ok(())
    }
    pub(crate) fn preferred(&self, owner: &str) -> bool {
        self.models.iter().any(|entry| {
            entry.maker == owner || entry.trusted_uploaders.iter().any(|name| name == owner)
        })
    }
    pub(crate) fn creator(&self, repo: &str, revision: &str) -> Option<String> {
        self.models
            .iter()
            .find(|entry| {
                (entry.repo == repo && entry.revision == revision)
                    || (entry.original == repo && entry.original_revision == revision)
            })
            .map(|entry| entry.maker.clone())
    }
}

#[cfg(all(test, feature = "https"))]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn recommendations_pin_variant_schedule_and_every_file() -> Result<()> {
        assert!(matches!(
            Guide::recommendation("other/repo", &"a".repeat(40)),
            Err(Fault::Invalid)
        ));
        for entry in Guide::load()?.models {
            assert!(matches!(
                Guide::recommendation(&entry.repo, &entry.original_revision),
                Err(Fault::Changed)
            ));
            let pinned = Guide::recommendation(&entry.repo, &entry.revision)?;
            let Input::Hub {
                repo,
                revision,
                variant: Some(weight),
                include,
                exclude,
                use_hf_token: false,
                cached_token: false,
                limit: Some(limit),
                between: Some(hours),
                ..
            } = pinned.recommended_request(Some("5MB/s".into()), Some("22:00-07:00".into()))?
            else {
                return Err(Fault::Invalid);
            };
            assert_eq!((&repo, &revision), (&entry.repo, &entry.revision));
            assert_eq!((limit.as_str(), hours.as_str()), ("5MB/s", "22:00-07:00"));
            assert!(
                entry
                    .files
                    .iter()
                    .any(|f| f.role == "weights" && f.path == weight)
            );
            assert_eq!(
                include,
                entry
                    .files
                    .iter()
                    .filter(|f| f.role == "projector")
                    .map(|f| f.path.clone())
                    .collect::<Vec<_>>()
            );
            assert!(exclude.is_empty());

            let mut plan = RemotePlan {
                source_url: format!("https://huggingface.co/{repo}/tree/{revision}"),
                revision,
                uploader: repo.split_once('/').ok_or(Fault::Invalid)?.0.into(),
                creator: Some(entry.maker),
                variant: "gguf".into(),
                licence: None,
                licence_review: crate::licences::review(None)?,
                bytes: entry.files.iter().map(|f| f.size).sum(),
                selected: entry.files,
                excluded: vec![],
                missing: vec![],
                reuse: None,
                protected_bytes: 0,
                recovery_bytes: 0,
                index_bytes: 0,
                retry_allowance_bytes: 0,
            };
            plan.selected.reverse();
            pinned.verify_recommendation(&plan)?;
            let changed = |p: &RemotePlan| {
                assert!(matches!(
                    pinned.verify_recommendation(p),
                    Err(Fault::Changed)
                ))
            };
            for file in &plan.selected {
                let mut altered = plan.clone();
                let first = altered
                    .selected
                    .iter_mut()
                    .find(|f| f.path == file.path)
                    .ok_or(Fault::Invalid)?;
                first.hash = "0".repeat(file.hash.len());
                changed(&altered);
            }
            let mut altered = plan.clone();
            altered.selected.pop();
            changed(&altered);
            let mut altered = plan.clone();
            altered
                .selected
                .push(plan.selected.first().ok_or(Fault::Invalid)?.clone());
            changed(&altered);
            let mut altered = plan.clone();
            altered.revision = "b".repeat(40);
            changed(&altered);
            plan.source_url.push_str("/different");
            changed(&plan);
        }
        Ok(())
    }
    #[cfg(feature = "https")]
    #[test]
    fn aliases_pin_both_revisions_and_creator_claims() -> Result<()> {
        let guide = Guide::load()?;
        for entry in &guide.models {
            assert_eq!(
                guide.creator(&entry.repo, &entry.revision),
                Some(entry.maker.clone())
            );
            assert_eq!(
                guide.creator(&entry.original, &entry.original_revision),
                Some(entry.maker.clone())
            );
            assert_eq!(guide.creator(&entry.repo, &entry.original_revision), None);
            let requests = family_requests(&entry.alias, "both")?;
            let [
                Input::Hub { repo, revision, .. },
                Input::Hub {
                    repo: source,
                    revision: original,
                    ..
                },
            ] = requests.as_slice()
            else {
                return Err(Fault::Invalid);
            };
            assert_eq!((repo, revision), (&entry.repo, &entry.revision));
            assert_eq!(
                (source, original),
                (&entry.original, &entry.original_revision)
            );
            assert_eq!(
                family_requests(&entry.alias, "images").is_ok(),
                entry.alias == "smolvlm"
            );
        }
        assert!(family_requests("unlisted", "both").is_err());
        Ok(())
    }
}

pub(crate) fn validate(repo: &str) -> Result<()> {
    let atom = |s: &str| {
        !s.is_empty()
            && s.len() <= 128
            && s != "."
            && s != ".."
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    };
    if !repo
        .split_once('/')
        .is_some_and(|(a, b)| atom(a) && atom(b))
    {
        return Err(Fault::Invalid);
    }
    Ok(())
}
