//! SQLite-backed store: one file in the app's data folder.
//!
//! Profiles are stored as JSON (the model still moves fast); columns are
//! added when something needs to be queried. Schema changes go through
//! [`MIGRATIONS`], tracked with `PRAGMA user_version`.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use nem_core::{PortForward, ServerId, ServerProfile};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{ForwardStore, KnownHostStore, ProfileStore, RegistryLoginStore, StorageError};

/// Index `i` upgrades the schema from version `i` to `i + 1`.
const MIGRATIONS: &[&str] = &[
    // 1: servers + trusted host keys
    "CREATE TABLE servers (
         id        TEXT PRIMARY KEY,
         position  INTEGER NOT NULL,
         profile   TEXT NOT NULL
     );
     CREATE TABLE known_hosts (
         server_id   TEXT PRIMARY KEY REFERENCES servers(id) ON DELETE CASCADE,
         fingerprint TEXT NOT NULL,
         added_at    INTEGER NOT NULL
     );",
    // 2: registry logins (passwords are in the keychain). No foreign key:
    // built-in servers are not in `servers`.
    "CREATE TABLE registry_logins (
         server_id TEXT NOT NULL,
         registry  TEXT NOT NULL,
         username  TEXT NOT NULL,
         PRIMARY KEY (server_id, registry)
     );",
    // 3: port forwards, as JSON like the profiles.
    "CREATE TABLE port_forwards (
         id      INTEGER PRIMARY KEY,
         forward TEXT NOT NULL
     );",
];

pub struct SqliteStore {
    conn: Mutex<Connection>,
}

impl SqliteStore {
    /// Open (or create) the database file and bring the schema up to date.
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        if let Some(dir) = path.parent() {
            let existed = dir.exists();
            std::fs::create_dir_all(dir).map_err(|e| unavailable(&e))?;
            if !existed {
                restrict_dir_permissions(dir);
            }
        }
        let conn = Connection::open(path).map_err(|e| unavailable(&e))?;
        restrict_file_permissions(path);
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| unavailable(&e))?;
        let store = Self::init(conn)?;
        restrict_sqlite_sidecars(path);
        Ok(store)
    }

    /// In-memory database, for tests.
    pub fn open_in_memory() -> Result<Self, StorageError> {
        Self::init(Connection::open_in_memory().map_err(|e| unavailable(&e))?)
    }

    fn init(mut conn: Connection) -> Result<Self, StorageError> {
        conn.pragma_update(None, "foreign_keys", true)
            .map_err(|e| unavailable(&e))?;
        migrate(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>, StorageError> {
        self.conn
            .lock()
            .map_err(|_| StorageError::Unavailable("lock poisoned".into()))
    }
}

fn migrate(conn: &mut Connection) -> Result<(), StorageError> {
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|e| unavailable(&e))?;
    let version = usize::try_from(version).unwrap_or(0);
    if version > MIGRATIONS.len() {
        return Err(StorageError::Unavailable(format!(
            "database schema v{version} is newer than this app (v{}); update the app",
            MIGRATIONS.len()
        )));
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
        let tx = conn.transaction().map_err(|e| unavailable(&e))?;
        tx.execute_batch(sql).map_err(|e| unavailable(&e))?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)
            .map_err(|e| unavailable(&e))?;
        tx.commit().map_err(|e| unavailable(&e))?;
        tracing::info!(version = i + 1, "storage schema migrated");
    }
    Ok(())
}

fn unavailable(e: &dyn std::fmt::Display) -> StorageError {
    StorageError::Unavailable(e.to_string())
}

/// Limit the database file (and its WAL/SHM sidecars) to owner-only read/write
/// on Unix so other local users cannot inspect server inventory or tamper with
/// trusted `known_hosts` fingerprints.
#[cfg(unix)]
fn restrict_file_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
        tracing::warn!(path = %path.display(), error = %e, "could not set 0600 on storage file");
    }
}

#[cfg(not(unix))]
fn restrict_file_permissions(_path: &Path) {}

#[cfg(unix)]
fn restrict_dir_permissions(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Err(e) = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)) {
        tracing::warn!(path = %dir.display(), error = %e, "could not set 0700 on storage dir");
    }
}

#[cfg(not(unix))]
fn restrict_dir_permissions(_dir: &Path) {}

fn restrict_sqlite_sidecars(path: &Path) {
    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    let wal_path = Path::new(&wal);
    if wal_path.exists() {
        restrict_file_permissions(wal_path);
    }
    let mut shm = path.as_os_str().to_os_string();
    shm.push("-shm");
    let shm_path = Path::new(&shm);
    if shm_path.exists() {
        restrict_file_permissions(shm_path);
    }
}

fn to_json(p: &ServerProfile) -> Result<String, StorageError> {
    serde_json::to_string(p).map_err(|e| unavailable(&e))
}

fn from_json(s: &str) -> Result<ServerProfile, StorageError> {
    serde_json::from_str(s).map_err(|e| StorageError::Unavailable(format!("corrupt profile: {e}")))
}

impl ProfileStore for SqliteStore {
    fn list(&self) -> Result<Vec<ServerProfile>, StorageError> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare("SELECT profile FROM servers ORDER BY position, rowid")
            .map_err(|e| unavailable(&e))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| unavailable(&e))?;
        rows.map(|r| from_json(&r.map_err(|e| unavailable(&e))?))
            .collect()
    }

    fn get(&self, id: &ServerId) -> Result<ServerProfile, StorageError> {
        let json: Option<String> = self
            .conn()?
            .query_row(
                "SELECT profile FROM servers WHERE id = ?1",
                [id.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| unavailable(&e))?;
        from_json(&json.ok_or_else(|| StorageError::NotFound(id.clone()))?)
    }

    fn insert(&self, profile: ServerProfile) -> Result<(), StorageError> {
        let conn = self.conn()?;
        let n = conn
            .execute(
                "INSERT INTO servers (id, position, profile)
                 VALUES (?1, (SELECT COALESCE(MAX(position) + 1, 0) FROM servers), ?2)
                 ON CONFLICT(id) DO NOTHING",
                params![profile.id.as_str(), to_json(&profile)?],
            )
            .map_err(|e| unavailable(&e))?;
        if n == 0 {
            return Err(StorageError::Duplicate(profile.id));
        }
        Ok(())
    }

    fn update(&self, profile: ServerProfile) -> Result<(), StorageError> {
        let n = self
            .conn()?
            .execute(
                "UPDATE servers SET profile = ?2 WHERE id = ?1",
                params![profile.id.as_str(), to_json(&profile)?],
            )
            .map_err(|e| unavailable(&e))?;
        if n == 0 {
            return Err(StorageError::NotFound(profile.id));
        }
        Ok(())
    }

    fn remove(&self, id: &ServerId) -> Result<(), StorageError> {
        // known_hosts rows go with it (ON DELETE CASCADE).
        let n = self
            .conn()?
            .execute("DELETE FROM servers WHERE id = ?1", [id.as_str()])
            .map_err(|e| unavailable(&e))?;
        if n == 0 {
            return Err(StorageError::NotFound(id.clone()));
        }
        Ok(())
    }
}

impl KnownHostStore for SqliteStore {
    fn host_key(&self, id: &ServerId) -> Result<Option<String>, StorageError> {
        self.conn()?
            .query_row(
                "SELECT fingerprint FROM known_hosts WHERE server_id = ?1",
                [id.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| unavailable(&e))
    }

    fn set_host_key(&self, id: &ServerId, fingerprint: &str) -> Result<(), StorageError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.conn()?
            .execute(
                "INSERT INTO known_hosts (server_id, fingerprint, added_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(server_id) DO UPDATE SET fingerprint = ?2, added_at = ?3",
                params![id.as_str(), fingerprint, now],
            )
            .map_err(|e| match e {
                rusqlite::Error::SqliteFailure(f, _)
                    if f.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    StorageError::NotFound(id.clone())
                }
                e => unavailable(&e),
            })?;
        Ok(())
    }

    fn forget_host_key(&self, id: &ServerId) -> Result<(), StorageError> {
        self.conn()?
            .execute(
                "DELETE FROM known_hosts WHERE server_id = ?1",
                [id.as_str()],
            )
            .map_err(|e| unavailable(&e))?;
        Ok(())
    }
}

impl RegistryLoginStore for SqliteStore {
    fn registry_logins(&self, id: &ServerId) -> Result<BTreeMap<String, String>, StorageError> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare("SELECT registry, username FROM registry_logins WHERE server_id = ?1")
            .map_err(|e| unavailable(&e))?;
        stmt.query_map([id.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))
            .and_then(Iterator::collect)
            .map_err(|e| unavailable(&e))
    }

    fn set_registry_login(
        &self,
        id: &ServerId,
        registry: &str,
        username: &str,
    ) -> Result<(), StorageError> {
        self.conn()?
            .execute(
                "INSERT INTO registry_logins (server_id, registry, username) VALUES (?1, ?2, ?3)
                 ON CONFLICT(server_id, registry) DO UPDATE SET username = ?3",
                params![id.as_str(), registry, username],
            )
            .map(drop)
            .map_err(|e| unavailable(&e))
    }

    fn remove_registry_login(&self, id: &ServerId, registry: &str) -> Result<(), StorageError> {
        self.conn()?
            .execute(
                "DELETE FROM registry_logins WHERE server_id = ?1 AND registry = ?2",
                params![id.as_str(), registry],
            )
            .map(drop)
            .map_err(|e| unavailable(&e))
    }
}

impl ForwardStore for SqliteStore {
    fn forwards(&self) -> Result<Vec<PortForward>, StorageError> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare("SELECT forward FROM port_forwards ORDER BY id")
            .map_err(|e| unavailable(&e))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| unavailable(&e))?;
        rows.map(|r| {
            serde_json::from_str(&r.map_err(|e| unavailable(&e))?)
                .map_err(|e| StorageError::Unavailable(format!("corrupt port forward: {e}")))
        })
        .collect()
    }

    fn put_forward(&self, forward: &PortForward) -> Result<(), StorageError> {
        let json = serde_json::to_string(forward).map_err(|e| unavailable(&e))?;
        self.conn()?
            .execute(
                "INSERT INTO port_forwards (id, forward) VALUES (?1, ?2)
                 ON CONFLICT(id) DO UPDATE SET forward = ?2",
                params![forward.id, json],
            )
            .map(drop)
            .map_err(|e| unavailable(&e))
    }

    fn remove_forward(&self, id: u32) -> Result<(), StorageError> {
        self.conn()?
            .execute("DELETE FROM port_forwards WHERE id = ?1", [id])
            .map(drop)
            .map_err(|e| unavailable(&e))
    }
}
