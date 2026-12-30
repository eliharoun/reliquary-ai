//! Independent owner input. Never deserialize this from a candidate,
//! portable records, the model, or the cache.
use super::valid_key;
#[cfg(feature = "gateway-http")]
use crate::{gateway::TextClient, release::Capabilities};
use crate::{
    isolation::Method,
    release::{Candidate, Qualification},
};
use std::io;

#[derive(PartialEq, Eq)]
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

#[cfg(feature = "gateway-http")]
impl Approved {
    // A release qualified for diagnostics still needs independent approval
    // for each client protocol. Never derive these rows from qualified().
    fn clients() -> impl Iterator<Item = (TextClient, Self)> {
        std::iter::empty()
    }

    // The comparison grant covers timed local prompts only. A diagnostic
    // release or even a serving approval is insufficient.
    fn comparisons() -> impl Iterator<Item = Self> {
        std::iter::empty()
    }

    // Interactive user prompts need a separate grant from diagnostics,
    // timed comparisons and client protocols, including for the same build.
    fn chats() -> impl Iterator<Item = Self> {
        std::iter::empty()
    }

    pub(super) fn for_chat(version: &str, target: &str, method: &Method) -> io::Result<Self> {
        Self::for_host(version, target, method, false)?.require_capability(
            (std::env::consts::OS, std::env::consts::ARCH),
            Self::chats(),
        )
    }

    pub(super) fn for_comparison(version: &str, target: &str, method: &Method) -> io::Result<Self> {
        Self::for_host(version, target, method, false)?.require_capability(
            (std::env::consts::OS, std::env::consts::ARCH),
            Self::comparisons(),
        )
    }

    pub(super) fn for_client(
        version: &str,
        target: &str,
        method: &Method,
        client: TextClient,
    ) -> io::Result<Self> {
        Self::for_host(version, target, method, false)?.require_client(
            (std::env::consts::OS, std::env::consts::ARCH),
            client,
            Self::clients(),
        )
    }

    fn require_client(
        self,
        host: (&str, &str),
        client: TextClient,
        approvals: impl Iterator<Item = (TextClient, Self)>,
    ) -> io::Result<Self> {
        self.require_capability(
            host,
            approvals.filter_map(|(mode, pin)| (mode == client).then_some(pin)),
        )
    }

    fn require_capability(
        self,
        host: (&str, &str),
        pins: impl Iterator<Item = Self>,
    ) -> io::Result<Self> {
        self.check_capability(host, pins)?;
        Ok(self)
    }

    fn check_capability(
        &self,
        host: (&str, &str),
        pins: impl Iterator<Item = Self>,
    ) -> io::Result<()> {
        if !strict_target(host)
            .is_some_and(|(target, method)| target == self.target && method == self.method)
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let release = Self::select(pins, host, &self.version, &self.target, &self.method, false)?;
        if self != &release {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

// Compute display evidence only. Never trust flags, including qualification,
// already present in the candidate. Launch paths still select their own pins.
#[cfg(feature = "gateway-http")]
pub(crate) fn capabilities(current: &Candidate) -> Capabilities {
    if cfg!(target_os = "linux") && sysinfo::System::distribution_id() != "ubuntu" {
        return Capabilities::default();
    }
    capability_report(
        current,
        (std::env::consts::OS, std::env::consts::ARCH),
        Approved::qualified(),
        Approved::chats(),
        Approved::comparisons(),
        Approved::clients,
    )
}

#[cfg(feature = "gateway-http")]
fn capability_report<I: Iterator<Item = (TextClient, Approved)>>(
    current: &Candidate,
    host: (&str, &str),
    releases: impl Iterator<Item = Approved>,
    chats: impl Iterator<Item = Approved>,
    comparisons: impl Iterator<Item = Approved>,
    clients: impl Fn() -> I,
) -> Capabilities {
    let Some((target, method)) = strict_target(host) else {
        return Capabilities::default();
    };
    let Ok(pin) = Approved::select(releases, host, &current.version, target, &method, false) else {
        return Capabilities::default();
    };
    if !pin.same_release(current) {
        return Capabilities::default();
    }
    let client = |wanted| {
        pin.check_capability(
            host,
            clients().filter_map(|(mode, row)| (mode == wanted).then_some(row)),
        )
        .is_ok()
    };
    Capabilities {
        chat: pin.check_capability(host, chats).is_ok(),
        comparison: pin.check_capability(host, comparisons).is_ok(),
        codex: client(TextClient::Codex),
        claude_code: client(TextClient::ClaudeCode),
    }
}

// Qualification describes the signed release only. It grants no capability.
// The watcher obtains its own independent approval and repeats the comparison.
pub(crate) fn qualification(current: &Candidate) -> Qualification {
    classify(
        current,
        (std::env::consts::OS, std::env::consts::ARCH),
        Approved::qualified(),
    )
}

pub(crate) fn strict_target(host: (&str, &str)) -> Option<(&'static str, Method)> {
    match host {
        ("macos", "aarch64") => Some(("macos-arm64-metal", Method::MacSandbox)),
        ("linux", "x86_64") => Some(("linux-x64-cpu", Method::Namespace)),
        ("linux", "aarch64") => Some(("linux-arm64-cpu", Method::Namespace)),
        _ => None,
    }
}

fn classify(
    current: &Candidate,
    host: (&str, &str),
    releases: impl Iterator<Item = Approved>,
) -> Qualification {
    let Some((target, method)) = strict_target(host) else {
        return Qualification::Unqualified;
    };
    if target != current.target {
        return Qualification::Unqualified;
    }
    match Approved::select(releases, host, &current.version, target, &method, false) {
        Err(_) => Qualification::Unqualified,
        Ok(pin) if pin.same_release(current) => Qualification::Matched,
        Ok(_) => Qualification::Mismatch,
    }
}

pub(super) fn valid_team(team: &str) -> bool {
    team.len() == 10
        && team
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

impl Approved {
    // Only independently reviewed releases may be compiled into this table.
    // No runtime is qualified yet. Never fall back to the installed inventory.
    fn qualified() -> impl Iterator<Item = Self> {
        std::iter::empty()
    }

    #[cfg(any(test, feature = "gateway-http"))]
    pub(super) fn for_host(
        version: &str,
        target: &str,
        method: &Method,
        accepted_landlock: bool,
    ) -> io::Result<Self> {
        Self::select(
            Self::qualified(),
            (std::env::consts::OS, std::env::consts::ARCH),
            version,
            target,
            method,
            accepted_landlock,
        )
    }

    fn select(
        releases: impl Iterator<Item = Self>,
        host: (&str, &str),
        version: &str,
        target: &str,
        method: &Method,
        accepted_landlock: bool,
    ) -> io::Result<Self> {
        let mut found = releases
            .filter(|pin| pin.version == version && pin.target == target && &pin.method == method);
        // Reject duplicate selectors even if one entry has malformed pins.
        let pin = found.next().ok_or(io::ErrorKind::PermissionDenied)?;
        if found.next().is_some() || !pin.valid_for(host, accepted_landlock) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(pin)
    }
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
        host: (&str, &str),
        observed: &Method,
        accepted_landlock: bool,
    ) -> bool {
        self.valid_for(host, accepted_landlock)
            && observed == &self.method
            && current.cache_verified
            && current.pinned
            && self.same_release(current)
    }

    fn same_release(&self, current: &Candidate) -> bool {
        self.version == current.version
            && self.commit == current.commit
            && self.target == current.target
            && self.signer == current.signer
            && self.manifest == current.manifest_sha256
            && self.source == current.source_manifest_sha256
            && self.server == current.server_sha256
    }

    fn valid_for(&self, (os, arch): (&str, &str), accepted_landlock: bool) -> bool {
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
            (os, &self.method, accepted_landlock),
            ("linux", Method::Namespace, false)
                | ("linux", Method::LandlockTcp | Method::LandlockTcpUdp, true)
                | ("macos", Method::MacSandbox, false)
        );
        let team = match os {
            "macos" => self.developer_team.as_deref().is_some_and(valid_team),
            _ => self.developer_team.is_none(),
        };
        team && exact_method
            && native
            && crate::release::stable_tag(&self.version)
            && crate::release::hex(&self.commit, 40)
            && [&self.signer, &self.manifest, &self.source, &self.server]
                .into_iter()
                .all(|pin| valid_key(pin.as_bytes()))
    }
}

#[cfg(test)]
impl Approved {
    #[cfg(all(
        feature = "gateway-http",
        any(
            target_arch = "aarch64",
            all(target_os = "linux", target_arch = "x86_64")
        )
    ))]
    pub(in crate::supervision) fn fixture_native(
        signer: String,
        manifest: String,
        source: String,
        server: String,
        commit: String,
    ) -> Self {
        let Some((target, method)) = strict_target((std::env::consts::OS, std::env::consts::ARCH))
        else {
            panic!("unsupported test platform")
        };
        Self {
            version: "v1.10.0".into(),
            commit,
            developer_team: cfg!(target_os = "macos").then(|| "A1B2C3D4E5".into()),
            target: target.into(),
            signer,
            manifest,
            source,
            server,
            method,
        }
    }

    pub(in crate::supervision) fn fixture_metal(
        signer: String,
        manifest: String,
        source: String,
        server: String,
        commit: String,
    ) -> Self {
        Self {
            version: "v1.10.0".into(),
            commit,
            developer_team: Some("A1B2C3D4E5".into()),
            target: "macos-arm64-metal".into(),
            signer,
            manifest,
            source,
            server,
            method: Method::MacSandbox,
        }
    }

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
fn owner_table_requires_one_exact_independent_release() {
    let linux = ("linux", "x86_64");
    let select = |pins: Vec<Approved>| {
        Approved::select(
            pins.into_iter(),
            linux,
            "v1.2.3",
            "linux-x64-cpu",
            &Method::Namespace,
            false,
        )
    };
    assert!(Approved::qualified().next().is_none());
    assert!(Approved::for_host("v1.2.3", "linux-x64-cpu", &Method::Namespace, false).is_err());
    assert!(select(vec![]).is_err());
    assert!(select(vec![Approved::fixture(), Approved::fixture()]).is_err());
    let mut other = Approved::fixture();
    other.version = "v1.2.4".into();
    assert!(
        select(vec![other, Approved::fixture()]).is_ok_and(|pin| pin.preflight(
            &fixture_candidate(),
            linux,
            false
        ))
    );
    for change in 0..9 {
        let mut bad = Approved::fixture();
        match change {
            0 => bad.version = "v1.2.4".into(),
            1 => bad.target = "linux-x64-cuda".into(),
            2 => bad.method = Method::LandlockTcp,
            3 => bad.signer = "G".repeat(64),
            4 => bad.manifest = "a".repeat(63),
            5 => bad.source = "b".repeat(65),
            6 => bad.server = "F".repeat(64),
            7 => bad.commit = "e".repeat(39),
            _ => bad.developer_team = Some("A1B2C3D4E5".into()),
        }
        assert!(select(vec![bad]).is_err());
    }
    let mut malformed = Approved::fixture();
    malformed.source.clear();
    assert!(select(vec![Approved::fixture(), malformed]).is_err());
}

#[cfg(feature = "gateway-http")]
#[test]
fn capability_report_requires_an_exact_unique_release_and_independent_grants() {
    use TextClient::{ClaudeCode, Codex};
    let pin = Approved::fixture;
    let linux = ("linux", "x86_64");
    let none = Capabilities::default();
    let all = Capabilities {
        chat: true,
        comparison: true,
        codex: true,
        claude_code: true,
    };
    let mut row = fixture_candidate();
    row.qualification = Qualification::Matched;
    row.capabilities = all;
    assert_eq!(capabilities(&row), none);
    let both = || [(Codex, pin()), (ClaudeCode, pin())].into_iter();
    let one = || std::iter::once(pin());
    let duplicate = || [pin(), pin()].into_iter();
    let changed = || Approved {
        manifest: "9".repeat(64),
        ..pin()
    };
    let full = |row: &Candidate, host, releases: Vec<Approved>| {
        capability_report(row, host, releases.into_iter(), one(), one(), both)
    };
    assert_eq!(full(&row, linux, vec![]), none);
    assert_eq!(full(&row, linux, vec![pin(), pin()]), none);
    assert_eq!(full(&row, linux, vec![changed()]), none);
    assert_eq!(full(&row, ("linux", "aarch64"), vec![pin()]), none);
    assert_eq!(full(&row, ("macos", "x86_64"), vec![pin()]), none);
    assert_eq!(
        capability_report(
            &row,
            linux,
            one(),
            Approved::chats(),
            Approved::comparisons(),
            Approved::clients,
        ),
        none
    );
    let partial = capability_report(&row, linux, one(), one(), duplicate(), || {
        [(Codex, changed()), (ClaudeCode, pin())].into_iter()
    });
    assert_eq!(
        partial,
        Capabilities {
            chat: true,
            claude_code: true,
            ..none
        }
    );
    let partial = capability_report(
        &row,
        linux,
        one(),
        std::iter::once(changed()),
        one(),
        || [(Codex, pin()), (ClaudeCode, pin()), (ClaudeCode, pin())].into_iter(),
    );
    assert_eq!(
        partial,
        Capabilities {
            comparison: true,
            codex: true,
            ..none
        }
    );
    // A release can be approved before the user has cached or selected it.
    row.qualification = Qualification::Unqualified;
    row.capabilities = none;
    row.cache_verified = false;
    row.local_space_sufficient = false;
    row.pinned = false;
    assert_eq!(full(&row, linux, vec![pin()]), all);
    assert!(!pin().preflight(&row, linux, false));
    row.server_sha256 = "f".repeat(64);
    assert_eq!(full(&row, linux, vec![pin()]), none);
}

#[test]
fn runtime_capabilities_are_required_and_default_to_no_grants() -> serde_json::Result<()> {
    let value = serde_json::to_value(fixture_candidate())?;
    assert_eq!(
        value.get("capabilities"),
        Some(&serde_json::json!({
            "chat":false, "comparison":false, "codex":false, "claude_code":false
        }))
    );
    let schema = serde_json::to_value(schemars::schema_for!(Candidate))?;
    let required = |path| {
        schema
            .pointer(path)
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert!(required("/required").contains("capabilities"));
    assert_eq!(
        required("/$defs/Capabilities/required"),
        ["chat", "comparison", "codex", "claude_code"].into()
    );
    Ok(())
}

#[cfg(feature = "gateway-http")]
#[test]
fn chat_requires_a_unique_independent_native_grant() -> io::Result<()> {
    let linux = ("linux", "x86_64");
    let pin = Approved::fixture;
    assert!(Approved::chats().next().is_none());
    assert!(Approved::for_chat("v1.2.3", "linux-x64-cpu", &Method::Namespace).is_err());
    let grant = |rows: Vec<Approved>| pin().require_capability(linux, rows.into_iter());
    let comparison = grant(vec![pin()])?;
    assert!(
        comparison
            .require_capability(linux, Approved::chats())
            .is_err()
    );
    assert!(grant(vec![pin(), pin()]).is_err());
    let mut different = pin();
    different.server = "7".repeat(64);
    assert!(grant(vec![different]).is_err());
    let limited = || Approved {
        method: Method::LandlockTcpUdp,
        ..pin()
    };
    assert!(
        limited()
            .require_capability(linux, std::iter::once(limited()))
            .is_err()
    );
    assert!(grant(vec![pin()]).is_ok_and(|p| p.preflight(&fixture_candidate(), linux, false)));
    Ok(())
}

#[cfg(feature = "gateway-http")]
#[test]
fn comparison_requires_independent_matching_strict_release() {
    let linux = ("linux", "x86_64");
    let pin = Approved::fixture;
    assert!(Approved::comparisons().next().is_none());
    assert!(Approved::for_comparison("v1.2.3", "linux-x64-cpu", &Method::Namespace).is_err());
    assert!(
        pin()
            .require_capability(linux, Approved::comparisons())
            .is_err()
    );
    assert!(
        pin()
            .require_capability(linux, [pin(), pin()].into_iter())
            .is_err()
    );
    let mut changed = pin();
    changed.manifest = "a".repeat(64);
    assert!(
        pin()
            .require_capability(linux, std::iter::once(changed))
            .is_err()
    );
    let gpu = || Approved {
        target: "linux-x64-cuda".into(),
        ..pin()
    };
    assert!(
        gpu()
            .require_capability(linux, std::iter::once(gpu()))
            .is_err()
    );
    assert!(
        pin()
            .require_capability(linux, std::iter::once(pin()))
            .is_ok_and(|p| p.preflight(&fixture_candidate(), linux, false))
    );
}

#[cfg(feature = "gateway-http")]
#[test]
fn client_requires_one_matching_native_release_for_that_protocol() {
    use TextClient::{ClaudeCode, Codex};
    let linux = ("linux", "x86_64");
    let pin = Approved::fixture;
    let approved = |client, rows: Vec<(TextClient, Approved)>| {
        pin().require_client(linux, client, rows.into_iter())
    };
    assert!(Approved::clients().next().is_none());
    for (client, other) in [(Codex, ClaudeCode), (ClaudeCode, Codex)] {
        assert!(
            Approved::for_client("v1.2.3", "linux-x64-cpu", &Method::Namespace, client).is_err()
        );
        assert!(approved(client, vec![]).is_err());
        assert!(approved(client, vec![(other, pin())]).is_err());
        assert!(approved(client, vec![(client, pin()), (client, pin())]).is_err());
        assert!(
            approved(client, vec![(other, pin()), (client, pin())])
                .is_ok_and(|release| release.preflight(&fixture_candidate(), linux, false))
        );
        for field in 0..5 {
            let mut changed = pin();
            match field {
                0 => changed.commit = "f".repeat(40),
                1 => changed.signer = "9".repeat(64),
                2 => changed.manifest = "9".repeat(64),
                3 => changed.source = "9".repeat(64),
                _ => changed.server = "9".repeat(64),
            }
            assert!(changed.valid_for(linux, false));
            assert!(approved(client, vec![(client, changed)]).is_err());
        }
    }
    let gpu = || Approved {
        target: "linux-x64-cuda".into(),
        ..pin()
    };
    assert!(gpu().valid_for(linux, false));
    assert!(
        gpu()
            .require_client(linux, Codex, std::iter::once((Codex, gpu())))
            .is_err()
    );
    let metal = || {
        Approved::fixture_metal(
            "1".repeat(64),
            "2".repeat(64),
            "3".repeat(64),
            "4".repeat(64),
            "e".repeat(40),
        )
    };
    let mut wrong_team = metal();
    wrong_team.developer_team = Some("Z9Y8X7W6V5".into());
    let mac = ("macos", "aarch64");
    assert!(wrong_team.valid_for(mac, false));
    assert!(
        metal()
            .require_client(mac, ClaudeCode, std::iter::once((ClaudeCode, wrong_team)))
            .is_err()
    );
    assert!(
        metal()
            .require_client(mac, ClaudeCode, std::iter::once((ClaudeCode, metal())))
            .is_ok()
    );
}

#[test]
fn owner_table_enforces_native_targets_and_explicit_limited_isolation() {
    let select = |pin: Approved, host, method: Method, accepted| {
        let (version, target) = (pin.version.clone(), pin.target.clone());
        Approved::select(
            std::iter::once(pin),
            host,
            &version,
            &target,
            &method,
            accepted,
        )
    };
    let metal = || {
        Approved::fixture_metal(
            "1".repeat(64),
            "2".repeat(64),
            "3".repeat(64),
            "4".repeat(64),
            "e".repeat(40),
        )
    };
    assert!(select(metal(), ("macos", "aarch64"), Method::MacSandbox, false).is_ok());
    assert!(select(metal(), ("macos", "x86_64"), Method::MacSandbox, false).is_err());
    assert!(select(metal(), ("macos", "aarch64"), Method::MacSandbox, true).is_err());
    let linux = ("linux", "x86_64");
    let mut unstable = Approved::fixture();
    unstable.version = "v1.2.3-rc1".into();
    assert!(select(unstable, linux, Method::Namespace, false).is_err());
    let limited = || Approved {
        method: Method::LandlockTcpUdp,
        ..Approved::fixture()
    };
    assert!(select(limited(), linux, Method::LandlockTcpUdp, false).is_err());
    assert!(select(limited(), linux, Method::LandlockTcpUdp, true).is_ok());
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
        qualification: Qualification::Unqualified,
        capabilities: crate::release::Capabilities::default(),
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

#[test]
fn qualification_is_independent_of_readiness_and_history() {
    use Qualification::*;
    let linux = ("linux", "x86_64");
    let mut row = fixture_candidate();
    let review =
        |current: &Candidate| classify(current, linux, std::iter::once(Approved::fixture()));
    assert_eq!(qualification(&row), Unqualified);
    assert_eq!(review(&row), Matched);
    assert_eq!(
        classify(
            &row,
            linux,
            [Approved::fixture(), Approved::fixture()].into_iter()
        ),
        Unqualified
    );
    assert_eq!(
        classify(
            &row,
            ("macos", "x86_64"),
            std::iter::once(Approved::fixture())
        ),
        Unqualified
    );
    row.generated_text = true;
    row.cache_verified = false;
    row.pinned = false;
    row.local_space_sufficient = false;
    assert_eq!(review(&row), Matched);
    assert!(!Approved::fixture().preflight(&row, linux, false));
    for field in 0..5 {
        let mut changed = row.clone();
        changed.qualification = Matched;
        match field {
            0 => changed.signer = "9".repeat(64),
            1 => changed.manifest_sha256 = "9".repeat(64),
            2 => changed.source_manifest_sha256 = "9".repeat(64),
            3 => changed.server_sha256 = "9".repeat(64),
            _ => changed.commit = "9".repeat(40),
        }
        assert_eq!(review(&changed), Mismatch);
        assert!(!Approved::fixture().same_release(&changed));
    }
    row.version = "v1.2.4".into();
    assert_eq!(review(&row), Unqualified);
    row.version = "v1.2.3".into();
    row.target = "linux-x64-cuda".into();
    assert_eq!(review(&row), Unqualified);
}
