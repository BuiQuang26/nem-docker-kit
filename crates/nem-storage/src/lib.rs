//! Local persistence for NEM Docker Kit.
//!
//! [`ProfileStore`] is the seam the app uses. [`MemoryProfileStore`] backs it
//! for now; a SQLite implementation (profiles, settings, audit log, with
//! migrations) replaces it in phase 1. Secrets never go here: see `nem-secrets`.

use std::sync::RwLock;

use nem_core::{ServerId, ServerProfile};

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

/// In-memory store, keeps insertion order.
#[derive(Debug, Default)]
pub struct MemoryProfileStore {
    profiles: RwLock<Vec<ServerProfile>>,
}

impl MemoryProfileStore {
    pub fn new(profiles: Vec<ServerProfile>) -> Self {
        Self {
            profiles: RwLock::new(profiles),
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
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nem_core::{AuthMethod, TransportPreference};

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
    fn crud() {
        let store = MemoryProfileStore::default();
        store.insert(profile("a")).unwrap();
        assert!(matches!(
            store.insert(profile("a")),
            Err(StorageError::Duplicate(_))
        ));

        let mut a = store.get(&ServerId::new("a")).unwrap();
        a.name = "renamed".into();
        store.update(a).unwrap();
        assert_eq!(store.list().unwrap()[0].name, "renamed");

        store.remove(&ServerId::new("a")).unwrap();
        assert!(store.list().unwrap().is_empty());
        assert!(matches!(
            store.remove(&ServerId::new("a")),
            Err(StorageError::NotFound(_))
        ));
    }
}
