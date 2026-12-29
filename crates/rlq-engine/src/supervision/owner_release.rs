//! Independent owner input. Never deserialize this from a candidate,
//! portable records, the model, or the cache.
use super::valid_key;
use crate::{isolation::Method, release::Candidate};

pub(super) struct Approved {
    version: String,
    commit: String,
    developer_team: Option<String>,
    target: String,
    signer: String,
    manifest: String,
    source: String,
    server: String,
    method: Method,
}

pub(super) fn valid_team(team: &str) -> bool {
    team.len() == 10
        && team
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

impl Approved {
    #[cfg(target_os = "macos")]
    pub(super) fn developer_team(&self) -> std::io::Result<&str> {
        self.developer_team
            .as_deref()
            .filter(|team| valid_team(team))
            .ok_or_else(|| std::io::ErrorKind::PermissionDenied.into())
    }

    // Before staging there is no observed sandbox method yet. The actual
    // probe must independently match this same pin after staging.
    pub(super) fn preflight(
        &self,
        current: &Candidate,
        host: (&str, &str),
        accepted_landlock: bool,
    ) -> bool {
        current.local_space_sufficient
            && self.matches(current, host, &self.method, accepted_landlock)
    }

    pub(super) fn matches(
        &self,
        current: &Candidate,
        (os, arch): (&str, &str),
        observed: &Method,
        accepted_landlock: bool,
    ) -> bool {
        let native = matches!(
            (os, arch, self.target.as_str()),
            (
                "linux",
                "x86_64",
                "linux-x64-cpu" | "linux-x64-vulkan" | "linux-x64-cuda"
            ) | (
                "linux",
                "aarch64",
                "linux-arm64-cpu" | "linux-arm64-vulkan" | "linux-arm64-cuda"
            ) | ("macos", "aarch64", "macos-arm64-metal")
        );
        let exact_method = matches!(
            (os, observed, accepted_landlock),
            ("linux", Method::Namespace, false)
                | ("linux", Method::LandlockTcp | Method::LandlockTcpUdp, true)
                | ("macos", Method::MacSandbox, false)
        );
        let team = match os {
            "macos" => self.developer_team.as_deref().is_some_and(valid_team),
            _ => self.developer_team.is_none(),
        };
        team && exact_method
            && observed == &self.method
            && current.cache_verified
            && current.pinned
            && crate::release::stable_tag(&self.version)
            && self.version == current.version
            && crate::release::hex(&self.commit, 40)
            && self.commit == current.commit
            && native
            && self.target == current.target
            && [
                (&self.signer, &current.signer),
                (&self.manifest, &current.manifest_sha256),
                (&self.source, &current.source_manifest_sha256),
                (&self.server, &current.server_sha256),
            ]
            .into_iter()
            .all(|(pin, value)| valid_key(pin.as_bytes()) && pin == value)
    }
}

#[cfg(test)]
impl Approved {
    pub(super) fn fixture() -> Self {
        Self {
            version: "v1.2.3".into(),
            commit: "e".repeat(40),
            developer_team: None,
            target: "linux-x64-cpu".into(),
            signer: "1".repeat(64),
            manifest: "2".repeat(64),
            source: "3".repeat(64),
            server: "4".repeat(64),
            method: Method::Namespace,
        }
    }
}

#[test]
fn owner_review_is_exact_and_native() {
    let mut approved = Approved::fixture();
    let current = fixture_candidate();
    let check = |candidate: &Candidate| {
        approved.matches(candidate, ("linux", "x86_64"), &Method::Namespace, false)
    };
    check_pins(&current, check);
    check_pins(&current, |candidate| {
        approved.preflight(candidate, ("linux", "x86_64"), false)
    });
    assert!(!approved.matches(&current, ("linux", "aarch64"), &Method::Namespace, false));
    assert!(!approved.matches(&current, ("linux", "x86_64"), &Method::LandlockTcpUdp, true));
    approved.method = Method::LandlockTcpUdp;
    assert!(!approved.matches(
        &current,
        ("linux", "x86_64"),
        &Method::LandlockTcpUdp,
        false
    ));
    assert!(!approved.matches(&current, ("linux", "x86_64"), &Method::LandlockTcp, true));
    assert!(approved.matches(&current, ("linux", "x86_64"), &Method::LandlockTcpUdp, true));
    let mut other = current.clone();
    for (target, expected) in [
        ("linux-arm64-vulkan", true),
        ("linux-arm64-cudart", false),
        ("windows-arm64-cpu", false),
    ] {
        approved.target = target.into();
        other.target = target.into();
        assert_eq!(
            approved.matches(&other, ("linux", "aarch64"), &Method::LandlockTcpUdp, true),
            expected
        );
    }
}

#[test]
fn mac_review_requires_an_exact_metal_release_and_sandbox() {
    let mut approved = Approved::fixture();
    approved.method = Method::MacSandbox;
    approved.target = "macos-arm64-metal".into();
    approved.developer_team = Some("A1B2C3D4E5".into());
    let mut current = fixture_candidate();
    current.target = approved.target.clone();
    let mac = ("macos", "aarch64");
    let check =
        |candidate: &Candidate| approved.matches(candidate, mac, &Method::MacSandbox, false);
    check_pins(&current, check);
    check_pins(&current, |candidate| {
        approved.preflight(candidate, mac, false)
    });
    assert!(!approved.matches(&current, ("macos", "x86_64"), &Method::MacSandbox, false));
    assert!(!approved.matches(&current, ("linux", "aarch64"), &Method::MacSandbox, false));
    assert!(!approved.matches(&current, mac, &Method::MacSandbox, true));
    for method in [
        Method::Namespace,
        Method::LandlockTcp,
        Method::LandlockTcpUdp,
        Method::None,
    ] {
        approved.method = method;
        assert!(!approved.matches(&current, mac, &approved.method, false));
    }
    approved.method = Method::MacSandbox;
    for target in ["macos-arm64-cpu", "macos-x64-metal", "linux-arm64-cpu"] {
        approved.target = target.into();
        current.target = target.into();
        assert!(!approved.matches(&current, mac, &Method::MacSandbox, false));
    }
}

#[cfg(test)]
fn fixture_candidate() -> Candidate {
    Candidate {
        version: "v1.2.3".into(),
        target: "linux-x64-cpu".into(),
        signer: "1".repeat(64),
        manifest_sha256: "2".repeat(64),
        source_manifest_sha256: "3".repeat(64),
        server_sha256: "4".repeat(64),
        commit: "e".repeat(40),
        minimum_os: "22.04".into(),
        cache_verified: true,
        pinned: true,
        library_count: 1,
        required_library_count: 1,
        code_bytes: 100,
        session_peak_bytes: 4096,
        local_space_sufficient: true,
        cache_copy_bytes: 0,
        cache_peak_bytes: 0,
        cache_space_sufficient: true,
        generated_text: false,
        previous_generation: None,
        loader_verified: false,
        launch_authorized: false,
    }
}

#[cfg(test)]
fn check_pins(current: &Candidate, check: impl Fn(&Candidate) -> bool) {
    assert!(check(current));
    for change in 0..9 {
        let mut changed = current.clone();
        match change {
            0 => changed.signer = "a".repeat(64),
            1 => changed.source_manifest_sha256 = "a".repeat(64),
            2 => changed.manifest_sha256 = "a".repeat(64),
            3 => changed.server_sha256 = "a".repeat(64),
            4 => changed.version = "v1.2.4".into(),
            5 => changed.target = "linux-x64-cuda".into(),
            6 => changed.pinned = false,
            7 => changed.commit = "f".repeat(40),
            _ => changed.cache_verified = false,
        }
        assert!(!check(&changed));
    }
}

#[test]
fn owner_preflight_reserves_space_once_and_rechecks_the_observed_method() {
    let mut approved = Approved::fixture();
    let mut current = fixture_candidate();
    let host = ("linux", "x86_64");
    current.local_space_sufficient = false;
    assert!(!approved.preflight(&current, host, false));
    assert!(approved.matches(&current, host, &Method::Namespace, false));
    current.local_space_sufficient = true;
    approved.method = Method::LandlockTcp;
    assert!(!approved.preflight(&current, host, false));
    assert!(approved.preflight(&current, host, true));
    assert!(!approved.matches(&current, host, &Method::LandlockTcpUdp, true));
    assert!(approved.matches(&current, host, &Method::LandlockTcp, true));
    for commit in [
        "e".repeat(39),
        "e".repeat(41),
        "E".repeat(40),
        "x".repeat(40),
    ] {
        approved.commit = commit.clone();
        current.commit = commit;
        assert!(!approved.preflight(&current, host, true));
        assert!(!approved.matches(&current, host, &Method::LandlockTcp, true));
    }
}

#[test]
fn owner_team_is_mandatory_on_mac_and_absent_on_linux() {
    let mut approved = Approved::fixture();
    let mut current = fixture_candidate();
    approved.developer_team = Some("A1B2C3D4E5".into());
    let linux = ("linux", "x86_64");
    assert!(!approved.preflight(&current, linux, false));
    assert!(!approved.matches(&current, linux, &Method::Namespace, false));
    approved.target = "macos-arm64-metal".into();
    current.target = approved.target.clone();
    approved.method = Method::MacSandbox;
    let mac = ("macos", "aarch64");
    #[cfg(target_os = "macos")]
    assert_eq!(approved.developer_team().ok(), Some("A1B2C3D4E5"));
    for team in [
        None,
        Some(""),
        Some("123456789"),
        Some("abcd123456"),
        Some("123456789/"),
        Some("AAAAAAAAAAA"),
    ] {
        approved.developer_team = team.map(str::to_owned);
        assert!(!approved.preflight(&current, mac, false));
        assert!(!approved.matches(&current, mac, &Method::MacSandbox, false));
        #[cfg(target_os = "macos")]
        assert!(approved.developer_team().is_err());
    }
}
