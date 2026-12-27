use serde::Serialize;

/// Error sent to the UI. `code` is stable and translated by the frontend;
/// `message` is the technical detail (English) for logs and tooltips.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: &'static str,
    pub message: String,
    /// Form field the error is about (`code: "invalid"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<&'static str>,
    /// Fingerprint the server presented (`hostKeyUnknown`, `hostKeyChanged`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_key: Option<String>,
}

impl CommandError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            field: None,
            host_key: None,
        }
    }

    pub fn invalid(field: &'static str, message: impl Into<String>) -> Self {
        Self {
            field: Some(field),
            ..Self::new("invalid", message)
        }
    }

    pub fn not_connected(server: &nem_core::ServerId) -> Self {
        Self::new("notConnected", format!("server {server} is not connected"))
    }

    pub fn busy(server: &nem_core::ServerId) -> Self {
        Self::new("busy", format!("already connecting to {server}"))
    }

    pub fn read_only(server: &nem_core::ServerId) -> Self {
        Self::new(
            "readOnly",
            format!("{server} is built in and cannot be changed"),
        )
    }
}

impl From<nem_storage::StorageError> for CommandError {
    fn from(e: nem_storage::StorageError) -> Self {
        let code = match e {
            nem_storage::StorageError::NotFound(_) => "serverNotFound",
            _ => "storage",
        };
        Self::new(code, e.to_string())
    }
}

impl From<nem_secrets::SecretError> for CommandError {
    fn from(e: nem_secrets::SecretError) -> Self {
        Self::new("keychain", e.to_string())
    }
}

impl From<nem_docker::DockerError> for CommandError {
    fn from(e: nem_docker::DockerError) -> Self {
        use nem_docker::DockerError as D;
        match &e {
            // The daemon's own message says which container and why.
            D::Api {
                status: 404,
                message,
            } => Self::new("dockerNotFound", message.clone()),
            D::Api {
                status: 409,
                message,
            } => Self::new("dockerConflict", message.clone()),
            D::Api {
                status: 403,
                message,
            } => Self::new("dockerForbidden", message.clone()),
            D::FileExists(_) => Self::new("fileExists", e.to_string()),
            D::NotVisible(_) => Self::new("fileNotVisible", e.to_string()),
            D::NoEventStore => Self::new("noEventStore", e.to_string()),
            // The registry's own words; the UI offers to log in.
            D::RegistryAuth(_) => Self::new("registryAuth", e.to_string()),
            D::Local(_) => Self::new("localFile", e.to_string()),
            _ => Self::new("docker", e.to_string()),
        }
    }
}

impl From<nem_docker::ComposeError> for CommandError {
    fn from(e: nem_docker::ComposeError) -> Self {
        use nem_docker::ComposeError as C;
        let code = match &e {
            C::Transport(_) => "ssh",
            C::Invalid(_) => "composeInvalid",
            C::Changed(_) => "composeChanged",
            C::NotEditable(_) => "composeNotEditable",
            C::Failed(_) => "composeFailed",
        };
        // Compose's own words, without our prefix: the UI shows them as is.
        let message = match e {
            C::Invalid(m) | C::Failed(m) => m,
            other => other.to_string(),
        };
        Self::new(code, message)
    }
}

impl From<nem_remote::RemoteError> for CommandError {
    fn from(e: nem_remote::RemoteError) -> Self {
        use nem_remote::RemoteError as R;
        use nem_ssh::SshError as S;
        let mut host_key = None;
        let code = match &e {
            R::Ssh(S::Unreachable { .. } | S::Timeout { .. }) => "sshUnreachable",
            R::Ssh(S::AuthFailed { .. }) => "sshAuth",
            R::Ssh(S::HostKeyChanged { got, .. }) => {
                host_key = Some(got.clone());
                "hostKeyChanged"
            }
            R::Ssh(S::HostKeyUnknown { fingerprint, .. }) => {
                host_key = Some(fingerprint.clone());
                "hostKeyUnknown"
            }
            R::Ssh(S::ForwardDenied(_)) => "forwardDenied",
            R::Ssh(S::ForwardTarget(_)) => "forwardTarget",
            R::Ssh(S::NotImplemented(_)) | R::NotImplemented(_) => "notImplemented",
            R::Ssh(_) => "ssh",
            R::Docker(_) | R::NoTransport { .. } => "dockerUnavailable",
        };
        Self {
            host_key,
            ..Self::new(code, e.to_string())
        }
    }
}
