use std::collections::HashMap;

use nem_core::{
    ActiveTransport, AuthMethod, ConnectionState, ServerId, ServerProfile, TransportPreference,
};
use nem_docker::mock::MockDocker;
use nem_storage::MemoryProfileStore;

/// Everything the commands need. Until the SSH layer exists, each connected
/// server is backed by a [`MockDocker`].
pub struct AppState {
    pub profiles: MemoryProfileStore,
    pub connections: HashMap<ServerId, ConnectionState>,
    pub hosts: HashMap<ServerId, MockDocker>,
}

impl AppState {
    pub fn connection(&self, id: &ServerId) -> ConnectionState {
        self.connections
            .get(id)
            .cloned()
            .unwrap_or(ConnectionState::Disconnected)
    }

    pub fn with_sample_data() -> Self {
        let profile = |id: &str, group: &str, host: &str, production: bool| ServerProfile {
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

        let profiles = vec![
            profile("prod-api-01", "Production", "10.0.1.12", true),
            profile("prod-db-01", "Production", "10.0.1.20", true),
            profile("prod-worker-02", "Production", "10.0.1.31", true),
            profile("staging-01", "Staging", "10.0.2.10", false),
            profile("nem-lab", "Lab", "192.168.1.50", false),
        ];

        let connected = |latency_ms| ConnectionState::Connected {
            latency_ms,
            transport: ActiveTransport::SocketForward,
        };
        let id = ServerId::new;
        let connections = HashMap::from([
            (id("prod-api-01"), connected(23)),
            (id("prod-db-01"), connected(25)),
            (
                id("prod-worker-02"),
                ConnectionState::Reconnecting { attempt: 2 },
            ),
            (id("staging-01"), connected(31)),
            (id("nem-lab"), ConnectionState::Disconnected),
        ]);

        let hosts = HashMap::from([
            (id("prod-api-01"), MockDocker::sample_api_host()),
            (id("prod-db-01"), MockDocker::sample_small_host("prod-db")),
            (id("staging-01"), MockDocker::sample_small_host("staging")),
        ]);

        Self {
            profiles: MemoryProfileStore::new(profiles),
            connections,
            hosts,
        }
    }
}
