use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use russh::client::{self, Handle};
use russh::keys::{HashAlg, PublicKeyOrCertificate};
use russh::{ChannelMsg, ChannelOpenFailure, ChannelStream, Disconnect};

use crate::{HostKeyCheck, HostKeyInfo, SshConfig, SshError, Tunnel, auth};

/// A bidirectional byte stream over one SSH channel (`AsyncRead + AsyncWrite`).
pub type SshStream = ChannelStream<client::Msg>;

/// Output of a one-shot remote command.
#[derive(Debug, Clone)]
pub struct ExecOutput {
    pub exit_status: Option<u32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl ExecOutput {
    pub fn success(&self) -> bool {
        self.exit_status == Some(0)
    }

    pub fn stdout_trimmed(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim().to_owned()
    }
}

/// Records the host key seen during the handshake and enforces the expected
/// fingerprint, if any.
struct Handler {
    expected: Option<String>,
    reject_unknown: bool,
    seen: Arc<Mutex<Option<HostKeyInfo>>>,
}

impl client::Handler for Handler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let info = match server_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => HostKeyInfo {
                algorithm: key.algorithm().to_string(),
                fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
            },
            PublicKeyOrCertificate::Certificate(cert) => HostKeyInfo {
                algorithm: cert.algorithm().to_string(),
                fingerprint: cert.public_key().fingerprint(HashAlg::Sha256).to_string(),
            },
        };
        let accept = match &self.expected {
            Some(expected) => *expected == info.fingerprint,
            // Trust on first use (the caller stores it), unless the caller
            // wants to confirm the key before sending any credentials.
            None => !self.reject_unknown,
        };
        if let Ok(mut seen) = self.seen.lock() {
            *seen = Some(info);
        }
        Ok(accept)
    }
}

/// An authenticated SSH connection to one server.
pub struct SshSession {
    handle: Handle<Handler>,
    host_key: HostKeyInfo,
    host_key_check: HostKeyCheck,
    handshake_time: Duration,
}

impl SshSession {
    /// TCP connect, key exchange, host key check and authentication.
    pub async fn connect(config: &SshConfig) -> Result<Self, SshError> {
        Self::connect_reporting(config).await.0
    }

    /// Like [`connect`](Self::connect), but also returns the host key seen
    /// during the handshake, even when a later step (e.g. login) failed.
    pub async fn connect_reporting(
        config: &SshConfig,
    ) -> (Result<Self, SshError>, Option<HostKeyInfo>) {
        let seen = Arc::new(Mutex::new(None));
        let result = Self::connect_inner(config, seen.clone()).await;
        let seen_key = seen.lock().ok().and_then(|s| s.clone());
        (result, seen_key)
    }

    async fn connect_inner(
        config: &SshConfig,
        seen: Arc<Mutex<Option<HostKeyInfo>>>,
    ) -> Result<Self, SshError> {
        let target = &config.target;
        if target.proxy_jump.is_some() {
            return Err(SshError::NotImplemented("ProxyJump"));
        }

        let russh_config = Arc::new(client::Config {
            keepalive_interval: Some(config.keepalive_interval),
            keepalive_max: 3,
            inactivity_timeout: None,
            nodelay: true,
            ..Default::default()
        });
        let handler = Handler {
            expected: config.expected_host_key.clone(),
            reject_unknown: config.reject_unknown_host_key,
            seen: seen.clone(),
        };

        let started = Instant::now();
        let connect = client::connect(russh_config, (target.host.as_str(), target.port), handler);
        let result = tokio::time::timeout(config.connect_timeout, connect)
            .await
            .map_err(|_| SshError::Timeout {
                host: target.host.clone(),
                port: target.port,
            })?;

        let seen_key = seen.lock().ok().and_then(|s| s.clone());
        let mut handle = match result {
            Ok(handle) => handle,
            Err(e) => {
                // A rejected host key surfaces as a handshake error.
                match (&config.expected_host_key, &seen_key) {
                    (Some(expected), Some(got)) if *expected != got.fingerprint => {
                        return Err(SshError::HostKeyChanged {
                            host: target.host.clone(),
                            expected: expected.clone(),
                            got: got.fingerprint.clone(),
                        });
                    }
                    (None, Some(got)) if config.reject_unknown_host_key => {
                        return Err(SshError::HostKeyUnknown {
                            host: target.host.clone(),
                            fingerprint: got.fingerprint.clone(),
                        });
                    }
                    _ => {}
                }
                return Err(match e {
                    russh::Error::IO(io) => SshError::Unreachable {
                        host: target.host.clone(),
                        port: target.port,
                        reason: crate::format_connect_io_error(&io),
                    },
                    other => other.into(),
                });
            }
        };

        let host_key = seen_key.ok_or_else(|| SshError::Protocol("no host key received".into()))?;
        let host_key_check = match &config.expected_host_key {
            Some(_) => HostKeyCheck::Trusted,
            None => HostKeyCheck::Unknown {
                fingerprint: host_key.fingerprint.clone(),
            },
        };

        tokio::time::timeout(
            config.connect_timeout,
            auth::authenticate(&mut handle, &target.user, &config.auth),
        )
        .await
        .map_err(|_| SshError::AuthFailed {
            user: target.user.clone(),
            reason: "authentication timed out".into(),
        })??;
        let handshake_time = started.elapsed();
        tracing::info!(
            host = %target.host,
            port = target.port,
            ms = handshake_time.as_millis() as u64,
            fingerprint = %host_key.fingerprint,
            "ssh connected"
        );

        Ok(Self {
            handle,
            host_key,
            host_key_check,
            handshake_time,
        })
    }

    pub fn host_key(&self) -> &HostKeyInfo {
        &self.host_key
    }

    pub fn host_key_check(&self) -> &HostKeyCheck {
        &self.host_key_check
    }

    /// Time from TCP connect to successful authentication.
    pub fn handshake_time(&self) -> Duration {
        self.handshake_time
    }

    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    /// Forward a remote Unix socket (`direct-streamlocal@openssh.com`),
    /// e.g. `/var/run/docker.sock`.
    pub async fn open_unix_socket(&self, path: &str) -> Result<SshStream, SshError> {
        let channel = self
            .handle
            .channel_open_direct_streamlocal(path)
            .await
            .map_err(|e| SshError::Channel(format!("streamlocal {path}: {e}")))?;
        Ok(channel.into_stream())
    }

    /// Have the server connect to `host:port`, as it sees them, for a program
    /// on this computer that connected from `from`.
    pub async fn open_tunnel(
        &self,
        host: &str,
        port: u16,
        from: std::net::SocketAddr,
    ) -> Result<Tunnel, SshError> {
        let opened = self
            .handle
            .channel_open_direct_tcpip(host, port.into(), from.ip().to_string(), from.port().into())
            .await;
        let target = || format!("{host}:{port}");
        match opened {
            Ok(channel) => Ok(Tunnel { channel }),
            Err(russh::Error::ChannelOpenFailure(why)) => Err(match why {
                ChannelOpenFailure::AdministrativelyProhibited => SshError::ForwardDenied(target()),
                ChannelOpenFailure::ConnectFailed => SshError::ForwardTarget(target()),
                why => SshError::Channel(format!("{}: {why:?}", target())),
            }),
            Err(e) => Err(SshError::Channel(format!("{}: {e}", target()))),
        }
    }

    /// Run a command and use its stdin/stdout as a byte stream
    /// (for `docker system dial-stdio`).
    pub async fn exec_stream(&self, command: &str) -> Result<SshStream, SshError> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|e| SshError::Channel(e.to_string()))?;
        channel
            .exec(true, command)
            .await
            .map_err(|e| SshError::Channel(format!("exec {command}: {e}")))?;
        Ok(channel.into_stream())
    }

    /// Run a command to completion and collect its output.
    pub async fn exec(&self, command: &str) -> Result<ExecOutput, SshError> {
        self.exec_with_input(command, None).await
    }

    /// Like [`exec`](Self::exec), feeding `input` to the command's stdin
    /// (then closing it). Used to write files without SFTP.
    pub async fn exec_with_input(
        &self,
        command: &str,
        input: Option<&[u8]>,
    ) -> Result<ExecOutput, SshError> {
        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|e| SshError::Channel(e.to_string()))?;
        channel
            .exec(true, command)
            .await
            .map_err(|e| SshError::Channel(format!("exec: {e}")))?;
        if let Some(input) = input {
            channel
                .data(input)
                .await
                .map_err(|e| SshError::Channel(format!("stdin: {e}")))?;
            channel
                .eof()
                .await
                .map_err(|e| SshError::Channel(format!("stdin: {e}")))?;
        }

        let mut out = ExecOutput {
            exit_status: None,
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => out.stdout.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, ext: 1 } => out.stderr.extend_from_slice(&data),
                ChannelMsg::ExitStatus { exit_status } => out.exit_status = Some(exit_status),
                _ => {}
            }
        }
        Ok(out)
    }

    /// Open an interactive login shell on a PTY of the given size.
    pub async fn open_shell(
        &self,
        size: crate::PtySize,
    ) -> Result<(crate::ShellReader, crate::ShellWriter), SshError> {
        crate::shell::open(&self.handle, size).await
    }

    pub async fn disconnect(&self) {
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            self.handle
                .disconnect(Disconnect::ByApplication, "bye", "en"),
        )
        .await;
    }
}
