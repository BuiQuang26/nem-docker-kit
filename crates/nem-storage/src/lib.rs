//! Local persistence for NEM Docker Kit.
//!
//! [`ProfileStore`] and [`KnownHostStore`] are the seams the app uses.
//! [`SqliteStore`] backs them in the app; [`MemoryProfileStore`] in tests and
//! the demo. Secrets never go here: see `nem-secrets`.

mod sqlite;

use std::collections::{BTreeMap, HashMap};
use std::sync::RwLock;

pub use sqlite::SqliteStore;

use nem_core::{PortForward, ServerId, ServerProfile};

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("server {0} not found")]
    NotFound(ServerId),
    #[error("server {0} already exists")]
    Duplicate(ServerId),
    #[error("storage is unavailable: {0}")]
    Unavailable(String),
}

pub trait ProfileStore: Send + Sync {
    fn list(&self) -> Result<Vec<ServerProfile>, StorageError>;
    fn get(&self, id: &ServerId) -> Result<ServerProfile, StorageError>;
    fn insert(&self, profile: ServerProfile) -> Result<(), StorageError>;
    fn update(&self, profile: ServerProfile) -> Result<(), StorageError>;
    fn remove(&self, id: &ServerId) -> Result<(), StorageError>;
}

/// Host key fingerprints the user has trusted, per server.
pub trait KnownHostStore: Send + Sync {
    fn host_key(&self, id: &ServerId) -> Result<Option<String>, StorageError>;
    fn set_host_key(&self, id: &ServerId, fingerprint: &str) -> Result<(), StorageError>;
    fn forget_host_key(&self, id: &ServerId) -> Result<(), StorageError>;
}

/// Registries each server's pulls log in to, with the user name. Passwords
/// never go here.
pub trait RegistryLoginStore: Send + Sync {
    /// Registry → user name.
    fn registry_logins(&self, id: &ServerId) -> Result<BTreeMap<String, String>, StorageError>;
    fn set_registry_login(
        &self,
        id: &ServerId,
        registry: &str,
        username: &str,
    ) -> Result<(), StorageError>;
    fn remove_registry_login(&self, id: &ServerId, registry: &str) -> Result<(), StorageError>;
}

/// Port forwards of all servers, by id.
pub trait ForwardStore: Send + Sync {
    fn forwards(&self) -> Result<Vec<PortForward>, StorageError>;
    /// Adds it, or replaces the one with the same id.
    fn put_forward(&self, forward: &PortForward) -> Result<(), StorageError>;
    fn remove_forward(&self, id: u32) -> Result<(), StorageError>;
}

/// In-memory store, keeps insertion order.
#[derive(Debug, Default)]
pub struct MemoryProfileStore {
    profiles: RwLock<Vec<ServerProfile>>,
    known_hosts: RwLock<HashMap<ServerId, String>>,
    registry_logins: RwLock<HashMap<ServerId, BTreeMap<String, String>>>,
    forwards: RwLock<BTreeMap<u32, PortForward>>,
}

impl MemoryProfileStore {
    pub fn new(profiles: Vec<ServerProfile>) -> Self {
        Self {
            profiles: RwLock::new(profiles),
            known_hosts: RwLock::default(),
            registry_logins: RwLock::default(),
            forwards: RwLock::default(),
        }
    }

    fn lock_err<T>(_: T) -> StorageError {
        StorageError::Unavailable("lock poisoned".into())
    }
}

impl ProfileStore for MemoryProfileStore {
    fn list(&self) -> Result<Vec<ServerProfile>, StorageError> {
        Ok(self.profiles.read().map_err(Self::lock_err)?.clone())
    }

    fn get(&self, id: &ServerId) -> Result<ServerProfile, StorageError> {
        self.profiles
            .read()
            .map_err(Self::lock_err)?
            .iter()
            .find(|p| &p.id == id)
            .cloned()
            .ok_or_else(|| StorageError::NotFound(id.clone()))
    }

    fn insert(&self, profile: ServerProfile) -> Result<(), StorageError> {
        let mut all = self.profiles.write().map_err(Self::lock_err)?;
        if all.iter().any(|p| p.id == profile.id) {
            return Err(StorageError::Duplicate(profile.id));
        }
        all.push(profile);
        Ok(())
    }

    fn update(&self, profile: ServerProfile) -> Result<(), StorageError> {
        let mut all = self.profiles.write().map_err(Self::lock_err)?;
        let slot = all
            .iter_mut()
            .find(|p| p.id == profile.id)
            .ok_or_else(|| StorageError::NotFound(profile.id.clone()))?;
        *slot = profile;
        Ok(())
    }

    fn remove(&self, id: &ServerId) -> Result<(), StorageError> {
        let mut all = self.profiles.write().map_err(Self::lock_err)?;
        let before = all.len();
        all.retain(|p| &p.id != id);
        if all.len() == before {
            return Err(StorageError::NotFound(id.clone()));
        }
        self.known_hosts.write().map_err(Self::lock_err)?.remove(id);
        Ok(())
    }
}

impl KnownHostStore for MemoryProfileStore {
    fn host_key(&self, id: &ServerId) -> Result<Option<String>, StorageError> {
        Ok(self
            .known_hosts
            .read()
            .map_err(Self::lock_err)?
            .get(id)
            .cloned())
    }

    fn set_host_key(&self, id: &ServerId, fingerprint: &str) -> Result<(), StorageError> {
        self.known_hosts
            .write()
            .map_err(Self::lock_err)?
            .insert(id.clone(), fingerprint.to_owned());
        Ok(())
    }

    fn forget_host_key(&self, id: &ServerId) -> Result<(), StorageError> {
        self.known_hosts.write().map_err(Self::lock_err)?.remove(id);
        Ok(())
    }
}

impl RegistryLoginStore for MemoryProfileStore {
    fn registry_logins(&self, id: &ServerId) -> Result<BTreeMap<String, String>, StorageError> {
        let all = self.registry_logins.read().map_err(Self::lock_err)?;
        Ok(all.get(id).cloned().unwrap_or_default())
    }

    fn set_registry_login(
        &self,
        id: &ServerId,
        registry: &str,
        username: &str,
    ) -> Result<(), StorageError> {
        self.registry_logins
            .write()
            .map_err(Self::lock_err)?
            .entry(id.clone())
            .or_default()
            .insert(registry.to_owned(), username.to_owned());
        Ok(())
    }

    fn remove_registry_login(&self, id: &ServerId, registry: &str) -> Result<(), StorageError> {
        let mut all = self.registry_logins.write().map_err(Self::lock_err)?;
        if let Some(mine) = all.get_mut(id) {
            mine.remove(registry);
        }
        Ok(())
    }
}

impl ForwardStore for MemoryProfileStore {
    fn forwards(&self) -> Result<Vec<PortForward>, StorageError> {
        let all = self.forwards.read().map_err(Self::lock_err)?;
        Ok(all.values().cloned().collect())
    }

    fn put_forward(&self, forward: &PortForward) -> Result<(), StorageError> {
        self.forwards
            .write()
            .map_err(Self::lock_err)?
            .insert(forward.id, forward.clone());
        Ok(())
    }

    fn remove_forward(&self, id: u32) -> Result<(), StorageError> {
        self.forwards.write().map_err(Self::lock_err)?.remove(&id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nem_core::{AuthMethod, ForwardTarget, TransportPreference};

    fn profile(id: &str) -> ServerProfile {
        ServerProfile {
            id: ServerId::new(id),
            name: id.into(),
            group: "Lab".into(),
            host: "10.0.0.1".into(),
            port: 22,
            user: "deploy".into(),
            auth: AuthMethod::Agent { fingerprint: None },
            proxy_jump: None,
            transport: TransportPreference::Auto,
            docker_socket: ServerProfile::DEFAULT_DOCKER_SOCKET.into(),
            production: false,
            allow_sudo: false,
        }
    }

    #[test]
    fn memory_store() {
        crud(&MemoryProfileStore::default());
    }

    #[test]
    fn sqlite_store() {
        crud(&SqliteStore::open_in_memory().unwrap());
    }

    #[test]
    fn sqlite_persists_across_reopen_and_keeps_order() {
        let dir = std::env::temp_dir().join(format!("nem-storage-test-{}", std::process::id()));
        let path = dir.join("nested/app.db");
        let _ = std::fs::remove_dir_all(&dir);
        {
            let store = SqliteStore::open(&path).unwrap();
            store.insert(profile("b")).unwrap();
            store.insert(profile("a")).unwrap();
            store
                .set_host_key(&ServerId::new("a"), "SHA256:abc")
                .unwrap();
        }
        let store = SqliteStore::open(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "database file must be owner-only (0600)");
        }
        let ids: Vec<_> = store.list().unwrap().into_iter().map(|p| p.id.0).collect();
        assert_eq!(ids, ["b", "a"]);
        assert_eq!(
            store.host_key(&ServerId::new("a")).unwrap().as_deref(),
            Some("SHA256:abc")
        );
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn crud<S: ProfileStore + KnownHostStore + RegistryLoginStore + ForwardStore>(store: &S) {
        let forward = |id, local_port| PortForward {
            id,
            server_id: ServerId::new("built-in"),
            local_port,
            target: ForwardTarget::Host {
                host: "127.0.0.1".into(),
                port: 5432,
            },
            enabled: true,
        };
        store.put_forward(&forward(2, 1000)).unwrap();
        store.put_forward(&forward(1, 1001)).unwrap();
        store.put_forward(&forward(2, 1002)).unwrap();
        assert_eq!(
            store.forwards().unwrap(),
            [forward(1, 1001), forward(2, 1002)]
        );
        store.remove_forward(1).unwrap();
        assert_eq!(store.forwards().unwrap(), [forward(2, 1002)]);

        let id = ServerId::new("built-in");
        store.set_registry_login(&id, "ghcr.io", "old").unwrap();
        store.set_registry_login(&id, "ghcr.io", "me").unwrap();
        store.set_registry_login(&id, "docker.io", "hub").unwrap();
        store.remove_registry_login(&id, "docker.io").unwrap();
        let logins = store.registry_logins(&id).unwrap();
        assert_eq!(logins, BTreeMap::from([("ghcr.io".into(), "me".into())]));
        assert!(
            store
                .registry_logins(&ServerId::new("a"))
                .unwrap()
                .is_empty()
        );

        store.insert(profile("a")).unwrap();
        assert!(matches!(
            store.insert(profile("a")),
            Err(StorageError::Duplicate(_))
        ));

        let mut a = store.get(&ServerId::new("a")).unwrap();
        a.name = "renamed".into();
        store.update(a).unwrap();
        assert_eq!(store.list().unwrap()[0].name, "renamed");

        let a = ServerId::new("a");
        assert_eq!(store.host_key(&a).unwrap(), None);
        store.set_host_key(&a, "SHA256:one").unwrap();
        store.set_host_key(&a, "SHA256:two").unwrap();
        assert_eq!(store.host_key(&a).unwrap().as_deref(), Some("SHA256:two"));

        store.remove(&a).unwrap();
        assert!(store.list().unwrap().is_empty());
        assert_eq!(
            store.host_key(&a).unwrap(),
            None,
            "host key removed with server"
        );
        assert!(matches!(
            store.remove(&ServerId::new("a")),
            Err(StorageError::NotFound(_))
        ));
    }
}
