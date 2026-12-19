use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use nem_core::{
    ActiveTransport, AuthMethod, ComposeAction, ComposeCheck, ComposeFile, ComposeProject,
    ComposeRun, ComposeSave, ComposeSaved, ConnectionState, ContainerAction, ContainerDetail,
    ContainerStats, ContainerSummary, DiskUsage, DockerEvent, EventsPage, EventsQuery, HostStats,
    ImageDetail, ImageSummary, ImagesRemoved, LogLine, LogsQuery, NetworkConnect, NetworkCreate,
    NetworkDetail, NetworkSummary, NetworksRemoved, PullResult, ServerId, ServerInfo,
    ServerProfile, TransportPreference, VolumeCreate, VolumeDetail, VolumeSummary, VolumeUsage,
    VolumesRemoved,
};
use nem_docker::mock::MockDocker;
use nem_docker::{ComposeApi, DockerApi, DockerError};
use nem_remote::{HostKeyPolicy, ProbeReport, RemoteHost};
use nem_secrets::{KeychainStore, MemorySecretStore, SecretKey, SecretStore};
use nem_ssh::{HostKeyCheck, SshAuth};
use nem_storage::{KnownHostStore, ProfileStore, SqliteStore};
use serde::Serialize;
use tokio::sync::RwLock;

use crate::error::CommandError;
use crate::form::{ServerInput, new_id};

/// What answers Docker calls for a connected server.
pub enum Backend {
    /// Sample data (demo servers).
    Mock(MockDocker),
    /// A real SSH connection.
    Remote(RemoteHost),
}

impl Backend {
    pub async fn server_info(&self) -> Result<ServerInfo, DockerError> {
        match self {
            Self::Mock(m) => m.server_info().await,
            Self::Remote(r) => r.server_info().await,
        }
    }

    pub async fn list_containers(&self, all: bool) -> Result<Vec<ContainerSummary>, DockerError> {
        match self {
            Self::Mock(m) => m.list_containers(all).await,
            Self::Remote(r) => r.list_containers(all).await,
        }
    }

    pub async fn list_images(&self) -> Result<Vec<ImageSummary>, DockerError> {
        match self {
            Self::Mock(m) => m.list_images().await,
            Self::Remote(r) => r.list_images().await,
        }
    }

    pub async fn disk_usage(&self) -> Result<DiskUsage, DockerError> {
        match self {
            Self::Mock(m) => m.disk_usage().await,
            Self::Remote(r) => r.disk_usage().await,
        }
    }

    pub async fn recent_events(&self, limit: usize) -> Result<Vec<DockerEvent>, DockerError> {
        match self {
            Self::Mock(m) => m.recent_events(limit).await,
            Self::Remote(r) => r.recent_events(limit).await,
        }
    }

    pub async fn list_events(&self, query: &EventsQuery) -> Result<EventsPage, DockerError> {
        match self {
            Self::Mock(m) => m.list_events(query).await,
            Self::Remote(r) => r.list_events(query).await,
        }
    }

    pub async fn container_action(
        &self,
        id: &str,
        action: ContainerAction,
    ) -> Result<(), DockerError> {
        match self {
            Self::Mock(m) => m.container_action(id, action).await,
            Self::Remote(r) => r.container_action(id, action).await,
        }
    }

    pub async fn remove_container(
        &self,
        id: &str,
        force: bool,
        volumes: bool,
    ) -> Result<(), DockerError> {
        match self {
            Self::Mock(m) => m.remove_container(id, force, volumes).await,
            Self::Remote(r) => r.remove_container(id, force, volumes).await,
        }
    }

    pub async fn inspect_container(&self, id: &str) -> Result<ContainerDetail, DockerError> {
        match self {
            Self::Mock(m) => m.inspect_container(id).await,
            Self::Remote(r) => r.inspect_container(id).await,
        }
    }

    pub async fn container_logs(
        &self,
        id: &str,
        query: &LogsQuery,
    ) -> Result<Vec<LogLine>, DockerError> {
        match self {
            Self::Mock(m) => m.container_logs(id, query).await,
            Self::Remote(r) => r.container_logs(id, query).await,
        }
    }

    pub async fn container_stats(&self, id: &str) -> Result<ContainerStats, DockerError> {
        match self {
            Self::Mock(m) => m.container_stats(id).await,
            Self::Remote(r) => r.container_stats(id).await,
        }
    }

    pub async fn inspect_image(&self, reference: &str) -> Result<ImageDetail, DockerError> {
        match self {
            Self::Mock(m) => m.inspect_image(reference).await,
            Self::Remote(r) => r.inspect_image(reference).await,
        }
    }

    pub async fn pull_image(&self, reference: &str) -> Result<PullResult, DockerError> {
        match self {
            Self::Mock(m) => m.pull_image(reference).await,
            Self::Remote(r) => r.pull_image(reference).await,
        }
    }

    pub async fn remove_image(
        &self,
        reference: &str,
        force: bool,
    ) -> Result<ImagesRemoved, DockerError> {
        match self {
            Self::Mock(m) => m.remove_image(reference, force).await,
            Self::Remote(r) => r.remove_image(reference, force).await,
        }
    }

    pub async fn prune_images(&self, all: bool) -> Result<ImagesRemoved, DockerError> {
        match self {
            Self::Mock(m) => m.prune_images(all).await,
            Self::Remote(r) => r.prune_images(all).await,
        }
    }

    pub async fn list_volumes(&self) -> Result<Vec<VolumeSummary>, DockerError> {
        match self {
            Self::Mock(m) => m.list_volumes().await,
            Self::Remote(r) => r.list_volumes().await,
        }
    }

    pub async fn volume_usage(&self) -> Result<Vec<VolumeUsage>, DockerError> {
        match self {
            Self::Mock(m) => m.volume_usage().await,
            Self::Remote(r) => r.volume_usage().await,
        }
    }

    pub async fn inspect_volume(&self, name: &str) -> Result<VolumeDetail, DockerError> {
        match self {
            Self::Mock(m) => m.inspect_volume(name).await,
            Self::Remote(r) => r.inspect_volume(name).await,
        }
    }

    pub async fn create_volume(&self, spec: &VolumeCreate) -> Result<VolumeDetail, DockerError> {
        match self {
            Self::Mock(m) => m.create_volume(spec).await,
            Self::Remote(r) => r.create_volume(spec).await,
        }
    }

    pub async fn remove_volume(&self, name: &str) -> Result<(), DockerError> {
        match self {
            Self::Mock(m) => m.remove_volume(name).await,
            Self::Remote(r) => r.remove_volume(name).await,
        }
    }

    pub async fn prune_volumes(&self, all: bool) -> Result<VolumesRemoved, DockerError> {
        match self {
            Self::Mock(m) => m.prune_volumes(all).await,
            Self::Remote(r) => r.prune_volumes(all).await,
        }
    }

    pub async fn list_networks(&self) -> Result<Vec<NetworkSummary>, DockerError> {
        match self {
            Self::Mock(m) => m.list_networks().await,
            Self::Remote(r) => r.list_networks().await,
        }
    }

    pub async fn inspect_network(&self, network: &str) -> Result<NetworkDetail, DockerError> {
        match self {
            Self::Mock(m) => m.inspect_network(network).await,
            Self::Remote(r) => r.inspect_network(network).await,
        }
    }

    pub async fn create_network(&self, spec: &NetworkCreate) -> Result<NetworkDetail, DockerError> {
        match self {
            Self::Mock(m) => m.create_network(spec).await,
            Self::Remote(r) => r.create_network(spec).await,
        }
    }

    pub async fn remove_network(&self, network: &str) -> Result<(), DockerError> {
        match self {
            Self::Mock(m) => m.remove_network(network).await,
            Self::Remote(r) => r.remove_network(network).await,
        }
    }

    pub async fn connect_network(
        &self,
        network: &str,
        spec: &NetworkConnect,
    ) -> Result<(), DockerError> {
        match self {
            Self::Mock(m) => m.connect_network(network, spec).await,
            Self::Remote(r) => r.connect_network(network, spec).await,
        }
    }

    pub async fn disconnect_network(
        &self,
        network: &str,
        container: &str,
        force: bool,
    ) -> Result<(), DockerError> {
        match self {
            Self::Mock(m) => m.disconnect_network(network, container, force).await,
            Self::Remote(r) => r.disconnect_network(network, container, force).await,
        }
    }

    pub async fn prune_networks(&self) -> Result<NetworksRemoved, DockerError> {
        match self {
            Self::Mock(m) => m.prune_networks().await,
            Self::Remote(r) => r.prune_networks().await,
        }
    }

    pub async fn compose_files(
        &self,
        project: &ComposeProject,
    ) -> Result<Vec<ComposeFile>, CommandError> {
        Ok(match self {
            Self::Mock(m) => m.compose_files(project).await,
            Self::Remote(r) => r.compose_files(project).await,
        }?)
    }

    pub async fn compose_check(
        &self,
        project: &ComposeProject,
        path: &str,
        content: &str,
    ) -> Result<ComposeCheck, CommandError> {
        Ok(match self {
            Self::Mock(m) => m.compose_check(project, path, content).await,
            Self::Remote(r) => r.compose_check(project, path, content).await,
        }?)
    }

    pub async fn compose_save(
        &self,
        project: &ComposeProject,
        save: &ComposeSave,
    ) -> Result<ComposeSaved, CommandError> {
        Ok(match self {
            Self::Mock(m) => m.compose_save(project, save).await,
            Self::Remote(r) => r.compose_save(project, save).await,
        }?)
    }

    pub async fn compose_run(
        &self,
        project: &ComposeProject,
        action: ComposeAction,
    ) -> Result<ComposeRun, CommandError> {
        Ok(match self {
            Self::Mock(m) => m.compose_run(project, action).await,
            Self::Remote(r) => r.compose_run(project, action).await,
        }?)
    }

    pub async fn host_stats(&self) -> Result<HostStats, CommandError> {
        match self {
            Self::Mock(m) => Ok(m.host_stats()),
            Self::Remote(r) => Ok(r.host_stats().await?),
        }
    }

    /// `Some(true)` when the host key matched the stored one, `Some(false)`
    /// when it was accepted unseen (dev host), `None` for sample data.
    pub fn host_key_verified(&self) -> Option<bool> {
        match self {
            Self::Mock(_) => None,
            Self::Remote(r) => Some(matches!(r.host_key_check(), HostKeyCheck::Trusted)),
        }
    }

    fn is_closed(&self) -> bool {
        match self {
            Self::Mock(_) => false,
            Self::Remote(r) => r.is_closed(),
        }
    }

    async fn close(&self) {
        if let Self::Remote(r) = self {
            r.disconnect().await;
        }
    }
}

/// Saved profiles and their trusted host keys.
pub trait Store: ProfileStore + KnownHostStore {}
impl<T: ProfileStore + KnownHostStore> Store for T {}

/// Which secrets are stored for a server (never the values).
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretStatus {
    pub password: bool,
    pub passphrase: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Demo servers backed by sample data (`NEM_DEMO=1`, debug builds).
    pub demo: bool,
    /// The local `dev/test-server` host, when its key exists (debug builds).
    pub dev_test_server: bool,
}

impl Options {
    pub fn from_env() -> Self {
        let debug = cfg!(debug_assertions);
        Self {
            demo: debug && std::env::var("NEM_DEMO").is_ok_and(|v| v == "1"),
            dev_test_server: debug,
        }
    }
}

pub struct AppState {
    store: Box<dyn Store>,
    secrets: Box<dyn SecretStore>,
    /// Secrets the user chose not to save: kept in memory until the app quits.
    session_secrets: RwLock<HashMap<SecretKey, String>>,
    /// Servers that are not in the store (dev test host, demo): read-only.
    builtin: Vec<ServerProfile>,
    builtin_known_hosts: RwLock<HashMap<ServerId, String>>,
    sample_hosts: HashMap<ServerId, MockDocker>,

    connections: RwLock<HashMap<ServerId, ConnectionState>>,
    backends: RwLock<HashMap<ServerId, Arc<Backend>>>,
    /// Last known container count per server, for the sidebar.
    container_counts: RwLock<HashMap<ServerId, u32>>,
}

impl AppState {
    /// The app's real state: SQLite in `data_dir`, secrets in the OS keychain.
    pub fn open(data_dir: &Path, options: Options) -> Result<Self, CommandError> {
        let store = SqliteStore::open(&data_dir.join("nem-docker-kit.db"))?;
        let secrets: Box<dyn SecretStore> = match KeychainStore::new() {
            Some(k) => Box::new(k),
            None => {
                tracing::warn!("no OS keychain on this platform: secrets kept in memory only");
                Box::new(MemorySecretStore::default())
            }
        };
        Ok(Self::new(Box::new(store), secrets, options))
    }

    pub fn new(store: Box<dyn Store>, secrets: Box<dyn SecretStore>, options: Options) -> Self {
        let mut builtin = Vec::new();
        if options.dev_test_server {
            builtin.extend(dev_test_server_profile());
        }

        let mut sample_hosts = HashMap::new();
        let mut connections = HashMap::new();
        let mut backends = HashMap::new();
        let mut counts = HashMap::new();
        if options.demo {
            builtin.extend(demo_profiles());
            let id = ServerId::new;
            sample_hosts = HashMap::from([
                (id("prod-api-01"), MockDocker::sample_api_host()),
                (id("prod-db-01"), MockDocker::sample_small_host("prod-db")),
                (id("staging-01"), MockDocker::sample_small_host("staging")),
            ]);
            // Demo servers with sample data start "connected".
            for (sid, mock) in &sample_hosts {
                connections.insert(sid.clone(), demo_connected());
                backends.insert(sid.clone(), Arc::new(Backend::Mock(mock.clone())));
                counts.insert(sid.clone(), mock.container_count());
            }
            connections.insert(
                id("prod-worker-02"),
                ConnectionState::Reconnecting { attempt: 2 },
            );
        }

        Self {
            store,
            secrets,
            session_secrets: RwLock::default(),
            builtin,
            builtin_known_hosts: RwLock::default(),
            sample_hosts,
            connections: RwLock::new(connections),
            backends: RwLock::new(backends),
            container_counts: RwLock::new(counts),
        }
    }

    /// In-memory stores.
    #[cfg(test)]
    pub fn for_tests(options: Options) -> Self {
        Self::new(
            Box::new(nem_storage::MemoryProfileStore::default()),
            Box::new(MemorySecretStore::default()),
            options,
        )
    }

    // ----- profiles -----

    /// Saved servers first, then the built-in ones.
    pub fn profiles(&self) -> Result<Vec<ServerProfile>, CommandError> {
        let mut all = self.store.list()?;
        all.extend(self.builtin.iter().cloned());
        Ok(all)
    }

    pub fn profile(&self, id: &ServerId) -> Result<ServerProfile, CommandError> {
        match self.builtin.iter().find(|p| &p.id == id) {
            Some(p) => Ok(p.clone()),
            None => Ok(self.store.get(id)?),
        }
    }

    pub fn is_builtin(&self, id: &ServerId) -> bool {
        self.builtin.iter().any(|p| &p.id == id)
    }

    async fn known_host(&self, id: &ServerId) -> Result<Option<String>, CommandError> {
        if self.is_builtin(id) {
            return Ok(self.builtin_known_hosts.read().await.get(id).cloned());
        }
        Ok(self.store.host_key(id)?)
    }

    pub async fn trust_host_key(
        &self,
        id: &ServerId,
        fingerprint: &str,
    ) -> Result<(), CommandError> {
        if !fingerprint.starts_with("SHA256:") {
            return Err(CommandError::invalid(
                "hostKey",
                "expected a SHA256 fingerprint",
            ));
        }
        if self.is_builtin(id) {
            self.builtin_known_hosts
                .write()
                .await
                .insert(id.clone(), fingerprint.to_owned());
            return Ok(());
        }
        Ok(self.store.set_host_key(id, fingerprint)?)
    }

    // ----- secrets -----

    async fn secret(&self, key: &SecretKey) -> Result<Option<String>, CommandError> {
        if let Some(v) = self.session_secrets.read().await.get(key) {
            return Ok(Some(v.clone()));
        }
        Ok(self.secrets.get(key)?)
    }

    pub async fn secret_status(&self, id: &ServerId) -> Result<SecretStatus, CommandError> {
        let profile = self.profile(id)?;
        Ok(match profile.auth {
            AuthMethod::Password => SecretStatus {
                password: self
                    .secret(&SecretKey::SshPassword(id.clone()))
                    .await?
                    .is_some(),
                passphrase: false,
            },
            AuthMethod::KeyFile { .. } => SecretStatus {
                password: false,
                passphrase: self
                    .secret(&SecretKey::KeyPassphrase(id.clone()))
                    .await?
                    .is_some(),
            },
            AuthMethod::Agent { .. } => SecretStatus::default(),
        })
    }

    /// Credentials for `profile`: what was just typed, else the saved secret.
    async fn auth_for(
        &self,
        profile: &ServerProfile,
        typed: Option<String>,
    ) -> Result<SshAuth, CommandError> {
        // A new server (empty id) has nothing saved yet.
        let has_id = !profile.id.as_str().is_empty();
        Ok(match &profile.auth {
            AuthMethod::Agent { fingerprint } => SshAuth::Agent {
                fingerprint: fingerprint.clone(),
            },
            AuthMethod::KeyFile { path } => {
                let passphrase = match typed {
                    Some(t) => Some(t),
                    None if has_id => {
                        self.secret(&SecretKey::KeyPassphrase(profile.id.clone()))
                            .await?
                    }
                    None => None,
                };
                SshAuth::KeyFile {
                    path: path.into(),
                    passphrase,
                }
            }
            AuthMethod::Password => {
                let password = match typed {
                    Some(t) => Some(t),
                    None if has_id => {
                        self.secret(&SecretKey::SshPassword(profile.id.clone()))
                            .await?
                    }
                    None => None,
                };
                SshAuth::Password(password.ok_or_else(|| {
                    CommandError::new("passwordRequired", "no password stored for this server")
                })?)
            }
        })
    }

    // ----- form -----

    /// "Test connection": run every step without keeping the connection.
    pub async fn probe(&self, input: &ServerInput) -> Result<ProbeReport, CommandError> {
        let profile = input.to_profile()?;
        let secret = typed_secret(input);
        if matches!(profile.auth, AuthMethod::Password) && secret.is_none() && input.id.is_none() {
            return Err(CommandError::invalid("secret", "password is required"));
        }
        let auth = self.auth_for(&profile, secret).await?;

        let trusted = match &input.trusted_host_key {
            Some(fp) => Some(fp.clone()),
            None => match &input.id {
                Some(id) if self.same_endpoint(id, &profile) => self.known_host(id).await?,
                _ => None,
            },
        };
        Ok(nem_remote::probe(&profile, auth, trusted).await)
    }

    /// The stored key only applies while host and port are unchanged.
    fn same_endpoint(&self, id: &ServerId, profile: &ServerProfile) -> bool {
        self.profile(id)
            .is_ok_and(|old| old.host == profile.host && old.port == profile.port)
    }

    /// Add or update a server from the form. Returns the saved profile.
    pub async fn save(&self, input: &ServerInput) -> Result<ServerProfile, CommandError> {
        let mut profile = input.to_profile()?;
        let secret = typed_secret(input);

        let old = match &input.id {
            Some(id) if self.is_builtin(id) => return Err(CommandError::read_only(id)),
            Some(id) => Some(self.store.get(id)?),
            None => None,
        };
        if old.is_none() {
            let taken = self.profiles()?;
            profile.id = new_id(&profile.name, |c| taken.iter().any(|p| p.id.as_str() == c));
        }
        let id = profile.id.clone();

        if matches!(profile.auth, AuthMethod::Password)
            && secret.is_none()
            && self
                .secret(&SecretKey::SshPassword(id.clone()))
                .await?
                .is_none()
        {
            return Err(CommandError::invalid("secret", "password is required"));
        }

        match &old {
            Some(_) => self.store.update(profile.clone())?,
            None => self.store.insert(profile.clone())?,
        }

        // Host key: the confirmed one, else drop a stale one when the
        // endpoint moved.
        match &input.trusted_host_key {
            Some(fp) => self.trust_host_key(&id, fp).await?,
            None => {
                if old
                    .as_ref()
                    .is_some_and(|o| o.host != profile.host || o.port != profile.port)
                {
                    self.store.forget_host_key(&id)?;
                }
            }
        }

        self.save_secrets(&profile, secret, input.save_secret)
            .await?;

        // A changed connection setting only applies on the next connect.
        if old.is_some_and(|o| connection_changed(&o, &profile)) {
            self.disconnect(&id).await;
        }
        tracing::info!(server = %id, "server saved");
        Ok(profile)
    }

    async fn save_secrets(
        &self,
        profile: &ServerProfile,
        secret: Option<String>,
        save: bool,
    ) -> Result<(), CommandError> {
        let id = &profile.id;
        let password = SecretKey::SshPassword(id.clone());
        let passphrase = SecretKey::KeyPassphrase(id.clone());
        let (keep, stale) = match profile.auth {
            AuthMethod::Password => (Some(password), vec![passphrase]),
            AuthMethod::KeyFile { .. } => (Some(passphrase), vec![password]),
            AuthMethod::Agent { .. } => (None, vec![password, passphrase]),
        };
        // Secrets of another auth method are no longer needed.
        for key in &stale {
            self.secrets.delete(key)?;
            self.session_secrets.write().await.remove(key);
        }

        let Some(key) = keep else { return Ok(()) };
        let mut session = self.session_secrets.write().await;
        match (secret, save) {
            (Some(value), true) => {
                self.secrets.set(&key, &value)?;
                session.remove(&key);
            }
            (Some(value), false) => {
                self.secrets.delete(&key)?;
                session.insert(key, value);
            }
            // Nothing typed, saving off: move the saved one to the session.
            (None, false) => {
                if let Some(value) = self.secrets.get(&key)? {
                    self.secrets.delete(&key)?;
                    session.insert(key, value);
                }
            }
            (None, true) => {
                if let Some(value) = session.remove(&key) {
                    self.secrets.set(&key, &value)?;
                }
            }
        }
        Ok(())
    }

    pub async fn delete(&self, id: &ServerId) -> Result<(), CommandError> {
        if self.is_builtin(id) {
            return Err(CommandError::read_only(id));
        }
        self.store.get(id)?;
        self.disconnect(id).await;
        self.store.remove(id)?;
        for key in [
            SecretKey::SshPassword(id.clone()),
            SecretKey::KeyPassphrase(id.clone()),
        ] {
            self.secrets.delete(&key)?;
            self.session_secrets.write().await.remove(&key);
        }
        self.connections.write().await.remove(id);
        self.container_counts.write().await.remove(id);
        tracing::info!(server = %id, "server deleted");
        Ok(())
    }

    // ----- connections -----

    pub async fn connection(&self, id: &ServerId) -> ConnectionState {
        self.connections
            .read()
            .await
            .get(id)
            .cloned()
            .unwrap_or(ConnectionState::Disconnected)
    }

    pub async fn container_count(&self, id: &ServerId) -> Option<u32> {
        self.container_counts.read().await.get(id).copied()
    }

    pub async fn set_container_count(&self, id: &ServerId, count: u32) {
        self.container_counts
            .write()
            .await
            .insert(id.clone(), count);
    }

    /// The live backend of a connected server. A dropped SSH session is
    /// detected here and the server marked as failed.
    pub async fn backend(&self, id: &ServerId) -> Result<Arc<Backend>, CommandError> {
        let backend = self.backends.read().await.get(id).cloned();
        match backend {
            Some(b) if !b.is_closed() => Ok(b),
            Some(_) => {
                self.backends.write().await.remove(id);
                self.connections.write().await.insert(
                    id.clone(),
                    ConnectionState::Failed {
                        message: "connection lost".into(),
                    },
                );
                Err(CommandError::not_connected(id))
            }
            None => Err(CommandError::not_connected(id)),
        }
    }

    pub async fn connect(&self, id: &ServerId) -> Result<(), CommandError> {
        let profile = self.profile(id)?;
        {
            let mut conns = self.connections.write().await;
            if matches!(conns.get(id), Some(ConnectionState::Connecting)) {
                return Err(CommandError::busy(id));
            }
            conns.insert(id.clone(), ConnectionState::Connecting);
        }

        let result = self.open_backend(&profile).await;
        let mut conns = self.connections.write().await;
        match result {
            Ok((backend, state)) => {
                if let Ok(info) = backend.server_info().await {
                    self.set_container_count(id, info.containers_total).await;
                }
                let old = self
                    .backends
                    .write()
                    .await
                    .insert(id.clone(), Arc::new(backend));
                if let Some(old) = old {
                    old.close().await;
                }
                conns.insert(id.clone(), state);
                Ok(())
            }
            Err(e) => {
                conns.insert(
                    id.clone(),
                    ConnectionState::Failed {
                        message: e.message.clone(),
                    },
                );
                Err(e)
            }
        }
    }

    async fn open_backend(
        &self,
        profile: &ServerProfile,
    ) -> Result<(Backend, ConnectionState), CommandError> {
        if let Some(mock) = self.sample_hosts.get(&profile.id) {
            return Ok((Backend::Mock(mock.clone()), demo_connected()));
        }
        if self.is_builtin(&profile.id) && profile.id.as_str() != DEV_SERVER_ID {
            return Err(CommandError::new(
                "sshUnreachable",
                format!("{} is a demo server with no real host", profile.name),
            ));
        }

        let auth = self.auth_for(profile, None).await?;
        let policy = match self.known_host(&profile.id).await? {
            Some(fp) => HostKeyPolicy::Expect(fp),
            // Saved servers must have a confirmed key; the dev host is
            // recreated (with a new key) all the time.
            None if self.is_builtin(&profile.id) => HostKeyPolicy::TrustOnFirstUse,
            None => HostKeyPolicy::RequireKnown,
        };
        let host = nem_remote::connect(profile, auth, policy).await?;

        if let HostKeyCheck::Unknown { fingerprint } = host.host_key_check() {
            tracing::warn!(server = %profile.id, %fingerprint, "trusting dev host key (TOFU)");
            self.builtin_known_hosts
                .write()
                .await
                .insert(profile.id.clone(), fingerprint.clone());
        }

        // One /_ping on the warm connection ≈ network round trip.
        let started = Instant::now();
        host.docker().ping().await.map_err(CommandError::from)?;
        let latency_ms = started.elapsed().as_millis().max(1) as u32;

        let state = ConnectionState::Connected {
            latency_ms,
            transport: host.transport(),
        };
        Ok((Backend::Remote(host), state))
    }

    /// Drops a backend that stopped answering and marks the server failed,
    /// so the UI falls back to its offline screen (reconnect, edit).
    pub async fn connection_lost(&self, id: &ServerId, message: String) {
        if let Some(b) = self.backends.write().await.remove(id) {
            b.close().await;
        }
        self.connections
            .write()
            .await
            .insert(id.clone(), ConnectionState::Failed { message });
    }

    pub async fn disconnect(&self, id: &ServerId) {
        if let Some(b) = self.backends.write().await.remove(id) {
            b.close().await;
        }
        self.connections
            .write()
            .await
            .insert(id.clone(), ConnectionState::Disconnected);
    }
}

/// The typed secret, if any. An empty field means "not typed".
fn typed_secret(input: &ServerInput) -> Option<String> {
    input.secret.clone().filter(|s| !s.is_empty())
}

fn connection_changed(a: &ServerProfile, b: &ServerProfile) -> bool {
    (
        &a.host,
        a.port,
        &a.user,
        &a.auth,
        &a.proxy_jump,
        a.transport,
        &a.docker_socket,
    ) != (
        &b.host,
        b.port,
        &b.user,
        &b.auth,
        &b.proxy_jump,
        b.transport,
        &b.docker_socket,
    )
}

fn demo_connected() -> ConnectionState {
    ConnectionState::Connected {
        latency_ms: 23,
        transport: ActiveTransport::SocketForward,
    }
}

fn demo_profiles() -> Vec<ServerProfile> {
    let sample = |id: &str, group: &str, host: &str, production: bool| ServerProfile {
        id: ServerId::new(id),
        name: id.to_owned(),
        group: group.to_owned(),
        host: host.to_owned(),
        port: 22,
        user: "deploy".to_owned(),
        auth: AuthMethod::Agent { fingerprint: None },
        proxy_jump: None,
        transport: TransportPreference::Auto,
        docker_socket: ServerProfile::DEFAULT_DOCKER_SOCKET.to_owned(),
        production,
        allow_sudo: false,
    };
    vec![
        sample("prod-api-01", "Production", "10.0.1.12", true),
        sample("prod-db-01", "Production", "10.0.1.20", true),
        sample("prod-worker-02", "Production", "10.0.1.31", true),
        sample("staging-01", "Staging", "10.0.2.10", false),
        sample("nem-lab", "Lab", "192.168.1.50", false),
    ]
}

pub const DEV_SERVER_ID: &str = "test-server";

/// The local test host from `dev/test-server`, once its key exists
/// (`./dev/test-server/up.sh` creates it).
fn dev_test_server_profile() -> Option<ServerProfile> {
    let key = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../dev/test-server/keys/id_ed25519")
        .canonicalize()
        .ok()?;
    Some(ServerProfile {
        id: ServerId::new(DEV_SERVER_ID),
        name: DEV_SERVER_ID.to_owned(),
        group: "Dev".to_owned(),
        host: "127.0.0.1".to_owned(),
        port: 2222,
        user: "deploy".to_owned(),
        auth: AuthMethod::KeyFile {
            path: key.to_string_lossy().into_owned(),
        },
        proxy_jump: None,
        transport: TransportPreference::Auto,
        docker_socket: ServerProfile::DEFAULT_DOCKER_SOCKET.to_owned(),
        production: false,
        allow_sudo: false,
    })
}
