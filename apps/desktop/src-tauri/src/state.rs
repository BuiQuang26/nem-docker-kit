use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nem_core::{
    ActiveTransport, AuthMethod, ComposeAction, ComposeCheck, ComposeFile, ComposeProject,
    ComposeRun, ComposeSave, ComposeSaved, ConnectionState, ContainerAction, ContainerDetail,
    ContainerRun, ContainerState, ContainerStats, ContainerSummary, DirListing, DiskUsage,
    DockerEvent, EventStoreStatus, EventsPage, EventsQuery, FileContent, ForwardTarget, HostStats,
    ImageDetail, ImageSummary, ImagesRemoved, LogLine, LogsQuery, NetworkConnect, NetworkCreate,
    NetworkDetail, NetworkSummary, NetworksRemoved, PortForward, PullResult, RegistryLogin,
    RunResult, ServerId, ServerInfo, ServerProfile, TransportPreference, VolumeCreate,
    VolumeDetail, VolumeSummary, VolumeUsage, VolumesRemoved,
};
use nem_docker::mock::MockDocker;
use nem_docker::{ComposeApi, DockerApi, DockerError, RegistryAuth, Upload};
use nem_remote::{HostKeyPolicy, ProbeReport, RemoteHost};
use nem_secrets::{KeychainStore, MemorySecretStore, SecretKey, SecretStore, SecretString};
use nem_ssh::{HostKeyCheck, SshAuth, Tunnel};
use nem_storage::{ForwardStore, KnownHostStore, ProfileStore, RegistryLoginStore, SqliteStore};
use serde::Serialize;
use tokio::io::AsyncWrite;
use tokio::sync::{Mutex, RwLock};

use crate::error::CommandError;
use crate::form::{ServerInput, new_id};
use crate::forward::{Backends, ForwardView, Forwards};
use crate::reconnect::{self, Reconnects, Run, worth_retrying};
use crate::terminal::Terminals;
use crate::transfer::Transfers;

/// How often dropped SSH sessions are looked for.
const CHECK_INTERVAL: Duration = Duration::from_secs(1);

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

    pub async fn recent_events(
        &self,
        limit: usize,
        stored: bool,
    ) -> Result<Vec<DockerEvent>, DockerError> {
        match self {
            Self::Mock(m) => m.recent_events(limit, stored).await,
            Self::Remote(r) => r.recent_events(limit, stored).await,
        }
    }

    pub async fn list_events(&self, query: &EventsQuery) -> Result<EventsPage, DockerError> {
        match self {
            Self::Mock(m) => m.list_events(query).await,
            Self::Remote(r) => r.list_events(query).await,
        }
    }

    pub async fn event_store_status(&self) -> Result<EventStoreStatus, DockerError> {
        match self {
            Self::Mock(m) => m.event_store_status().await,
            Self::Remote(r) => r.event_store_status().await,
        }
    }

    pub async fn install_event_store(&self) -> Result<EventStoreStatus, DockerError> {
        match self {
            Self::Mock(m) => m.install_event_store().await,
            Self::Remote(r) => r.install_event_store().await,
        }
    }

    pub async fn remove_event_store(&self, delete_events: bool) -> Result<(), DockerError> {
        match self {
            Self::Mock(m) => m.remove_event_store(delete_events).await,
            Self::Remote(r) => r.remove_event_store(delete_events).await,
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

    pub async fn run_container(
        &self,
        spec: &ContainerRun,
        auth: Option<&RegistryAuth>,
    ) -> Result<RunResult, DockerError> {
        match self {
            Self::Mock(m) => m.run_container(spec, auth).await,
            Self::Remote(r) => r.run_container(spec, auth).await,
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

    pub async fn list_files(&self, id: &str, path: &str) -> Result<DirListing, DockerError> {
        match self {
            Self::Mock(m) => m.list_files(id, path).await,
            Self::Remote(r) => r.list_files(id, path).await,
        }
    }

    pub async fn read_file(&self, id: &str, path: &str) -> Result<FileContent, DockerError> {
        match self {
            Self::Mock(m) => m.read_file(id, path).await,
            Self::Remote(r) => r.read_file(id, path).await,
        }
    }

    pub async fn download_file(
        &self,
        id: &str,
        path: &str,
        directory: bool,
        out: &mut (dyn AsyncWrite + Unpin + Send),
    ) -> Result<(), DockerError> {
        match self {
            Self::Mock(m) => m.download_file(id, path, directory, out).await,
            Self::Remote(r) => r.download_file(id, path, directory, out).await,
        }
    }

    pub async fn upload_file(
        &self,
        id: &str,
        dir: &str,
        file: Upload<'_>,
    ) -> Result<(), DockerError> {
        match self {
            Self::Mock(m) => m.upload_file(id, dir, file).await,
            Self::Remote(r) => r.upload_file(id, dir, file).await,
        }
    }

    pub async fn inspect_image(&self, reference: &str) -> Result<ImageDetail, DockerError> {
        match self {
            Self::Mock(m) => m.inspect_image(reference).await,
            Self::Remote(r) => r.inspect_image(reference).await,
        }
    }

    pub async fn pull_image(
        &self,
        reference: &str,
        auth: Option<&RegistryAuth>,
    ) -> Result<PullResult, DockerError> {
        match self {
            Self::Mock(m) => m.pull_image(reference, auth).await,
            Self::Remote(r) => r.pull_image(reference, auth).await,
        }
    }

    pub async fn check_registry_login(&self, auth: &RegistryAuth) -> Result<(), DockerError> {
        match self {
            Self::Mock(m) => m.check_registry_login(auth).await,
            Self::Remote(r) => r.check_registry_login(auth).await,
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

    /// Has the server connect to `target` for a program on this computer.
    pub(crate) async fn open_tunnel(
        &self,
        target: &ForwardTarget,
        from: SocketAddr,
    ) -> Result<Tunnel, CommandError> {
        let Self::Remote(remote) = self else {
            return Err(CommandError::new(
                "forwardDemo",
                "demo servers have nothing to forward to",
            ));
        };
        let host = match target {
            ForwardTarget::Host { host, .. } => host.clone(),
            // Looked up every time: after a restart another container may
            // have the address.
            ForwardTarget::Container { name, .. } => {
                container_host(&remote.inspect_container(name).await?)?
            }
        };
        remote
            .session()
            .open_tunnel(&host, target.port(), from)
            .await
            .map_err(|e| nem_remote::RemoteError::from(e).into())
    }

    pub(crate) fn is_closed(&self) -> bool {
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

/// Where the server reaches a container's ports, published or not.
fn container_host(c: &ContainerDetail) -> Result<String, CommandError> {
    if c.state != ContainerState::Running {
        return Err(CommandError::new(
            "forwardContainer",
            format!("container {} is not running", c.name),
        ));
    }
    let ip = c
        .networks
        .iter()
        .find_map(|n| n.ip.clone().filter(|ip| !ip.is_empty()));
    match ip {
        Some(ip) => Ok(ip),
        None if c.networks.iter().any(|n| n.name == "host") => Ok("127.0.0.1".into()),
        None => Err(CommandError::new(
            "forwardContainer",
            format!("container {} has no address on a Docker network", c.name),
        )),
    }
}

/// Saved profiles, their trusted host keys, registry logins and port forwards.
pub trait Store: ProfileStore + KnownHostStore + RegistryLoginStore + ForwardStore {}
impl<T: ProfileStore + KnownHostStore + RegistryLoginStore + ForwardStore> Store for T {}

/// Which secrets are stored for a server (never the values).
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretStatus {
    pub password: bool,
    pub passphrase: bool,
    /// True when the active secret is persisted in the OS keychain (vs session RAM only).
    pub saved_in_keychain: bool,
    /// True when a real persistent OS keychain backend is available on this platform.
    pub keychain_available: bool,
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
    secrets: Arc<dyn SecretStore>,
    /// Secrets the user chose not to save: kept in memory (zeroized on drop) until the app quits.
    session_secrets: RwLock<HashMap<SecretKey, SecretString>>,
    /// User names of the registry logins not to save; passwords are in
    /// `session_secrets`. They win over saved ones.
    session_registries: RwLock<HashMap<ServerId, BTreeMap<String, String>>>,
    /// Servers that are not in the store (dev test host, demo): read-only.
    builtin: Vec<ServerProfile>,
    builtin_known_hosts: RwLock<HashMap<ServerId, String>>,
    sample_hosts: HashMap<ServerId, MockDocker>,

    connections: RwLock<HashMap<ServerId, ConnectionState>>,
    backends: Backends,
    /// Lock order: `connections`, then `backends`.
    reconnects: Reconnects,
    /// Open local ports. Taken before `connections`; held while a forward is
    /// changed, so that changes apply one at a time.
    forwards: Mutex<Forwards>,
    /// Last known container count per server, for the sidebar.
    container_counts: RwLock<HashMap<ServerId, u32>>,
    /// Open terminals (SSH and container shells), closed with their server's connection.
    pub terminals: Terminals,
    /// File copies between this computer and containers.
    pub transfers: Transfers,
}

impl AppState {
    /// The app's real state: SQLite in `data_dir`, secrets in the OS keychain.
    pub fn open(data_dir: &Path, options: Options) -> Result<Self, CommandError> {
        let store = SqliteStore::open(&data_dir.join("nem-docker-kit.db"))?;
        let secrets: Arc<dyn SecretStore> = match KeychainStore::new() {
            Some(k) => Arc::new(k),
            None => {
                tracing::warn!("no OS keychain on this platform: secrets kept in memory only");
                Arc::new(MemorySecretStore::default())
            }
        };
        Ok(Self::new(Box::new(store), secrets, options))
    }

    pub fn new(store: Box<dyn Store>, secrets: Arc<dyn SecretStore>, options: Options) -> Self {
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
            session_registries: RwLock::default(),
            builtin,
            builtin_known_hosts: RwLock::default(),
            sample_hosts,
            connections: RwLock::new(connections),
            backends: Arc::new(RwLock::new(backends)),
            reconnects: Reconnects::default(),
            forwards: Mutex::default(),
            container_counts: RwLock::new(counts),
            terminals: Terminals::default(),
            transfers: Transfers::default(),
        }
    }

    /// In-memory stores (simulates a persistent OS keychain by default).
    #[cfg(test)]
    pub fn for_tests(options: Options) -> Self {
        Self::new(
            Box::new(nem_storage::MemoryProfileStore::default()),
            Arc::new(MemorySecretStore::persistent_for_tests()),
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

    async fn keychain_get(&self, key: SecretKey) -> Result<Option<SecretString>, CommandError> {
        let store = self.secrets.clone();
        let res = tokio::task::spawn_blocking(move || store.get(&key))
            .await
            .map_err(|e| CommandError::new("keychain", e.to_string()))?;
        Ok(res?)
    }

    async fn keychain_set(&self, key: SecretKey, value: SecretString) -> Result<(), CommandError> {
        let store = self.secrets.clone();
        let res = tokio::task::spawn_blocking(move || store.set(&key, value.as_str()))
            .await
            .map_err(|e| CommandError::new("keychain", e.to_string()))?;
        Ok(res?)
    }

    async fn keychain_delete(&self, key: SecretKey) -> Result<(), CommandError> {
        let store = self.secrets.clone();
        let res = tokio::task::spawn_blocking(move || store.delete(&key))
            .await
            .map_err(|e| CommandError::new("keychain", e.to_string()))?;
        Ok(res?)
    }

    async fn secret(&self, key: &SecretKey) -> Result<Option<SecretString>, CommandError> {
        if let Some(v) = self.session_secrets.read().await.get(key) {
            return Ok(Some(v.clone()));
        }
        self.keychain_get(key.clone()).await
    }

    pub async fn secret_status(&self, id: Option<&ServerId>) -> Result<SecretStatus, CommandError> {
        let keychain_available = self.secrets.is_persistent();
        let Some(id) = id else {
            return Ok(SecretStatus {
                keychain_available,
                ..SecretStatus::default()
            });
        };
        let profile = self.profile(id)?;
        let active_key = match profile.auth {
            AuthMethod::Password => Some(SecretKey::SshPassword(id.clone())),
            AuthMethod::KeyFile { .. } => Some(SecretKey::KeyPassphrase(id.clone())),
            AuthMethod::Agent { .. } => None,
        };
        let Some(key) = active_key else {
            return Ok(SecretStatus {
                keychain_available,
                ..SecretStatus::default()
            });
        };

        let in_session = self.session_secrets.read().await.contains_key(&key);
        let in_keychain = if in_session {
            false
        } else {
            self.keychain_get(key.clone()).await?.is_some()
        };
        let has_secret = in_session || in_keychain;

        Ok(SecretStatus {
            password: matches!(profile.auth, AuthMethod::Password) && has_secret,
            passphrase: matches!(profile.auth, AuthMethod::KeyFile { .. }) && has_secret,
            saved_in_keychain: in_keychain && keychain_available,
            keychain_available,
        })
    }

    /// Credentials for `profile`: what was just typed, else the saved secret
    /// (when `allow_stored` is true and the profile has a saved id).
    async fn auth_for(
        &self,
        profile: &ServerProfile,
        typed: Option<SecretString>,
        allow_stored: bool,
    ) -> Result<SshAuth, CommandError> {
        // A new server (empty id) has nothing saved yet.
        let use_stored = allow_stored && !profile.id.as_str().is_empty();
        Ok(match &profile.auth {
            AuthMethod::Agent { fingerprint } => SshAuth::Agent {
                fingerprint: fingerprint.clone(),
            },
            AuthMethod::KeyFile { path } => {
                let passphrase = match typed {
                    Some(t) => Some(t),
                    None if use_stored => {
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
                    None if use_stored => {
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

    // ----- registry logins -----

    /// The registries `id`'s pulls log in to, by name.
    pub async fn registry_logins(&self, id: &ServerId) -> Result<Vec<RegistryLogin>, CommandError> {
        let login = |saved| {
            move |(registry, username): (String, String)| {
                (
                    registry.clone(),
                    RegistryLogin {
                        registry,
                        username,
                        saved,
                    },
                )
            }
        };
        let mut all: BTreeMap<_, _> = self
            .store
            .registry_logins(id)?
            .into_iter()
            .map(login(true))
            .collect();
        if let Some(session) = self.session_registries.read().await.get(id) {
            all.extend(session.clone().into_iter().map(login(false)));
        }
        Ok(all.into_values().collect())
    }

    /// The login for the registry of `reference`, if there is one.
    pub async fn registry_auth(
        &self,
        id: &ServerId,
        reference: &str,
    ) -> Result<Option<RegistryAuth>, CommandError> {
        let registry = nem_core::registry_of(reference);
        let logins = self.registry_logins(id).await?;
        let Some(login) = logins.into_iter().find(|l| l.registry == registry) else {
            return Ok(None);
        };
        let key = SecretKey::RegistryPassword(id.clone(), registry);
        // Removed from the keychain by hand: pull without, the registry says
        // whether that is enough.
        Ok(self.secret(&key).await?.map(|password| RegistryAuth {
            registry: login.registry,
            username: login.username,
            password,
        }))
    }

    /// Checks a login with the registry, through the server, then keeps it.
    pub async fn registry_login(
        &self,
        id: &ServerId,
        auth: RegistryAuth,
        save: bool,
    ) -> Result<RegistryLogin, CommandError> {
        self.profile(id)?;
        self.backend(id)
            .await?
            .check_registry_login(&auth)
            .await
            .map_err(|e| match e {
                DockerError::Api { message, .. } => {
                    CommandError::new("registryLoginFailed", message)
                }
                e => e.into(),
            })?;

        let RegistryAuth {
            registry,
            username,
            password,
        } = auth;
        let key = SecretKey::RegistryPassword(id.clone(), registry.clone());
        // Sample servers take any password: not worth a keychain entry.
        let saved = save && self.secrets.is_persistent() && !self.sample_hosts.contains_key(id);
        if saved {
            self.keychain_set(key.clone(), password).await?;
            self.store.set_registry_login(id, &registry, &username)?;
            self.forget_session_registry(id, &key, &registry).await;
        } else {
            self.keychain_delete(key.clone()).await?;
            self.store.remove_registry_login(id, &registry)?;
            self.session_secrets.write().await.insert(key, password);
            self.session_registries
                .write()
                .await
                .entry(id.clone())
                .or_default()
                .insert(registry.clone(), username.clone());
        }
        tracing::info!(server = %id, registry, saved, "registry login");
        Ok(RegistryLogin {
            registry,
            username,
            saved,
        })
    }

    pub async fn registry_logout(&self, id: &ServerId, registry: &str) -> Result<(), CommandError> {
        let key = SecretKey::RegistryPassword(id.clone(), registry.to_owned());
        self.keychain_delete(key.clone()).await?;
        self.store.remove_registry_login(id, registry)?;
        self.forget_session_registry(id, &key, registry).await;
        Ok(())
    }

    async fn forget_session_registry(&self, id: &ServerId, key: &SecretKey, registry: &str) {
        self.session_secrets.write().await.remove(key);
        if let Some(mine) = self.session_registries.write().await.get_mut(id) {
            mine.remove(registry);
        }
    }

    // ----- port forwards -----

    /// The forwards of all known servers.
    pub async fn port_forwards(&self) -> Result<Vec<ForwardView>, CommandError> {
        let known: Vec<_> = self.profiles()?.into_iter().map(|p| p.id).collect();
        let active = self.forwards.lock().await;
        Ok(self
            .store
            .forwards()?
            .into_iter()
            .filter(|f| known.contains(&f.server_id))
            .map(|f| active.view(f))
            .collect())
    }

    /// Adds a forward (`id: None`) or changes one, and opens its port if the
    /// server is connected.
    pub async fn save_port_forward(
        &self,
        id: Option<u32>,
        server: &ServerId,
        local_port: u16,
        target: ForwardTarget,
    ) -> Result<(), CommandError> {
        self.profile(server)?;
        if local_port == 0 {
            return Err(CommandError::invalid("localPort", "expected 1 to 65535"));
        }
        let target = target
            .normalized()
            .map_err(|field| CommandError::invalid(field, "not a valid target"))?;

        let mut active = self.forwards.lock().await;
        let all = self.store.forwards()?;
        let old = match id {
            Some(id) => Some(self.port_forward(id)?),
            None => None,
        };
        let forward = PortForward {
            id: id.unwrap_or_else(|| all.iter().map(|f| f.id).max().unwrap_or(0) + 1),
            server_id: server.clone(),
            local_port,
            target,
            // Saving one that is off to fix it leaves it off.
            enabled: old.as_ref().is_none_or(|f| f.enabled),
        };
        self.store.put_forward(&forward)?;
        active.stop(forward.id).await;
        self.apply_forwards(&mut active, server).await
    }

    pub async fn enable_port_forward(&self, id: u32, enabled: bool) -> Result<(), CommandError> {
        let mut active = self.forwards.lock().await;
        let mut forward = self.port_forward(id)?;
        forward.enabled = enabled;
        self.store.put_forward(&forward)?;
        // Also when turning on: another try at a port that was taken.
        active.stop(id).await;
        self.apply_forwards(&mut active, &forward.server_id).await
    }

    pub async fn delete_port_forward(&self, id: u32) -> Result<(), CommandError> {
        let mut active = self.forwards.lock().await;
        self.store.remove_forward(id)?;
        active.stop(id).await;
        Ok(())
    }

    fn port_forward(&self, id: u32) -> Result<PortForward, CommandError> {
        self.store
            .forwards()?
            .into_iter()
            .find(|f| f.id == id)
            .ok_or_else(|| CommandError::new("forwardNotFound", format!("no port forward {id}")))
    }

    /// Opens or closes a server's ports after its connection changed.
    async fn sync_forwards(&self, id: &ServerId) {
        let mut active = self.forwards.lock().await;
        if let Err(e) = self.apply_forwards(&mut active, id).await {
            tracing::warn!(server = %id, error = %e.message, "cannot read port forwards");
        }
    }

    async fn apply_forwards(
        &self,
        active: &mut Forwards,
        id: &ServerId,
    ) -> Result<(), CommandError> {
        match self.connection(id).await {
            ConnectionState::Connected { .. } => {
                for f in self.store.forwards()? {
                    if f.server_id == *id && f.enabled {
                        active.start(&f, &self.backends).await;
                    }
                }
            }
            // Open ports stay open: the server may be back in a moment.
            ConnectionState::Connecting | ConnectionState::Reconnecting { .. } => {}
            ConnectionState::Disconnected | ConnectionState::Failed { .. } => {
                active.stop_server(id).await;
            }
        }
        Ok(())
    }

    // ----- form -----

    /// "Test connection": run every step without keeping the connection.
    pub async fn probe(&self, input: &ServerInput) -> Result<ProbeReport, CommandError> {
        let profile = input.to_profile()?;
        let secret = typed_secret(input);
        if matches!(profile.auth, AuthMethod::Password)
            && secret.is_none()
            && (input.id.is_none() || input.clear_secret)
        {
            return Err(CommandError::invalid("secret", "password is required"));
        }
        let allow_stored = input.id.is_some() && !input.clear_secret;
        let auth = self.auth_for(&profile, secret, allow_stored).await?;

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
        let is_existing = old.is_some();
        if !is_existing {
            let taken = self.profiles()?;
            profile.id = new_id(&profile.name, |c| taken.iter().any(|p| p.id.as_str() == c));
        }
        let id = profile.id.clone();

        if matches!(profile.auth, AuthMethod::Password)
            && secret.is_none()
            && (!is_existing
                || input.clear_secret
                || self
                    .secret(&SecretKey::SshPassword(id.clone()))
                    .await?
                    .is_none())
        {
            return Err(CommandError::invalid("secret", "password is required"));
        }

        let secret_changed = secret.is_some() || input.clear_secret;

        // Write secrets BEFORE updating SQLite so a locked/denied OS keychain
        // never leaves a half-saved server profile behind.
        self.save_secrets(
            &profile,
            secret,
            input.save_secret,
            input.clear_secret,
            is_existing,
        )
        .await?;

        let store_res = match &old {
            Some(_) => self.store.update(profile.clone()),
            None => self.store.insert(profile.clone()),
        };
        if let Err(err) = store_res {
            // Roll back any newly created secret when inserting a new profile fails.
            if !is_existing {
                for key in [
                    SecretKey::SshPassword(id.clone()),
                    SecretKey::KeyPassphrase(id.clone()),
                ] {
                    let _ = self.keychain_delete(key.clone()).await;
                    self.session_secrets.write().await.remove(&key);
                }
            }
            return Err(err.into());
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

        // A changed connection setting or credential applies on the next connect.
        if old.is_some_and(|o| connection_changed(&o, &profile) || secret_changed) {
            self.disconnect(&id).await;
        }
        tracing::info!(server = %id, "server saved");
        Ok(profile)
    }

    async fn save_secrets(
        &self,
        profile: &ServerProfile,
        secret: Option<SecretString>,
        save_requested: bool,
        clear_secret: bool,
        is_existing: bool,
    ) -> Result<(), CommandError> {
        let save = save_requested && self.secrets.is_persistent();
        let id = &profile.id;
        let password = SecretKey::SshPassword(id.clone());
        let passphrase = SecretKey::KeyPassphrase(id.clone());
        let (keep, stale) = match profile.auth {
            AuthMethod::Password => (Some(password), vec![passphrase]),
            AuthMethod::KeyFile { .. } => (Some(passphrase), vec![password]),
            AuthMethod::Agent { .. } => (None, vec![password, passphrase]),
        };
        // Secrets of another auth method are no longer needed.
        for key in stale {
            self.keychain_delete(key.clone()).await?;
            self.session_secrets.write().await.remove(&key);
        }

        let Some(key) = keep else { return Ok(()) };

        // Explicit clear (e.g. switching to an unencrypted private key) or a
        // brand-new server with no secret typed (never inherit orphaned entries).
        if secret.is_none() && (clear_secret || !is_existing) {
            self.keychain_delete(key.clone()).await?;
            self.session_secrets.write().await.remove(&key);
            return Ok(());
        }

        match (secret, save) {
            (Some(value), true) => {
                self.keychain_set(key.clone(), value).await?;
                self.session_secrets.write().await.remove(&key);
            }
            (Some(value), false) => {
                self.keychain_delete(key.clone()).await?;
                self.session_secrets.write().await.insert(key, value);
            }
            // Nothing typed, saving off: move the saved one to the session.
            (None, false) => {
                if let Some(value) = self.keychain_get(key.clone()).await? {
                    self.keychain_delete(key.clone()).await?;
                    self.session_secrets.write().await.insert(key, value);
                }
            }
            // Nothing typed, saving on: promote session secret to keychain
            // only removing from RAM once keychain write succeeds.
            (None, true) => {
                let existing = self.session_secrets.read().await.get(&key).cloned();
                if let Some(value) = existing {
                    self.keychain_set(key.clone(), value).await?;
                    self.session_secrets.write().await.remove(&key);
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
        // Delete keychain entries BEFORE removing from SQLite so a locked
        // keychain cannot leave orphaned secrets behind.
        for key in [
            SecretKey::SshPassword(id.clone()),
            SecretKey::KeyPassphrase(id.clone()),
        ] {
            self.keychain_delete(key.clone()).await?;
            self.session_secrets.write().await.remove(&key);
        }
        for login in self.registry_logins(id).await? {
            self.registry_logout(id, &login.registry).await?;
        }
        for forward in self.store.forwards()? {
            if forward.server_id == *id {
                self.store.remove_forward(forward.id)?;
            }
        }
        self.store.remove(id)?;
        self.terminals.close_server(id);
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
    /// detected here and starts reconnecting.
    pub async fn backend(&self, id: &ServerId) -> Result<Arc<Backend>, CommandError> {
        let backend = self.backends.read().await.get(id).cloned();
        match backend {
            Some(b) if !b.is_closed() => Ok(b),
            Some(b) => {
                self.connection_lost(id, &b, "SSH session closed").await;
                Err(CommandError::not_connected(id))
            }
            None => Err(CommandError::not_connected(id)),
        }
    }

    pub async fn connect(&self, id: &ServerId) -> Result<(), CommandError> {
        let result = self.connect_now(id).await;
        self.sync_forwards(id).await;
        result
    }

    async fn connect_now(&self, id: &ServerId) -> Result<(), CommandError> {
        let profile = self.profile(id)?;
        // Set when this replaces automatic attempts ("Retry" on their screen).
        let resume = {
            let mut conns = self.connections.write().await;
            let attempt = match conns.get(id) {
                Some(ConnectionState::Connecting) => return Err(CommandError::busy(id)),
                Some(ConnectionState::Reconnecting { attempt }) => Some(*attempt),
                _ => None,
            };
            let was_running = self.reconnects.cancel(id);
            conns.insert(id.clone(), ConnectionState::Connecting);
            attempt.filter(|_| was_running)
        };

        // `connections` is not locked meanwhile: every screen reads it.
        match self.open_backend(&profile, &mut None).await {
            Ok((backend, state)) => {
                if let Ok(info) = backend.server_info().await {
                    self.set_container_count(id, info.containers_total).await;
                }
                self.drop_backend(id).await;
                // Both at once, or a drop in between would go unnoticed.
                let mut conns = self.connections.write().await;
                self.backends
                    .write()
                    .await
                    .insert(id.clone(), Arc::new(backend));
                conns.insert(id.clone(), state);
                Ok(())
            }
            Err(e) => {
                let mut conns = self.connections.write().await;
                match resume {
                    // One failed "Retry" must not end the automatic attempts.
                    Some(attempt) if worth_retrying(&e, 1) => {
                        // Unless the server was disconnected or deleted meanwhile.
                        if matches!(conns.get(id), Some(ConnectionState::Connecting)) {
                            self.start_reconnect(&mut conns, id, attempt + 1);
                        }
                    }
                    _ => {
                        conns.insert(
                            id.clone(),
                            ConnectionState::Failed {
                                message: e.message.clone(),
                            },
                        );
                    }
                }
                Err(e)
            }
        }
    }

    /// `auth` caches the credentials between attempts.
    async fn open_backend(
        &self,
        profile: &ServerProfile,
        auth: &mut Option<SshAuth>,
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

        let auth = match auth {
            Some(auth) => auth.clone(),
            None => auth
                .insert(self.auth_for(profile, None, true).await?)
                .clone(),
        };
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

    /// Drops a backend that stopped answering and starts reconnecting.
    /// Does nothing if `backend` was replaced or dropped already.
    pub async fn connection_lost(&self, id: &ServerId, backend: &Arc<Backend>, reason: &str) {
        {
            let mut conns = self.connections.write().await;
            let mut backends = self.backends.write().await;
            if !backends.get(id).is_some_and(|b| Arc::ptr_eq(b, backend)) {
                return;
            }
            backends.remove(id);
            // Not while the user is connecting it again by hand.
            if matches!(conns.get(id), Some(ConnectionState::Connected { .. })) {
                let attempt = self.reconnects.first_attempt(id);
                self.start_reconnect(&mut conns, id, attempt);
            }
        }
        tracing::warn!(server = %id, reason, "connection lost");
        self.terminals.close_server(id);
        backend.close().await;
    }

    fn start_reconnect(
        &self,
        conns: &mut HashMap<ServerId, ConnectionState>,
        id: &ServerId,
        attempt: u32,
    ) {
        conns.insert(id.clone(), ConnectionState::Reconnecting { attempt });
        self.reconnects.start(id, attempt);
    }

    /// Watches the connections for as long as the app runs: notices dropped
    /// ones, also of servers that are not on screen, and has each reconnected
    /// by a task of its own (`spawn` must run [`reconnect`](Self::reconnect)).
    pub async fn supervise(&self, spawn: impl Fn(Run)) {
        let Some(mut runs) = self.reconnects.take_runs() else {
            return;
        };
        let mut check = tokio::time::interval(CHECK_INTERVAL);
        check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                Some(run) = runs.recv() => spawn(run),
                _ = check.tick() => {
                    let closed: Vec<_> = self
                        .backends
                        .read()
                        .await
                        .iter()
                        .filter(|(_, b)| b.is_closed())
                        .map(|(id, b)| (id.clone(), b.clone()))
                        .collect();
                    for (id, backend) in closed {
                        self.connection_lost(&id, &backend, "SSH session closed").await;
                    }
                }
            }
        }
    }

    /// Tries to connect a dropped server again, waiting longer each time,
    /// until it works, cannot work, or the run is cancelled.
    pub async fn reconnect(&self, run: Run) {
        let id = run.server.clone();
        self.retry(run).await;
        self.sync_forwards(&id).await;
    }

    async fn retry(&self, mut run: Run) {
        let id = run.server.clone();
        // Read once: the keychain may ask the user on every read.
        let mut auth = None;
        let mut auth_failures = 0;
        loop {
            let attempt = run.attempt;
            let opened = tokio::select! {
                _ = &mut run.cancelled => return,
                opened = async {
                    tokio::time::sleep(reconnect::delay(attempt)).await;
                    let profile = self.profile(&id)?;
                    self.open_backend(&profile, &mut auth).await
                } => opened,
            };

            // Cancelling takes this lock too, so the check holds until the
            // result is in place.
            let mut conns = self.connections.write().await;
            if run.is_cancelled() {
                drop(conns);
                if let Ok((backend, _)) = opened {
                    backend.close().await;
                }
                return;
            }
            match opened {
                Ok((backend, state)) => {
                    self.backends
                        .write()
                        .await
                        .insert(id.clone(), Arc::new(backend));
                    conns.insert(id.clone(), state);
                    self.reconnects.recovered(&id, attempt);
                    tracing::info!(server = %id, attempt, "reconnected");
                    return;
                }
                Err(e) => {
                    auth_failures = if e.code == "sshAuth" {
                        auth_failures + 1
                    } else {
                        0
                    };
                    tracing::info!(server = %id, attempt, error = %e.message, "reconnect failed");
                    if !worth_retrying(&e, auth_failures) {
                        self.reconnects.cancel(&id);
                        conns.insert(id.clone(), ConnectionState::Failed { message: e.message });
                        return;
                    }
                    run.attempt += 1;
                    conns.insert(
                        id.clone(),
                        ConnectionState::Reconnecting {
                            attempt: run.attempt,
                        },
                    );
                }
            }
        }
    }

    /// Also stops automatic attempts to reconnect.
    pub async fn disconnect(&self, id: &ServerId) {
        {
            let mut conns = self.connections.write().await;
            self.reconnects.cancel(id);
            conns.insert(id.clone(), ConnectionState::Disconnected);
        }
        self.sync_forwards(id).await;
        self.drop_backend(id).await;
    }

    /// Ends a server's terminals, then its connection. The backend leaves the
    /// map first, so that no terminal opens on it meanwhile.
    async fn drop_backend(&self, id: &ServerId) {
        let old = self.backends.write().await.remove(id);
        self.terminals.close_server_and_wait(id).await;
        if let Some(old) = old {
            old.close().await;
        }
    }
}

/// The typed secret, if any. An empty field means "not typed".
fn typed_secret(input: &ServerInput) -> Option<SecretString> {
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

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    use super::*;
    use crate::forward::ForwardState;

    fn supervised(state: AppState) -> Arc<AppState> {
        let state = Arc::new(state);
        let s = state.clone();
        tokio::spawn(async move {
            s.supervise(|run| {
                let s = s.clone();
                tokio::spawn(async move { s.reconnect(run).await });
            })
            .await;
        });
        state
    }

    fn demo() -> Arc<AppState> {
        supervised(AppState::for_tests(Options {
            demo: true,
            dev_test_server: false,
        }))
    }

    async fn wait_for(state: &AppState, id: &ServerId, want: impl Fn(&ConnectionState) -> bool) {
        let reached = async {
            while !want(&state.connection(id).await) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        if tokio::time::timeout(Duration::from_secs(40), reached)
            .await
            .is_err()
        {
            panic!("stuck in {:?}", state.connection(id).await);
        }
    }

    fn connected(c: &ConnectionState) -> bool {
        matches!(c, ConnectionState::Connected { .. })
    }

    /// A saved key-file server at `port`, marked connected with a stand-in
    /// backend.
    async fn saved_server(state: &AppState, port: u16, key: &str) -> ServerId {
        let mut profile = demo_profiles().remove(0);
        profile.id = ServerId::new("saved");
        profile.host = "127.0.0.1".into();
        profile.port = port;
        profile.auth = AuthMethod::KeyFile { path: key.into() };
        let id = profile.id.clone();
        state.store.insert(profile).unwrap();
        state.backends.write().await.insert(
            id.clone(),
            Arc::new(Backend::Mock(MockDocker::sample_api_host())),
        );
        state
            .connections
            .write()
            .await
            .insert(id.clone(), demo_connected());
        id
    }

    #[test]
    fn delays_grow_up_to_a_limit() {
        let secs: Vec<_> = (1..=7).map(|n| reconnect::delay(n).as_secs()).collect();
        assert_eq!(secs, [1, 2, 4, 8, 16, 30, 30]);
        assert_eq!(reconnect::delay(u32::MAX).as_secs(), 30);
    }

    #[test]
    fn only_passing_failures_are_retried() {
        let e = |code| CommandError::new(code, "");
        assert!(worth_retrying(&e("sshUnreachable"), 0));
        assert!(worth_retrying(&e("dockerUnavailable"), 0));
        assert!(worth_retrying(&e("sshAuth"), 1));
        assert!(!worth_retrying(&e("sshAuth"), 2));
        for code in ["hostKeyChanged", "hostKeyUnknown", "passwordRequired"] {
            assert!(!worth_retrying(&e(code), 0), "{code}");
        }
    }

    #[tokio::test]
    async fn a_lost_connection_comes_back() {
        let state = demo();
        let id = ServerId::new("prod-api-01");
        let old = state.backend(&id).await.unwrap();
        state.connection_lost(&id, &old, "test").await;
        assert_eq!(
            state.connection(&id).await,
            ConnectionState::Reconnecting { attempt: 1 }
        );
        assert_eq!(state.backend(&id).await.err().unwrap().code, "notConnected");
        wait_for(&state, &id, connected).await;

        // A late report about the old connection leaves the new one alone.
        state.connection_lost(&id, &old, "late").await;
        assert!(connected(&state.connection(&id).await));

        // Dropping again right away keeps counting.
        let new = state.backend(&id).await.unwrap();
        state.connection_lost(&id, &new, "test").await;
        assert_eq!(
            state.connection(&id).await,
            ConnectionState::Reconnecting { attempt: 2 }
        );
    }

    #[tokio::test]
    async fn disconnecting_stops_the_attempts() {
        let state = demo();
        let id = ServerId::new("prod-api-01");
        let backend = state.backend(&id).await.unwrap();
        state.connection_lost(&id, &backend, "test").await;
        state.disconnect(&id).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(state.connection(&id).await, ConnectionState::Disconnected);
        assert!(state.backends.read().await.get(&id).is_none());
    }

    #[tokio::test]
    async fn unreachable_servers_are_retried_even_after_a_manual_retry() {
        let state = supervised(AppState::for_tests(Options::default()));
        let id = saved_server(&state, 1, "/nonexistent").await; // port 1: refused
        state.trust_host_key(&id, "SHA256:whatever").await.unwrap();
        let backend = state.backend(&id).await.unwrap();
        state.connection_lost(&id, &backend, "test").await;
        let retrying = |n| move |c: &ConnectionState| matches!(c, ConnectionState::Reconnecting { attempt } if *attempt >= n);
        wait_for(&state, &id, retrying(2)).await;
        let err = state.connect(&id).await.unwrap_err();
        assert_eq!(err.code, "sshUnreachable");
        wait_for(&state, &id, retrying(3)).await;
        state.delete(&id).await.unwrap();
        assert_eq!(state.connection(&id).await, ConnectionState::Disconnected);
    }

    /// Cuts and restores the network with a TCP proxy in front of the host.
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh)"]
    async fn reconnects_to_local_test_server_after_a_network_drop() {
        use tokio::sync::watch;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (up, link) = watch::channel(true);
        tokio::spawn(async move {
            loop {
                let (mut client, _) = listener.accept().await.unwrap();
                let mut link = link.clone();
                if !*link.borrow_and_update() {
                    continue; // hangs up at once
                }
                tokio::spawn(async move {
                    let mut server = TcpStream::connect("127.0.0.1:2222").await.unwrap();
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut client, &mut server) => {}
                        _ = link.changed() => {}
                    }
                });
            }
        });

        let state = supervised(AppState::for_tests(Options::default()));
        let key = dev_test_server_profile().expect("test server key").auth;
        let AuthMethod::KeyFile { path } = key else {
            unreachable!()
        };
        let id = saved_server(&state, port, &path).await;
        let fingerprint = state.connect(&id).await.unwrap_err().host_key.unwrap();
        state.trust_host_key(&id, &fingerprint).await.unwrap();
        state.connect(&id).await.unwrap();

        // Nothing calls the backend: the supervisor must notice by itself.
        up.send(false).unwrap();
        wait_for(
            &state,
            &id,
            |c| matches!(c, ConnectionState::Reconnecting { attempt } if *attempt >= 2),
        )
        .await;
        up.send(true).unwrap();
        wait_for(&state, &id, connected).await;
        let backend = state.backend(&id).await.unwrap();
        backend.list_containers(true).await.unwrap();

        // A changed host key ends the attempts.
        state.trust_host_key(&id, "SHA256:wrong").await.unwrap();
        up.send(false).unwrap();
        wait_for(&state, &id, |c| !connected(c)).await;
        up.send(true).unwrap();
        wait_for(&state, &id, |c| matches!(c, ConnectionState::Failed { .. })).await;
    }

    fn on_server(port: u16) -> ForwardTarget {
        ForwardTarget::Host {
            host: "127.0.0.1".into(),
            port,
        }
    }

    async fn free_port() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port()
    }

    async fn only_forward(state: &AppState) -> ForwardView {
        let mut all = state.port_forwards().await.unwrap();
        assert_eq!(all.len(), 1);
        all.remove(0)
    }

    /// Sends `request` to a local port and reads until the other side closes.
    async fn ask(port: u16, request: &[u8]) -> std::io::Result<Vec<u8>> {
        let mut s = TcpStream::connect(("127.0.0.1", port)).await?;
        s.write_all(request).await?;
        s.shutdown().await?;
        let mut out = Vec::new();
        s.read_to_end(&mut out).await?;
        Ok(out)
    }

    #[tokio::test]
    async fn forwards_follow_their_server() {
        let state = demo();
        let id = ServerId::new("prod-api-01");
        // On all addresses, which 127.0.0.1 alone does not clash with on macOS.
        let taken = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let port = taken.local_addr().unwrap().port();
        let save = |fw, port, target| state.save_port_forward(fw, &id, port, target);

        let err = save(None, 0, on_server(80)).await.unwrap_err();
        assert_eq!(err.field, Some("localPort"));
        let err = save(None, port, on_server(0)).await.unwrap_err();
        assert_eq!(err.field, Some("targetPort"));

        save(None, port, on_server(80)).await.unwrap();
        let f = only_forward(&state).await;
        assert_eq!(f.state, ForwardState::Failed);
        assert_eq!(f.error.unwrap().code, "portInUse");

        // Free again: turning it on once more tries again.
        drop(taken);
        let fw = f.forward.id;
        state.enable_port_forward(fw, true).await.unwrap();
        assert_eq!(only_forward(&state).await.state, ForwardState::Listening);
        assert!(ask(port, b"x").await.is_err());
        let error = only_forward(&state).await.error.unwrap();
        assert_eq!(error.code, "forwardDemo");

        // A new port replaces the old one.
        let port2 = free_port().await;
        save(Some(fw), port2, on_server(80)).await.unwrap();
        assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
        TcpStream::connect(("127.0.0.1", port2)).await.unwrap();

        // Kept through a drop, closed by disconnecting.
        let backend = state.backend(&id).await.unwrap();
        state.connection_lost(&id, &backend, "test").await;
        assert_eq!(only_forward(&state).await.state, ForwardState::Listening);
        state.disconnect(&id).await;
        assert_eq!(only_forward(&state).await.state, ForwardState::Waiting);
        assert!(TcpStream::connect(("127.0.0.1", port2)).await.is_err());

        state.connect(&id).await.unwrap();
        assert_eq!(only_forward(&state).await.state, ForwardState::Listening);
        state.enable_port_forward(fw, false).await.unwrap();
        assert_eq!(only_forward(&state).await.state, ForwardState::Off);
        state.delete_port_forward(fw).await.unwrap();
        assert!(state.port_forwards().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn deleting_a_server_deletes_its_forwards() {
        let state = AppState::for_tests(Options::default());
        let id = saved_server(&state, 1, "/nonexistent").await;
        let port = free_port().await;
        state
            .save_port_forward(None, &id, port, on_server(80))
            .await
            .unwrap();
        state.delete(&id).await.unwrap();
        assert!(state.store.forwards().unwrap().is_empty());
        assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs the local test host (dev/test-server/up.sh)"]
    async fn port_forwards_against_local_test_server() {
        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let id = ServerId::new(DEV_SERVER_ID);
        state.connect(&id).await.unwrap();
        let port = free_port().await;
        state
            .save_port_forward(None, &id, port, on_server(8080))
            .await
            .unwrap();
        let fw = only_forward(&state).await.forward.id;
        let to = |target| state.save_port_forward(Some(fw), &id, port, target);

        // A published port. The program half-closes first, the answer comes.
        let http = b"GET / HTTP/1.0\r\n\r\n";
        let page = ask(port, http).await.unwrap();
        assert!(page.starts_with(b"HTTP/1.1 200"));
        let many = (0..20).map(|_| tokio::spawn(ask(port, http)));
        for one in many.collect::<Vec<_>>() {
            assert_eq!(one.await.unwrap().unwrap().len(), page.len());
        }

        // A port the container does not publish.
        to(ForwardTarget::Container {
            name: "shop-api-cache-1".into(),
            port: 6379,
        })
        .await
        .unwrap();
        assert_eq!(ask(port, b"PING\r\n").await.unwrap(), b"+PONG\r\n");

        for (target, code) in [
            (on_server(1), "forwardTarget"),
            (
                ForwardTarget::Container {
                    name: "backup-nightly".into(),
                    port: 80,
                },
                "forwardContainer",
            ),
            (
                ForwardTarget::Container {
                    name: "nope".into(),
                    port: 80,
                },
                "dockerNotFound",
            ),
        ] {
            to(target).await.unwrap();
            assert!(ask(port, b"x").await.is_err());
            assert_eq!(only_forward(&state).await.error.unwrap().code, code);
        }

        // Large copies arrive whole, both ways.
        let backend = state.backend(&id).await.unwrap();
        let Backend::Remote(remote) = &*backend else {
            unreachable!()
        };
        let serve = |cmd: &'static str| async move {
            let cmd = format!("timeout 60 sh -c '{cmd}' >/dev/null 2>&1 & sleep 0.5");
            remote.session().exec(&cmd).await.unwrap();
        };
        to(on_server(19998)).await.unwrap();
        serve("nc -l -p 19998 -e cat").await;
        let sent: Vec<u8> = (0..20_000_000u32).map(|n| (n / 7) as u8).collect();
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let (mut r, mut w) = s.split();
        let mut back = Vec::new();
        let (read, wrote) = tokio::join!(r.read_to_end(&mut back), async {
            w.write_all(&sent).await?;
            w.shutdown().await
        });
        wrote.unwrap();
        read.unwrap();
        assert!(back == sent, "{} of {} bytes", back.len(), sent.len());

        // A program that stops reading is cut off; the session goes on.
        to(on_server(19999)).await.unwrap();
        serve("yes | nc -l -p 19999").await;
        let mut stuck = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let started = Instant::now();
        let mut slowest = Duration::ZERO;
        while only_forward(&state).await.error.is_none() {
            assert!(started.elapsed() < Duration::from_secs(30), "not cut");
            let asked = Instant::now();
            backend.server_info().await.unwrap();
            slowest = slowest.max(asked.elapsed());
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let f = only_forward(&state).await;
        assert_eq!(f.error.unwrap().code, "forwardStalled");
        assert!(slowest < Duration::from_secs(12), "{slowest:?}");
        println!(
            "cut after {:?}, slowest call {slowest:?}",
            started.elapsed()
        );
        assert!(stuck.read_to_end(&mut Vec::new()).await.is_err());
        backend.server_info().await.unwrap();

        // Turning it off ends open connections.
        to(on_server(8080)).await.unwrap();
        let mut open = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(only_forward(&state).await.connections, 1);
        state.enable_port_forward(fw, false).await.unwrap();
        let ended = tokio::time::timeout(Duration::from_secs(2), open.read(&mut [0; 8])).await;
        assert!(!matches!(ended.unwrap(), Ok(n) if n > 0));
        state.disconnect(&id).await;
    }
}
