//! Tool-specific release trust. A runtime signer or server approval cannot
//! attest to the converter's build number or its sizing behaviour.
use super::{Authentication, Evidence, Failure, Payload};
use crate::{
    isolation::Method,
    release::{Qualification, hex, stable_tag},
};
use rlq_vault::records;

#[derive(Clone, PartialEq)]
pub(super) struct Identity {
    pub(super) version: String,
    pub(super) target: String,
    pub(super) commit: String,
    pub(super) signer: String,
    pub(super) manifest: String,
    pub(super) source: String,
    pub(super) program: String,
}

impl Identity {
    pub(super) fn observed(
        version: &str,
        key: &str,
        source: &str,
        data: &Evidence,
    ) -> Result<Self, Failure> {
        Ok(Self {
            version: version.to_owned(),
            target: data.target.clone(),
            commit: data.commit.clone(),
            signer: records::digest(records::public(key).map_err(|_| Authentication)?.as_bytes()),
            manifest: data.manifest_sha256.clone(),
            source: source.to_owned(),
            program: data.quantizer_sha256.clone().ok_or(Payload)?,
        })
    }
}

// Only independent application review can populate these fields. Never
// deserialize a pin or derive a build number from the version string.
#[derive(PartialEq)]
pub(super) struct Pin {
    pub(super) identity: Identity,
    pub(super) build: String,
    pub(super) method: Method,
    pub(super) team: Option<String>,
}

pub(super) fn approved() -> impl Iterator<Item = Pin> {
    std::iter::empty()
}

// Qualification for sizing alone never grants write access.
#[cfg(target_os = "macos")]
pub(super) fn writers() -> impl Iterator<Item = Pin> {
    std::iter::empty()
}

fn native(host: (&str, &str)) -> Option<(&'static str, Method)> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        crate::supervision::strict_target(host)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = host;
        None
    }
}

impl Pin {
    fn valid(&self, method: &Method) -> bool {
        let id = &self.identity;
        let valid_team = match method {
            Method::MacSandbox => self.team.as_deref().is_some_and(|t| {
                t.len() == 10
                    && t.bytes()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            }),
            Method::Namespace => self.team.is_none(),
            _ => false,
        };
        valid_team
            && method == &self.method
            && stable_tag(&id.version)
            && hex(&id.commit, 40)
            && [&id.signer, &id.manifest, &id.source, &id.program]
                .into_iter()
                .all(|s| hex(s, 64))
            && self.build.strip_prefix('b').is_some_and(|n| {
                (1..=10).contains(&n.len())
                    && !n.starts_with('0')
                    && n.bytes().all(|b| b.is_ascii_digit())
            })
    }
}

pub(super) enum Decision {
    Absent,
    Different,
    Exact(Box<Pin>),
}

#[cfg(any(all(test, target_os = "linux"), target_os = "macos"))]
pub(super) fn permits_write(reviewed: &Pin, sizing: Decision, writing: Decision) -> bool {
    [sizing, writing]
        .into_iter()
        .all(|decision| matches!(decision, Decision::Exact(pin) if pin.as_ref() == reviewed))
}

impl Decision {
    pub(super) fn report(self) -> (Qualification, Option<String>) {
        match self {
            Self::Absent => (Qualification::Unqualified, None),
            Self::Different => (Qualification::Mismatch, None),
            Self::Exact(pin) => (Qualification::Matched, Some(pin.build)),
        }
    }
}

pub(super) fn compare(id: &Identity, pins: impl Iterator<Item = Pin>) -> Decision {
    select(id, pins, (std::env::consts::OS, std::env::consts::ARCH))
}

fn select(id: &Identity, pins: impl Iterator<Item = Pin>, host: (&str, &str)) -> Decision {
    let Some((target, method)) = native(host) else {
        return Decision::Absent;
    };
    if target != id.target {
        return Decision::Absent;
    }
    let mut candidates =
        pins.filter(|p| p.identity.version == id.version && p.identity.target == target);
    let Some(pin) = candidates.next() else {
        return Decision::Absent;
    };
    if candidates.next().is_some() || !pin.valid(&method) {
        return Decision::Absent;
    }
    if &pin.identity != id {
        return Decision::Different;
    }
    Decision::Exact(Box::new(pin))
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;
    fn pin() -> Pin {
        Pin {
            identity: Identity {
                version: "v1.2.3".into(),
                target: "macos-arm64-metal".into(),
                commit: "1".repeat(40),
                signer: "2".repeat(64),
                manifest: "3".repeat(64),
                source: "4".repeat(64),
                program: "5".repeat(64),
            },
            build: "b123".into(),
            team: Some("AB12345678".into()),
            method: Method::MacSandbox,
        }
    }
    #[test]
    fn sizing_and_writer_must_agree_on_complete_pin() {
        let decide = |p| select(&pin().identity, std::iter::once(p), ("macos", "aarch64"));
        let exact = || decide(pin());
        assert!(permits_write(&pin(), exact(), exact()));
        for other in [
            Decision::Absent,
            Decision::Different,
            decide(Pin {
                build: "b124".into(),
                ..pin()
            }),
            decide(Pin {
                team: Some("AB12345679".into()),
                ..pin()
            }),
        ] {
            assert!(!permits_write(&pin(), exact(), other));
        }
        assert!(!permits_write(&pin(), Decision::Absent, exact()));
    }

    #[test]
    fn exact_independent_quantizer_only() {
        let mac = ("macos", "aarch64");
        let id = pin().identity;
        let report = |p| select(&id, std::iter::once(p), mac).report();
        let absent = (Qualification::Unqualified, None);
        assert_eq!(select(&id, approved(), mac).report(), absent);
        assert_eq!(
            select(&id, [pin(), pin()].into_iter(), mac).report(),
            absent
        );
        assert_eq!(
            select(&id, [pin()].into_iter(), ("macos", "x86_64")).report(),
            absent
        );
        assert_eq!(report(pin()), (Qualification::Matched, Some("b123".into())));
        for field in 0..5 {
            let mut p = pin();
            match field {
                0 => p.identity.commit = "a".repeat(40),
                1 => p.identity.signer = "a".repeat(64),
                2 => p.identity.source = "a".repeat(64),
                3 => p.identity.manifest = "a".repeat(64),
                _ => p.identity.program = "a".repeat(64),
            }
            assert_eq!(report(p), (Qualification::Mismatch, None));
        }
        for build in ["", "b", "b0", "b01", "v1.2.3", "b12345678901", "b1\n"] {
            assert_eq!(
                report(Pin {
                    build: build.into(),
                    ..pin()
                }),
                absent
            );
        }
        for bad in [
            Pin {
                team: None,
                ..pin()
            },
            Pin {
                team: Some("a".repeat(10)),
                ..pin()
            },
            Pin {
                method: Method::Namespace,
                ..pin()
            },
        ] {
            assert_eq!(report(bad), absent);
        }
        let mut malformed = pin();
        malformed.identity.commit = "A".repeat(40);
        assert_eq!(report(malformed), absent);
        let mut duplicate = pin();
        duplicate.build.clear();
        assert_eq!(
            select(&id, [pin(), duplicate].into_iter(), mac).report(),
            absent
        );
        let mut wrong_release = pin();
        wrong_release.identity.version = "v1.2.4".into();
        assert_eq!(report(wrong_release), absent);
        let mut linux = pin();
        linux.identity.target = "linux-x64-cpu".into();
        linux.team = None;
        linux.method = Method::Namespace;
        let cpu = linux.identity.clone();
        assert_eq!(
            select(&cpu, [linux].into_iter(), ("linux", "x86_64"))
                .report()
                .0,
            Qualification::Matched
        );
    }
}
