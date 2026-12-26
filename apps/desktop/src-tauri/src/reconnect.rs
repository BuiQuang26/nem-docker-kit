//! Bookkeeping for connections that dropped and are being opened again.
//! The connection work itself is in [`AppState`](crate::state::AppState).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use nem_core::ServerId;
use tokio::sync::{mpsc, oneshot};

use crate::error::CommandError;

/// Longest wait between two attempts. They go on until one succeeds, the
/// server refuses us for good, or the user stops them: a laptop may sleep for
/// hours.
const MAX_DELAY: Duration = Duration::from_secs(30);
/// A connection that drops again this soon keeps counting attempts, so a
/// server that accepts and then drops us is not hammered.
const STABLE_AFTER: Duration = Duration::from_secs(60);

/// How long to wait before attempt number `attempt` (from 1): 1, 2, 4… 30 s.
pub fn delay(attempt: u32) -> Duration {
    let secs = 1u64 << attempt.saturating_sub(1).min(10);
    Duration::from_secs(secs).min(MAX_DELAY)
}

/// Whether trying again can help. `auth_failures` counts login failures in a
/// row, this one included: a link that drops during login looks like one, so
/// the first is forgiven; more could get the user banned from the server.
pub fn worth_retrying(e: &CommandError, auth_failures: u32) -> bool {
    match e.code {
        "sshUnreachable" | "ssh" | "dockerUnavailable" | "docker" => true,
        "sshAuth" => auth_failures < 2,
        _ => false,
    }
}

/// One server to reconnect, handed to `AppState::reconnect`.
pub struct Run {
    pub server: ServerId,
    pub attempt: u32,
    /// Resolves (or is closed) once the run is cancelled.
    pub cancelled: oneshot::Receiver<()>,
}

impl Run {
    pub fn is_cancelled(&mut self) -> bool {
        !matches!(
            self.cancelled.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        )
    }
}

#[derive(Default)]
struct Inner {
    /// Dropping the sender cancels the run.
    running: HashMap<ServerId, oneshot::Sender<()>>,
    /// Attempts it took to get the current connection back, and when.
    recovered: HashMap<ServerId, (u32, Instant)>,
}

/// Callers hold the `connections` lock while starting, cancelling or
/// finishing a run, so a cancelled run can never publish its result.
pub struct Reconnects {
    inner: Mutex<Inner>,
    queue: mpsc::UnboundedSender<Run>,
    /// Taken by the supervisor.
    runs: Mutex<Option<mpsc::UnboundedReceiver<Run>>>,
}

impl Default for Reconnects {
    fn default() -> Self {
        let (queue, runs) = mpsc::unbounded_channel();
        Self {
            inner: Mutex::default(),
            queue,
            runs: Mutex::new(Some(runs)),
        }
    }
}

impl Reconnects {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn take_runs(&self) -> Option<mpsc::UnboundedReceiver<Run>> {
        self.runs.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// The attempt number to start with after a connection dropped.
    pub fn first_attempt(&self, server: &ServerId) -> u32 {
        match self.lock().recovered.remove(server) {
            Some((attempts, at)) if at.elapsed() < STABLE_AFTER => attempts + 1,
            _ => 1,
        }
    }

    pub fn start(&self, server: &ServerId, attempt: u32) {
        let (cancel, cancelled) = oneshot::channel();
        self.lock().running.insert(server.clone(), cancel);
        let _ = self.queue.send(Run {
            server: server.clone(),
            attempt,
            cancelled,
        });
    }

    /// Returns whether a run was going on.
    pub fn cancel(&self, server: &ServerId) -> bool {
        let mut inner = self.lock();
        inner.recovered.remove(server);
        inner.running.remove(server).is_some()
    }

    pub fn recovered(&self, server: &ServerId, attempts: u32) {
        let mut inner = self.lock();
        inner.running.remove(server);
        inner
            .recovered
            .insert(server.clone(), (attempts, Instant::now()));
    }
}
