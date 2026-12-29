//! One client, one model and one port, fixed before the private workspace
//! exists. A diagnostic review has no public conversion to this capability.
use super::*;
use crate::gateway::TextClient;
use std::net::SocketAddrV4;

pub struct ReviewedClient {
    verified: ReviewedDiagnostic,
    profile: PathBuf,
    client: TextClient,
    port: u16,
}

pub struct ClientLaunch {
    launch: Launch,
    profile: PathBuf,
    client: TextClient,
    port: u16,
}

impl ReviewedClient {
    /// Require an independent protocol grant in addition to the release pins.
    /// Never use a successful diagnostic or the installed inventory as a grant.
    pub fn review(
        inputs: SelectedInputs,
        profile: &Path,
        version: &str,
        key: &str,
        client: TextClient,
        port: u16,
    ) -> io::Result<Self> {
        if cfg!(target_os = "linux") && sysinfo::System::distribution_id() != "ubuntu" {
            return Err(DENY.into());
        }
        let (target, method) =
            owner_release::strict_target((std::env::consts::OS, std::env::consts::ARCH))
                .ok_or(DENY)?;
        let release = Approved::for_client(version, target, &method, client)?;
        let verified =
            ReviewedDiagnostic::review_with(inputs, profile, version, key, target, release)?;
        Self::checked(verified, profile, client, port)
    }

    fn checked(
        verified: ReviewedDiagnostic,
        profile: &Path,
        client: TextClient,
        port: u16,
    ) -> io::Result<Self> {
        if port == 0
            || !profile.is_absolute()
            || profile.canonicalize()?.as_os_str() != profile.as_os_str()
        {
            return Err(DENY.into());
        }
        Ok(Self {
            verified,
            profile: profile.to_owned(),
            client,
            port,
        })
    }

    pub fn candidate(&self) -> &crate::release::Candidate {
        self.verified.candidate()
    }

    pub fn verify(&self) -> io::Result<()> {
        self.verified.verify()
    }

    /// Consume only after separate owner consent to this model, client and port.
    pub fn bind(self, session: &Path) -> io::Result<ClientLaunch> {
        Ok(ClientLaunch {
            launch: self.verified.prepare(session, self.client.route())?,
            profile: self.profile,
            client: self.client,
            port: self.port,
        })
    }

    #[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
    pub(in crate::supervision) fn fixture(
        inputs: SelectedInputs,
        profile: &Path,
        version: &str,
        key: &str,
        client: TextClient,
        port: u16,
        release: Approved,
    ) -> io::Result<Self> {
        let verified = ReviewedDiagnostic::review_with(
            inputs,
            profile,
            version,
            key,
            "macos-arm64-metal",
            release,
        )?;
        Self::checked(verified, profile, client, port)
    }
}

impl ClientLaunch {
    #[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
    pub(in crate::supervision) fn into_launch(self) -> Launch {
        self.launch
    }

    /// Run on the dedicated watcher thread with only the standard descriptors.
    /// Notify the owner privately of the address and key file, never the key.
    /// The owner controls cancellation via the original pipe.
    pub fn run(
        self,
        watcher: Watcher,
        vault_path: &Path,
        notify: impl AsyncFnOnce(SocketAddrV4, PathBuf, [u8; 32]) -> io::Result<()>,
    ) -> io::Result<SessionEnd> {
        if tokio::runtime::Handle::try_current().is_ok()
            || !self.launch.application_offline
            || self.launch.routes.as_slice() != [self.client.route()]
        {
            return Err(DENY.into());
        }
        watcher.ensure_owner()?;
        let generation = self.launch.inputs.generation.clone();
        {
            let vault = generation.open_vault().map_err(|_| DENY)?;
            generation
                .verify_vault(&vault, vault_path)
                .map_err(|_| DENY)?;
        }
        let job = watcher.spawn(self.launch)?;
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async move {
                let job = job.wait_ready().await.map_err(|_| DENY)?;
                if !job.evidence.application_offline
                    || job.evidence.protection() != crate::isolation::Protection::Enforced
                    || job.scope.recording.is_none()
                    || job.scope.routes.as_slice() != [self.client.route()]
                {
                    return Err(DENY.into());
                }
                let vault = generation.open_vault().map_err(|_| DENY)?;
                let (session, file) =
                    Session::bind(job, self.port, &self.profile, vault_path, vault).await?;
                let session = session.for_client(self.client)?;
                session.announce_and_run(file, notify).await
            })
    }
}
