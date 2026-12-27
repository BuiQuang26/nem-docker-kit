//! Local ports that lead through servers' SSH connections (`ssh -L`).
//! What to forward is decided by [`AppState`](crate::state::AppState); this
//! holds the open ports and the connections made to them.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nem_core::{PortForward, ServerId};
use nem_ssh::TunnelEnd;
use serde::Serialize;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{RwLock, watch};
use tokio::task::JoinHandle;

use crate::error::CommandError;
use crate::state::Backend;

/// The connected servers. A forward looks its server up for each connection,
/// so it keeps its port while the server reconnects.
pub type Backends = Arc<RwLock<HashMap<ServerId, Arc<Backend>>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ForwardState {
    Off,
    /// Enabled, but its server is not connected.
    Waiting,
    Listening,
    /// The local port could not be opened.
    Failed,
}

/// `code` is translated by the UI, like [`CommandError`]'s.
#[derive(Debug, Clone, Serialize)]
pub struct ForwardError {
    pub code: &'static str,
    pub message: String,
}

impl From<CommandError> for ForwardError {
    fn from(e: CommandError) -> Self {
        Self {
            code: e.code,
            message: e.message,
        }
    }
}

/// A forward and how it is doing, for the UI.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForwardView {
    #[serde(flatten)]
    pub forward: PortForward,
    pub state: ForwardState,
    /// Connections open right now.
    pub connections: u32,
    /// Why the port is not open, or what went wrong with the latest connection.
    pub error: Option<ForwardError>,
}

#[derive(Default)]
struct Status {
    connections: AtomicU32,
    error: Mutex<Option<ForwardError>>,
}

impl Status {
    fn set_error(&self, error: Option<ForwardError>) {
        *self.error.lock().unwrap_or_else(|e| e.into_inner()) = error;
    }
}

/// Counts a connection for as long as it lives.
struct Counted(Arc<Status>);

impl Counted {
    fn new(status: &Arc<Status>) -> Self {
        status.connections.fetch_add(1, Ordering::Relaxed);
        Self(status.clone())
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Active {
    forward: PortForward,
    status: Arc<Status>,
    /// `None` when the port could not be opened.
    listener: Option<JoinHandle<()>>,
    /// Dropping it ends the connections.
    _stop: watch::Sender<()>,
}

/// The forwards of connected servers, by id.
#[derive(Default)]
pub struct Forwards {
    active: HashMap<u32, Active>,
}

impl Forwards {
    /// Opens the port, unless it is open for the same forward already.
    pub async fn start(&mut self, forward: &PortForward, backends: &Backends) {
        if let Some(a) = self.active.get(&forward.id)
            && a.listener.is_some()
            && a.forward == *forward
        {
            return;
        }
        self.stop(forward.id).await;

        let status = Arc::new(Status::default());
        let (stop, stopped) = watch::channel(());
        let listener = match bind(forward.local_port).await {
            Ok(listener) => {
                tracing::info!(
                    server = %forward.server_id,
                    port = forward.local_port,
                    target = %forward.target,
                    "port forward open"
                );
                Some(tokio::spawn(accept(
                    listener,
                    forward.clone(),
                    backends.clone(),
                    status.clone(),
                    stopped,
                )))
            }
            Err(e) => {
                tracing::warn!(port = forward.local_port, error = %e, "cannot open port forward");
                let code = match e.kind() {
                    io::ErrorKind::AddrInUse => "portInUse",
                    io::ErrorKind::PermissionDenied => "portDenied",
                    _ => "portFailed",
                };
                status.set_error(Some(ForwardError {
                    code,
                    message: e.to_string(),
                }));
                None
            }
        };
        self.active.insert(
            forward.id,
            Active {
                forward: forward.clone(),
                status,
                listener,
                _stop: stop,
            },
        );
    }

    /// Closes the port and its connections. The port is free on return.
    pub async fn stop(&mut self, id: u32) {
        if let Some(Active {
            listener: Some(listener),
            ..
        }) = self.active.remove(&id)
        {
            listener.abort();
            let _ = listener.await;
        }
    }

    pub async fn stop_server(&mut self, server: &ServerId) {
        let ids: Vec<_> = self
            .active
            .values()
            .filter(|a| a.forward.server_id == *server)
            .map(|a| a.forward.id)
            .collect();
        for id in ids {
            self.stop(id).await;
        }
    }

    pub fn view(&self, forward: PortForward) -> ForwardView {
        let Some(a) = self.active.get(&forward.id) else {
            return ForwardView {
                state: if forward.enabled {
                    ForwardState::Waiting
                } else {
                    ForwardState::Off
                },
                forward,
                connections: 0,
                error: None,
            };
        };
        ForwardView {
            forward,
            state: if a.listener.is_some() {
                ForwardState::Listening
            } else {
                ForwardState::Failed
            },
            connections: a.status.connections.load(Ordering::Relaxed),
            error: a
                .status
                .error
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        }
    }
}

/// Only this computer can connect: never listens on other addresses.
async fn bind(port: u16) -> io::Result<TcpListener> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    // Next to a program listening on all addresses, macOS lets us take over
    // its 127.0.0.1 without a word.
    #[cfg(unix)]
    if let Ok(Ok(_)) =
        tokio::time::timeout(Duration::from_millis(300), TcpStream::connect(addr)).await
    {
        return Err(io::ErrorKind::AddrInUse.into());
    }
    TcpListener::bind(addr).await
}

async fn accept(
    listener: TcpListener,
    forward: PortForward,
    backends: Backends,
    status: Arc<Status>,
    stopped: watch::Receiver<()>,
) {
    loop {
        match listener.accept().await {
            Ok((local, from)) => {
                tokio::spawn(serve(
                    local,
                    from,
                    forward.clone(),
                    backends.clone(),
                    status.clone(),
                    stopped.clone(),
                ));
            }
            Err(e) => {
                // E.g. out of file descriptors: some may be free soon.
                tracing::warn!(port = forward.local_port, error = %e, "accept failed");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

async fn serve(
    local: TcpStream,
    from: SocketAddr,
    forward: PortForward,
    backends: Backends,
    status: Arc<Status>,
    mut stopped: watch::Receiver<()>,
) {
    let _counted = Counted::new(&status);
    let _ = local.set_nodelay(true);
    let backend = backends.read().await.get(&forward.server_id).cloned();
    let opened = match backend {
        Some(b) if !b.is_closed() => b.open_tunnel(&forward.target, from).await,
        _ => Err(CommandError::not_connected(&forward.server_id)),
    };
    let tunnel = match opened {
        Ok(tunnel) => tunnel,
        Err(e) => {
            tracing::info!(port = forward.local_port, target = %forward.target, error = %e.message, "forward failed");
            status.set_error(Some(e.into()));
            nem_ssh::reset(&local);
            return;
        }
    };
    status.set_error(None);
    let stop = async move { while stopped.changed().await.is_ok() {} };
    if tunnel.run(local, stop).await == TunnelEnd::Stalled {
        tracing::warn!(port = forward.local_port, "forward cut: nothing reads it");
        status.set_error(Some(ForwardError {
            code: "forwardStalled",
            message: format!("the program connected from {from} stopped reading"),
        }));
    }
}
