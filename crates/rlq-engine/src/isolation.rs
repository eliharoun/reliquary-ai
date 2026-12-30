//! Evidence for one session only. A disconnected control is inconclusive.
use serde::{Deserialize, Serialize};
#[derive(schemars::JsonSchema, Serialize, Deserialize, PartialEq, Eq, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    Untested,
    Blocked,
    Reachable,
}
impl Coverage {
    pub fn observe(control: bool, restricted: Option<bool>) -> Self {
        match (control, restricted) {
            (_, Some(true)) => Self::Reachable,
            (true, Some(false)) => Self::Blocked,
            _ => Self::Untested,
        }
    }
}
#[derive(schemars::JsonSchema, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Protection {
    Missing,
    Partial,
    Enforced,
}
#[derive(schemars::JsonSchema, Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    None,
    LandlockTcp,
    LandlockTcpUdp,
    Namespace,
    MacSandbox,
}
#[derive(schemars::JsonSchema, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
// Only the private watcher channel consumes this type. Preserve the
// existing public schema for reports that serialize observations.
#[schemars(!deny_unknown_fields)]
pub struct Evidence {
    pub application_offline: bool,
    pub method: Method,
    pub private_ipc: bool,
    pub tcp4: Coverage,
    pub tcp6: Coverage,
    pub udp4: Coverage,
    pub udp6: Coverage,
    pub dns: Coverage,
    pub resolver_socket: Coverage,
    pub inherited: Coverage,
    pub unrelated_ipc: Coverage,
}
impl Evidence {
    /// Probe evidence before the server exists. This never claims private IPC.
    #[cfg(all(
        feature = "gateway-http",
        any(target_os = "linux", target_os = "macos")
    ))]
    pub(crate) fn offline_boundary(&self) -> bool {
        self.application_offline && self.boundary() == Protection::Enforced
    }
    /// Application mode alone says nothing about IPC or network access.
    pub fn untested(application_offline: bool) -> Self {
        Self {
            application_offline,
            method: Method::None,
            private_ipc: false,
            tcp4: Coverage::Untested,
            tcp6: Coverage::Untested,
            udp4: Coverage::Untested,
            udp6: Coverage::Untested,
            inherited: Coverage::Untested,
            dns: Coverage::Untested,
            resolver_socket: Coverage::Untested,
            unrelated_ipc: Coverage::Untested,
        }
    }
    pub fn protection(&self) -> Protection {
        if !self.private_ipc {
            return Protection::Missing;
        }
        self.boundary()
    }
    fn boundary(&self) -> Protection {
        let tests = [
            self.tcp4,
            self.tcp6,
            self.udp4,
            self.udp6,
            self.dns,
            self.inherited,
            self.unrelated_ipc,
        ];
        if self.method == Method::None || !tests.contains(&Coverage::Blocked) {
            return Protection::Missing;
        }
        if self.resolver_socket == Coverage::Blocked
            && !matches!(self.method, Method::LandlockTcp | Method::LandlockTcpUdp)
            && tests.iter().all(|t| *t == Coverage::Blocked)
        {
            Protection::Enforced
        } else {
            Protection::Partial
        }
    }
}
#[test]
fn f18_disconnected_is_not_isolated() {
    use Coverage::*;
    assert_eq!(Coverage::observe(false, Some(false)), Untested);
    let mut e = Evidence {
        application_offline: true,
        method: Method::None,
        private_ipc: true,
        tcp4: Blocked,
        tcp6: Blocked,
        udp4: Blocked,
        udp6: Blocked,
        dns: Untested,
        resolver_socket: Untested,
        inherited: Untested,
        unrelated_ipc: Untested,
    };
    assert_eq!(e.protection(), Protection::Missing);
    e.method = Method::MacSandbox;
    assert_eq!(e.protection(), Protection::Partial);
    e.inherited = Blocked;
    e.dns = Blocked;
    assert_eq!(e.protection(), Protection::Partial);
    e.unrelated_ipc = Reachable;
    assert_eq!(e.protection(), Protection::Partial);
    e.unrelated_ipc = Blocked;
    assert_eq!(e.protection(), Protection::Partial);
    e.resolver_socket = Blocked;
    e.dns = Untested;
    assert_eq!(e.protection(), Protection::Partial);
    e.dns = Blocked;
    assert_eq!(e.protection(), Protection::Enforced);
    e.method = Method::Namespace;
    e.resolver_socket = Untested;
    assert_eq!(e.protection(), Protection::Partial);
    e.resolver_socket = Reachable;
    assert_eq!(e.protection(), Protection::Partial);
    e.resolver_socket = Blocked;
    e.unrelated_ipc = Reachable;
    assert_eq!(e.protection(), Protection::Partial);
    e.unrelated_ipc = Blocked;
    assert_eq!(e.protection(), Protection::Enforced);
    e.method = Method::LandlockTcp;
    assert_eq!(e.protection(), Protection::Partial);
    e.method = Method::LandlockTcpUdp;
    assert_eq!(e.protection(), Protection::Partial);
    e.private_ipc = false;
    assert_eq!(e.protection(), Protection::Missing);
}

#[cfg(all(
    feature = "gateway-http",
    any(target_os = "linux", target_os = "macos")
))]
#[test]
fn offline_diagnostic_requires_all_probes_before_spawn_and_authenticated_ipc_after() {
    use Coverage::*;
    let mut evidence = Evidence {
        application_offline: true,
        method: Method::MacSandbox,
        private_ipc: false,
        tcp4: Blocked,
        tcp6: Blocked,
        udp4: Blocked,
        udp6: Blocked,
        inherited: Blocked,
        dns: Blocked,
        resolver_socket: Blocked,
        unrelated_ipc: Blocked,
    };
    assert!(evidence.offline_boundary());
    assert_eq!(evidence.protection(), Protection::Missing);
    evidence.private_ipc = true;
    assert_eq!(evidence.protection(), Protection::Enforced);
    evidence.application_offline = false;
    assert!(!evidence.offline_boundary());
    evidence.application_offline = true;
    evidence.method = Method::LandlockTcpUdp;
    assert!(!evidence.offline_boundary());
    evidence.method = Method::Namespace;
    assert!(evidence.offline_boundary());
    for bad in [Untested, Reachable] {
        evidence.resolver_socket = bad;
        assert!(!evidence.offline_boundary());
        evidence.resolver_socket = Blocked;
        evidence.udp6 = bad;
        assert!(!evidence.offline_boundary());
        evidence.udp6 = Blocked;
    }
}
