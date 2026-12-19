use serde::Serialize;

/// Error sent to the UI. `code` is stable and translated by the frontend;
/// `message` is the technical detail (English) for logs and tooltips.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: &'static str,
    pub message: String,
}

impl CommandError {
    pub fn not_connected(server: &nem_core::ServerId) -> Self {
        Self {
            code: "notConnected",
            message: format!("server {server} is not connected"),
        }
    }
}

impl From<nem_storage::StorageError> for CommandError {
    fn from(e: nem_storage::StorageError) -> Self {
        let code = match e {
            nem_storage::StorageError::NotFound(_) => "serverNotFound",
            _ => "storage",
        };
        Self {
            code,
            message: e.to_string(),
        }
    }
}

impl From<nem_docker::DockerError> for CommandError {
    fn from(e: nem_docker::DockerError) -> Self {
        Self {
            code: "docker",
            message: e.to_string(),
        }
    }
}
