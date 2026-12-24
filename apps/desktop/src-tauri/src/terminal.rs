//! Interactive terminals on connected servers.
//!
//! Each terminal is a PTY login shell on the server's SSH session, or a shell
//! in one of its containers (`docker exec`, over the Engine API), driven by
//! one task: output goes to the UI through a callback (a Tauri channel),
//! keystrokes and resizes come in through [`Terminals`]. Demo servers get a
//! small built-in shell instead, so the UI can be tried without a host.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nem_core::{ContainerState, ExecTarget, ServerId};
use nem_docker::{DockerApi, DockerError, ExecHandle, ExecStream};
use nem_remote::RemoteHost;
use nem_ssh::{PtySize, ShellEvent, ShellReader, ShellWriter};
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, watch};

use crate::error::CommandError;
use crate::state::Backend;

/// At most this many terminals per server: they share the SSH connection
/// (and its `MaxSessions`, 10 by default) with the Docker API streams.
pub const MAX_PER_SERVER: usize = 4;

/// How long a disconnect or quit waits for terminals to end their shells.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// What a terminal sends to the UI, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TerminalEvent {
    /// Terminal output, as text (UTF-8 sequences split across packets are
    /// joined; invalid bytes become U+FFFD).
    Output { data: String },
    /// The shell exited, with its status or the signal that killed it.
    Exit {
        code: Option<u32>,
        signal: Option<String>,
    },
    /// The server refused to start a shell.
    Error { message: String },
    /// The terminal is gone (shell ended, closed, or connection lost).
    Closed,
}

enum Command {
    Input(Vec<u8>),
    Resize(PtySize),
    Close,
}

enum Slot {
    /// Reserved while `open_shell().await` is in flight.
    Opening,
    /// Active terminal task receiving commands.
    Open(mpsc::UnboundedSender<Command>),
}

struct Entry {
    server: ServerId,
    slot: Slot,
}

/// Removes an `Opening` reservation if `open()` errors or is cancelled.
struct Reservation<'a> {
    open: &'a Arc<Mutex<HashMap<String, Entry>>>,
    id: String,
    armed: bool,
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        if self.armed
            && let Ok(mut open) = self.open.lock()
        {
            open.remove(&self.id);
        }
    }
}

/// Terminals that are opening, running or still ending their shell. An entry
/// outlives the one in `Terminals::open`, which goes as soon as the UI closes
/// the terminal.
type LiveMap = Mutex<HashMap<String, (ServerId, watch::Receiver<()>)>>;

/// Held from the start of `open()` to the end of the terminal's task;
/// dropping it wakes whoever waits for the terminal to be gone.
struct Live {
    map: Arc<LiveMap>,
    id: String,
    _alive: watch::Sender<()>,
}

impl Live {
    fn new(map: &Arc<LiveMap>, server: &ServerId, id: &str) -> Self {
        let (alive, gone) = watch::channel(());
        map.lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_owned(), (server.clone(), gone));
        Self {
            map: map.clone(),
            id: id.to_owned(),
            _alive: alive,
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
    }
}

/// Open terminals by id.
#[derive(Default)]
pub struct Terminals {
    next_id: AtomicU64,
    open: Arc<Mutex<HashMap<String, Entry>>>,
    live: Arc<LiveMap>,
}

impl Terminals {
    /// Opens a shell on `backend` (in a container when `exec` is given) and
    /// starts its task. `emit` gets every
    /// event and returns `false` once nobody listens (window reloaded),
    /// which closes the terminal.
    pub async fn open(
        &self,
        server: &ServerId,
        backend: &Arc<Backend>,
        exec: Option<&ExecTarget>,
        size: PtySize,
        emit: impl Fn(TerminalEvent) -> bool + Send + Sync + 'static,
    ) -> Result<String, CommandError> {
        if let Some(target) = exec {
            target
                .validate()
                .map_err(|field| CommandError::invalid(field, format!("invalid {field}")))?;
        }
        let id = {
            let mut map = self.lock();
            let count = map.values().filter(|e| e.server == *server).count();
            if count >= MAX_PER_SERVER {
                return Err(CommandError::new(
                    "terminalLimit",
                    format!("at most {MAX_PER_SERVER} terminals per server"),
                ));
            }
            let id = format!("term-{}", self.next_id.fetch_add(1, Ordering::Relaxed) + 1);
            map.insert(
                id.clone(),
                Entry {
                    server: server.clone(),
                    slot: Slot::Opening,
                },
            );
            id
        };
        let mut reservation = Reservation {
            open: &self.open,
            id: id.clone(),
            armed: true,
        };
        let live = Live::new(&self.live, server, &id);

        let shell = match (&**backend, exec) {
            (Backend::Remote(host), Some(target)) => {
                let (handle, stream) = host
                    .docker()
                    .open_exec(target, size.cols, size.rows)
                    .await?;
                Shell::Exec(handle, stream, size)
            }
            (Backend::Remote(host), None) => {
                let (reader, writer) = host
                    .session()
                    .open_shell(size)
                    .await
                    .map_err(|e| CommandError::from(nem_remote::RemoteError::Ssh(e)))?;
                Shell::Remote(reader, writer)
            }
            (Backend::Mock(mock), Some(target)) => {
                let c = mock.inspect_container(&target.container).await?;
                if c.state != ContainerState::Running {
                    return Err(DockerError::Api {
                        status: 409,
                        message: format!("container {} is not running", c.name),
                    }
                    .into());
                }
                Shell::Demo(DemoShell::in_container(&c.id, target.user.as_deref()))
            }
            (Backend::Mock(_), None) => Shell::Demo(DemoShell::default()),
        };

        let (tx, rx) = mpsc::unbounded_channel();
        let aborted = {
            let mut map = self.lock();
            if backend.is_closed() || !map.contains_key(&id) {
                map.remove(&id);
                true
            } else {
                map.insert(
                    id.clone(),
                    Entry {
                        server: server.clone(),
                        slot: Slot::Open(tx),
                    },
                );
                false
            }
        };
        reservation.armed = false;

        if aborted {
            match shell {
                Shell::Remote(_, writer) => writer.close().await,
                Shell::Exec(handle, ..) => hang_up(backend, &handle).await,
                Shell::Demo(_) => {}
            }
            return Err(CommandError::not_connected(server));
        }

        let open = self.open.clone();
        let task_id = id.clone();
        let backend = backend.clone();
        tokio::spawn(async move {
            let _live = live;
            match shell {
                Shell::Remote(reader, writer) => run_remote(reader, writer, rx, &emit).await,
                Shell::Exec(handle, stream, size) => {
                    run_exec(&backend, handle, stream, size, rx, &emit).await;
                }
                Shell::Demo(demo) => run_demo(demo, rx, &emit).await,
            }
            emit(TerminalEvent::Closed);
            if let Ok(mut open) = open.lock() {
                open.remove(&task_id);
            }
            tracing::debug!(terminal = %task_id, "terminal closed");
        });
        tracing::info!(server = %server, terminal = %id, "terminal opened");
        Ok(id)
    }

    pub fn input(&self, id: &str, data: String) -> Result<(), CommandError> {
        self.send(id, Command::Input(data.into_bytes()))
    }

    pub fn resize(&self, id: &str, size: PtySize) -> Result<(), CommandError> {
        self.send(id, Command::Resize(size))
    }

    /// Closes a terminal. Closing one that already ended is not an error.
    pub fn close(&self, id: &str) {
        if let Some(entry) = self.lock().remove(id)
            && let Slot::Open(tx) = entry.slot
        {
            let _ = tx.send(Command::Close);
        }
    }

    /// Closes every terminal of a server (on disconnect or delete).
    pub fn close_server(&self, server: &ServerId) {
        self.lock().retain(|_, entry| {
            if entry.server == *server {
                if let Slot::Open(tx) = &entry.slot {
                    let _ = tx.send(Command::Close);
                }
                false
            } else {
                true
            }
        });
    }

    /// Like [`close_server`](Self::close_server), then waits a moment for the
    /// shells to end: container shells are hung up over the connection that
    /// is about to close.
    pub async fn close_server_and_wait(&self, server: &ServerId) {
        self.close_server(server);
        self.wait_gone(|s| s == server).await;
    }

    /// Closes every terminal and waits like
    /// [`close_server_and_wait`](Self::close_server_and_wait) (on quit).
    pub async fn close_all_and_wait(&self) {
        for (_, entry) in self.lock().drain() {
            if let Slot::Open(tx) = entry.slot {
                let _ = tx.send(Command::Close);
            }
        }
        self.wait_gone(|_| true).await;
    }

    /// Waits for terminals closed just before (by the UI, say) and for those
    /// still opening too, not only for the ones in `open`.
    async fn wait_gone(&self, of: impl Fn(&ServerId) -> bool) {
        let live: Vec<_> = self
            .live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|(server, _)| of(server))
            .map(|(_, gone)| gone.clone())
            .collect();
        let ended = async {
            for mut gone in live {
                // Fails once `Live` is dropped; nothing is ever sent.
                while gone.changed().await.is_ok() {}
            }
        };
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, ended).await;
    }

    #[cfg(test)]
    pub fn count(&self, server: &ServerId) -> usize {
        self.lock().values().filter(|e| e.server == *server).count()
    }

    fn send(&self, id: &str, cmd: Command) -> Result<(), CommandError> {
        let open = self.lock();
        let entry = open.get(id).ok_or_else(|| {
            CommandError::new("terminalClosed", format!("terminal {id} is closed"))
        })?;
        match &entry.slot {
            Slot::Open(tx) => tx.send(cmd).map_err(|_| {
                CommandError::new("terminalClosed", format!("terminal {id} is closed"))
            }),
            Slot::Opening => Err(CommandError::new(
                "terminalClosed",
                format!("terminal {id} is not ready"),
            )),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        // A panic while holding the lock leaves a usable map.
        self.open.lock().unwrap_or_else(|e| e.into_inner())
    }
}

enum Shell {
    Remote(ShellReader, ShellWriter),
    /// With the size it was opened at.
    Exec(ExecHandle, ExecStream, PtySize),
    Demo(DemoShell),
}

async fn run_remote(
    mut reader: ShellReader,
    writer: ShellWriter,
    mut rx: mpsc::UnboundedReceiver<Command>,
    emit: &(impl Fn(TerminalEvent) -> bool + Send + Sync),
) {
    let mut text = Utf8Stream::default();
    loop {
        tokio::select! {
            event = reader.next() => {
                let event = match event {
                    Some(ShellEvent::Output(bytes)) => {
                        let data = text.push(&bytes);
                        if data.is_empty() {
                            continue;
                        }
                        TerminalEvent::Output { data }
                    }
                    Some(ShellEvent::Exit(code)) => TerminalEvent::Exit {
                        code: Some(code),
                        signal: None,
                    },
                    Some(ShellEvent::Signal(signal)) => TerminalEvent::Exit {
                        code: None,
                        signal: Some(signal),
                    },
                    Some(ShellEvent::Refused) => {
                        emit(TerminalEvent::Error {
                            message: "the server refused to start a shell".into(),
                        });
                        writer.close().await;
                        return;
                    }
                    None => {
                        let rest = text.finish();
                        if !rest.is_empty() {
                            emit(TerminalEvent::Output { data: rest });
                        }
                        return;
                    }
                };
                if !emit(event) {
                    writer.close().await;
                    return;
                }
            }
            cmd = rx.recv() => match cmd {
                Some(Command::Input(bytes)) => {
                    if let Err(e) = writer.write(bytes).await {
                        tracing::warn!(error = %e, "terminal input failed");
                        return;
                    }
                }
                Some(Command::Resize(size)) => {
                    if let Err(e) = writer.resize(size).await {
                        tracing::debug!(error = %e, "terminal resize failed");
                    }
                }
                Some(Command::Close) | None => {
                    writer.close().await;
                    return;
                }
            },
        }
    }
}

fn remote(backend: &Backend) -> Option<&RemoteHost> {
    match backend {
        Backend::Remote(host) => Some(host),
        Backend::Mock(_) => None,
    }
}

/// Ends a container shell nobody is attached to any more.
async fn hang_up(backend: &Backend, exec: &ExecHandle) {
    if let Some(host) = remote(backend)
        && let Err(e) = host.docker().hangup_exec(exec).await
    {
        tracing::debug!(error = %e, "could not hang up the container shell");
    }
}

async fn run_exec(
    backend: &Arc<Backend>,
    exec: ExecHandle,
    stream: ExecStream,
    size: PtySize,
    mut rx: mpsc::UnboundedReceiver<Command>,
    emit: &(impl Fn(TerminalEvent) -> bool + Send + Sync),
) {
    // Resizes are separate requests: a task of their own keeps them from
    // holding up keystrokes, and only the latest size matters.
    let (resize, sizes) = watch::channel(size);
    tokio::spawn(resize_exec(backend.clone(), exec.clone(), sizes));

    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut text = Utf8Stream::default();
    let mut buf = vec![0u8; 16 * 1024];
    // Written alongside reading: a shell echoing a long paste stops taking
    // input until its output is read.
    let mut pending: Vec<u8> = Vec::new();
    loop {
        tokio::select! {
            read = reader.read(&mut buf) => match read {
                Ok(n @ 1..) => {
                    let data = text.push(&buf[..n]);
                    if !data.is_empty() && !emit(TerminalEvent::Output { data }) {
                        break;
                    }
                }
                Ok(0) | Err(_) => {
                    if let Err(e) = read {
                        tracing::debug!(error = %e, "container terminal stream ended");
                    }
                    let rest = text.finish();
                    if !rest.is_empty() {
                        emit(TerminalEvent::Output { data: rest });
                    }
                    match exit_code(backend, &exec).await {
                        Ok(Some(code)) => {
                            emit(TerminalEvent::Exit { code: u32::try_from(code).ok(), signal: None });
                        }
                        // Only the stream broke: nobody can reach the shell.
                        Ok(None) => hang_up(backend, &exec).await,
                        Err(e) => {
                            tracing::debug!(error = %e, "no exit code for the container shell");
                        }
                    }
                    return;
                }
            },
            written = writer.write(&pending), if !pending.is_empty() => match written {
                Ok(n @ 1..) => {
                    pending.drain(..n);
                }
                _ => {
                    tracing::warn!("container terminal input failed");
                    break;
                }
            },
            cmd = rx.recv() => match cmd {
                Some(Command::Input(bytes)) => pending.extend(bytes),
                Some(Command::Resize(size)) => {
                    let _ = resize.send(size);
                }
                Some(Command::Close) | None => break,
            },
        }
    }
    hang_up(backend, &exec).await;
}

/// Applies the latest size until the terminal ends. The first one is sent
/// too: daemons before API 1.42 ignore the size given at start.
async fn resize_exec(backend: Arc<Backend>, exec: ExecHandle, mut sizes: watch::Receiver<PtySize>) {
    let Some(host) = remote(&backend) else { return };
    loop {
        let size = *sizes.borrow_and_update();
        if let Err(e) = host.docker().resize_exec(&exec, size.cols, size.rows).await {
            tracing::debug!(error = %e, "container terminal resize failed");
        }
        if sizes.changed().await.is_err() {
            return;
        }
    }
}

/// `None` when the shell still runs. Asked a few times: the stream may end
/// just before the daemon records the exit.
async fn exit_code(backend: &Backend, exec: &ExecHandle) -> Result<Option<i64>, DockerError> {
    let Some(host) = remote(backend) else {
        return Ok(None);
    };
    for _ in 0..5 {
        if let Some(code) = host.docker().exec_exit_code(exec).await? {
            return Ok(Some(code));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(None)
}

async fn run_demo(
    mut shell: DemoShell,
    mut rx: mpsc::UnboundedReceiver<Command>,
    emit: &(impl Fn(TerminalEvent) -> bool + Send + Sync),
) {
    if !emit(TerminalEvent::Output {
        data: shell.banner(),
    }) {
        return;
    }
    while let Some(cmd) = rx.recv().await {
        match cmd {
            Command::Input(bytes) => {
                let (data, exited) = shell.input(&bytes);
                if !data.is_empty() && !emit(TerminalEvent::Output { data }) {
                    return;
                }
                if exited {
                    emit(TerminalEvent::Exit {
                        code: Some(0),
                        signal: None,
                    });
                    return;
                }
            }
            Command::Resize(_) => {}
            Command::Close => return,
        }
    }
}

/// Decodes a byte stream as UTF-8, keeping a sequence split across chunks
/// until its last byte arrives.
#[derive(Default)]
struct Utf8Stream {
    pending: Vec<u8>,
}

impl Utf8Stream {
    fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let mut out = String::new();
        let mut rest: &[u8] = &self.pending;
        loop {
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    out.push_str(s);
                    rest = &[];
                    break;
                }
                Err(e) => {
                    let (valid, after) = rest.split_at(e.valid_up_to());
                    // `valid` is UTF-8: `from_utf8` checked it up to here.
                    out.push_str(std::str::from_utf8(valid).unwrap_or_default());
                    match e.error_len() {
                        Some(bad) => {
                            out.push(char::REPLACEMENT_CHARACTER);
                            rest = &after[bad..];
                        }
                        // Incomplete sequence at the end: wait for more.
                        None => {
                            rest = after;
                            break;
                        }
                    }
                }
            }
        }
        self.pending = rest.to_vec();
        out
    }

    /// Whatever is left when the stream ends.
    fn finish(&mut self) -> String {
        let rest = String::from_utf8_lossy(&self.pending).into_owned();
        self.pending.clear();
        rest
    }
}

/// A line-editing toy shell for demo servers.
struct DemoShell {
    line: String,
    user: String,
    host: String,
    prompt: String,
    /// Printed when the shell exits.
    bye: &'static str,
}

const DEMO_PROMPT: &str = "\x1b[32mdemo@sample-host\x1b[0m:\x1b[34m~\x1b[0m$ ";

impl Default for DemoShell {
    fn default() -> Self {
        Self {
            line: String::new(),
            user: "demo".into(),
            host: "sample-host".into(),
            prompt: DEMO_PROMPT.into(),
            bye: "logout",
        }
    }
}

impl DemoShell {
    /// A shell in a sample container, as `docker exec` shows it.
    fn in_container(id: &str, user: Option<&str>) -> Self {
        let user = user.map_or("root", |u| u.split(':').next().unwrap_or(u));
        let host = id.get(..12).unwrap_or(id);
        let sign = if matches!(user, "root" | "0") {
            '#'
        } else {
            '$'
        };
        Self {
            line: String::new(),
            user: user.into(),
            host: host.into(),
            prompt: format!("{user}@{host}:/{sign} "),
            bye: "exit",
        }
    }

    fn banner(&self) -> String {
        format!(
            "Demo server: this terminal runs a built-in sample shell, not a real host.\r\n\
             Type \x1b[1mhelp\x1b[0m for the commands it knows.\r\n\r\n{}",
            self.prompt
        )
    }

    /// Feeds keystrokes; returns the echo/output and whether the shell exited.
    fn input(&mut self, bytes: &[u8]) -> (String, bool) {
        let mut out = String::new();
        let text = String::from_utf8_lossy(bytes);
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\r' | '\n' => {
                    // Treat "\r\n" as one Enter.
                    if c == '\r' && chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    out.push_str("\r\n");
                    let line = std::mem::take(&mut self.line);
                    match self.run(line.trim()) {
                        Some(output) => out.push_str(&output),
                        None => return (out + self.bye + "\r\n", true),
                    }
                    out.push_str(&self.prompt);
                }
                '\x7f' | '\x08' => {
                    if self.line.pop().is_some() {
                        out.push_str("\x08 \x08");
                    }
                }
                '\x03' => {
                    self.line.clear();
                    out.push_str("^C\r\n");
                    out.push_str(&self.prompt);
                }
                '\x04' if self.line.is_empty() => return (out + self.bye + "\r\n", true),
                // Escape sequences (arrows…): ignored, with their tail.
                '\x1b' => {
                    if chars.peek() == Some(&'[') || chars.peek() == Some(&'O') {
                        chars.next();
                        for n in chars.by_ref() {
                            if n.is_ascii_alphabetic() || n == '~' {
                                break;
                            }
                        }
                    }
                }
                c if c.is_control() => {}
                c => {
                    self.line.push(c);
                    out.push(c);
                }
            }
        }
        (out, false)
    }

    /// Output of one command line, `None` for `exit`.
    fn run(&self, line: &str) -> Option<String> {
        let (cmd, args) = line.split_once(' ').unwrap_or((line, ""));
        Some(match cmd {
            "" => String::new(),
            "exit" | "logout" => return None,
            "help" => "Commands: help, echo, whoami, hostname, uname, date, clear, exit\r\n".into(),
            "echo" => format!("{args}\r\n"),
            "whoami" => format!("{}\r\n", self.user),
            "hostname" => format!("{}\r\n", self.host),
            "uname" if args.contains("-a") => {
                format!("Linux {} 6.8.0 #1 SMP x86_64 GNU/Linux\r\n", self.host)
            }
            "uname" => "Linux\r\n".into(),
            "date" => "Sun Dec 20 09:00:00 UTC 2026\r\n".into(),
            "clear" => "\x1b[H\x1b[2J".into(),
            other => format!("{other}: not available on a demo server\r\n"),
        })
    }
}

#[cfg(test)]
mod tests {
    use nem_docker::mock::MockDocker;

    use super::*;

    #[test]
    fn utf8_split_across_chunks_is_joined() {
        let mut s = Utf8Stream::default();
        let bytes = "xin chào ✓".as_bytes();
        let (a, b) = bytes.split_at(bytes.len() - 2);
        assert_eq!(s.push(a), "xin chào ");
        assert_eq!(s.push(b), "✓");
        assert_eq!(s.finish(), "");
    }

    #[test]
    fn invalid_utf8_becomes_replacement() {
        let mut s = Utf8Stream::default();
        assert_eq!(s.push(b"a\xffb"), "a\u{fffd}b");
        assert_eq!(s.push(b"\xe2\x9c"), "");
        assert_eq!(s.finish(), "\u{fffd}");
    }

    #[test]
    fn demo_shell_echoes_and_runs_commands() {
        let mut sh = DemoShell::default();
        let (out, exited) = sh.input(b"whoamx\x7fi\r");
        assert!(!exited);
        assert!(out.starts_with("whoamx\x08 \x08i\r\ndemo\r\n"), "{out:?}");
        assert!(out.ends_with(DEMO_PROMPT));

        let (out, _) = sh.input(b"ls\x03");
        assert!(out.ends_with(&format!("^C\r\n{DEMO_PROMPT}")));
        let (out, _) = sh.input(b"\x1b[Aecho hi\r");
        assert!(out.contains("echo hi\r\nhi\r\n"), "{out:?}");

        let (_, exited) = sh.input(b"exit\r");
        assert!(exited);
    }

    fn collector() -> (
        Arc<Mutex<Vec<TerminalEvent>>>,
        impl Fn(TerminalEvent) -> bool + Send + Sync + 'static,
    ) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        (events, move |e| {
            sink.lock().unwrap().push(e);
            true
        })
    }

    async fn wait_for(events: &Mutex<Vec<TerminalEvent>>, done: impl Fn(&[TerminalEvent]) -> bool) {
        for _ in 0..500 {
            if done(&events.lock().unwrap()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("timed out: {:?}", events.lock().unwrap());
    }

    #[tokio::test]
    async fn demo_terminal_round_trip() {
        let terms = Terminals::default();
        let server = ServerId::new("demo");
        let backend = Arc::new(Backend::Mock(MockDocker::sample_small_host("demo")));
        let (events, emit) = collector();
        let id = terms
            .open(&server, &backend, None, PtySize::clamped(80, 24), emit)
            .await
            .unwrap();
        assert_eq!(terms.count(&server), 1);

        terms.input(&id, "hostname\r".into()).unwrap();
        terms.resize(&id, PtySize::clamped(120, 40)).unwrap();
        wait_for(&events, |e| {
            e.iter().any(
                |e| matches!(e, TerminalEvent::Output { data } if data.contains("sample-host\r\n")),
            )
        })
        .await;

        terms.input(&id, "exit\r".into()).unwrap();
        wait_for(&events, |e| e.last() == Some(&TerminalEvent::Closed)).await;
        let exited = events.lock().unwrap().contains(&TerminalEvent::Exit {
            code: Some(0),
            signal: None,
        });
        assert!(exited);
        wait_for(&events, |_| terms.count(&server) == 0).await;
        assert_eq!(
            terms.input(&id, "x".into()).unwrap_err().code,
            "terminalClosed"
        );
    }

    #[tokio::test]
    async fn terminals_are_limited_and_closed_per_server() {
        let terms = Terminals::default();
        let server = ServerId::new("demo");
        let backend = Arc::new(Backend::Mock(MockDocker::sample_small_host("demo")));
        let mut all = Vec::new();
        for _ in 0..MAX_PER_SERVER {
            let (events, emit) = collector();
            terms
                .open(&server, &backend, None, PtySize::clamped(80, 24), emit)
                .await
                .unwrap();
            all.push(events);
        }
        let (_, emit) = collector();
        let err = terms
            .open(&server, &backend, None, PtySize::clamped(80, 24), emit)
            .await
            .unwrap_err();
        assert_eq!(err.code, "terminalLimit");

        terms.close_server(&server);
        assert_eq!(terms.count(&server), 0);
        for events in &all {
            wait_for(events, |e| e.last() == Some(&TerminalEvent::Closed)).await;
        }
    }

    /// Real PTY shell over SSH. Start the host first:
    /// `./dev/test-server/up.sh && cargo test -p nem-desktop -- --ignored`
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh)"]
    async fn shell_on_local_test_server() {
        use crate::state::{AppState, DEV_SERVER_ID, Options};

        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let id = ServerId::new(DEV_SERVER_ID);
        state.connect(&id).await.expect("connect");
        let backend = state.backend(&id).await.unwrap();
        let (events, emit) = collector();
        let term = state
            .terminals
            .open(&id, &backend, None, PtySize::clamped(100, 30), emit)
            .await
            .unwrap();

        // Computed remotely, so the echo of the typed line cannot match.
        state
            .terminals
            .input(&term, "stty size; echo nem-$((40+2))\r".into())
            .unwrap();
        let output = |e: &[TerminalEvent]| -> String {
            e.iter()
                .filter_map(|e| match e {
                    TerminalEvent::Output { data } => Some(data.as_str()),
                    _ => None,
                })
                .collect()
        };
        wait_for(&events, |e| output(e).contains("nem-42")).await;
        assert!(output(&events.lock().unwrap()).contains("30 100"));

        state.terminals.input(&term, "exit 3\r".into()).unwrap();
        wait_for(&events, |e| e.last() == Some(&TerminalEvent::Closed)).await;
        let exited = events.lock().unwrap().contains(&TerminalEvent::Exit {
            code: Some(3),
            signal: None,
        });
        assert!(exited);
        state.disconnect(&id).await;
    }

    /// `docker exec` over the Engine API; same host as above.
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh)"]
    async fn exec_on_local_test_server() {
        use crate::state::{AppState, DEV_SERVER_ID, Options};

        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let id = ServerId::new(DEV_SERVER_ID);
        state.connect(&id).await.expect("connect");
        let backend = state.backend(&id).await.unwrap();
        let output = |e: &[TerminalEvent]| -> String {
            e.iter()
                .filter_map(|e| match e {
                    TerminalEvent::Output { data } => Some(data.as_str()),
                    _ => None,
                })
                .collect()
        };
        let target = |container: &str, shell: Option<&str>, user: Option<&str>| ExecTarget {
            container: container.into(),
            shell: shell.map(Into::into),
            user: user.map(Into::into),
        };
        let open = async |target: ExecTarget| {
            let (events, emit) = collector();
            let term = state
                .terminals
                .open(
                    &id,
                    &backend,
                    Some(&target),
                    PtySize::clamped(100, 30),
                    emit,
                )
                .await?;
            Ok::<_, CommandError>((term, events))
        };

        // Size, resize, user, exit code.
        let (term, events) = open(target("shop-api-web-1", None, Some("nginx")))
            .await
            .unwrap();
        let send = |term: &str, s: &str| state.terminals.input(term, s.into()).unwrap();
        send(&term, "stty size; echo \"$(id -un)-$((40+2))\"\r");
        wait_for(&events, |e| output(e).contains("nginx-42")).await;
        assert!(output(&events.lock().unwrap()).contains("30 100"));
        state
            .terminals
            .resize(&term, PtySize::clamped(120, 40))
            .unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        send(&term, "stty size\r");
        wait_for(&events, |e| output(e).contains("40 120")).await;
        send(&term, "exit 3\r");
        wait_for(&events, |e| e.last() == Some(&TerminalEvent::Closed)).await;
        assert!(events.lock().unwrap().contains(&TerminalEvent::Exit {
            code: Some(3),
            signal: None,
        }));

        // Closing a terminal ends its shell and what runs in front of it.
        let (watcher, seen) = open(target("shop-api-worker-1", None, None)).await.unwrap();
        let (closed, events) = open(target("shop-api-worker-1", None, None)).await.unwrap();
        send(&closed, "echo up-$((1+1)); sleep 7654\r");
        wait_for(&events, |e| output(e).contains("up-2")).await;
        state.terminals.close(&closed);
        wait_for(&events, |e| e.last() == Some(&TerminalEvent::Closed)).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        send(
            &watcher,
            "echo \"left=$(ps | grep -c '[s]leep 7654')=$((3+4))\"\r",
        );
        wait_for(&seen, |e| output(e).contains("left=0=7")).await;

        // A shell that is not in the image, and a stopped container.
        match open(target("shop-api-worker-1", Some("/bin/nope"), None)).await {
            Err(e) => assert!(e.message.contains("nope"), "{e:?}"),
            Ok((_, events)) => {
                wait_for(&events, |e| e.last() == Some(&TerminalEvent::Closed)).await;
                let out = output(&events.lock().unwrap());
                assert!(out.contains("nope"), "{out:?}");
            }
        }
        let err = open(target("backup-nightly", None, None))
            .await
            .err()
            .unwrap();
        assert_eq!(err.code, "dockerConflict");

        // As the UI disconnects: it closes the terminals first. One runs a
        // program that cannot read the hang-up script.
        let (shell, events) = open(target("shop-api-worker-1", None, None)).await.unwrap();
        send(&shell, "echo up-$((1+1)); sleep 6543\r");
        wait_for(&events, |e| output(e).contains("up-2")).await;
        let (cat, events) = open(target("shop-api-worker-1", Some("tee"), None))
            .await
            .unwrap();
        send(&cat, "hello\r");
        wait_for(&events, |e| output(e).contains("hello")).await;
        state.terminals.close(&shell);
        state.terminals.close(&cat);
        state.disconnect(&id).await;

        state.connect(&id).await.expect("connect again");
        let backend = state.backend(&id).await.unwrap();
        let top = remote(&backend)
            .unwrap()
            .session()
            .exec("docker top shop-api-worker-1")
            .await
            .unwrap();
        assert!(top.success());
        let top = top.stdout_trimmed();
        assert!(!top.contains("sleep 6543") && !top.contains("tee"), "{top}");
        state.disconnect(&id).await;
    }

    /// The same stream through `docker system dial-stdio`, and a disconnect
    /// that ends the shells it leaves behind.
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh)"]
    async fn exec_over_dial_stdio_on_local_test_server() {
        use crate::state::{AppState, DEV_SERVER_ID, Options};

        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let id = ServerId::new(DEV_SERVER_ID);
        let mut profile = state.profile(&id).unwrap();
        profile.transport = nem_core::TransportPreference::DialStdio;
        let nem_core::AuthMethod::KeyFile { path } = &profile.auth else {
            panic!("the test host uses a key file");
        };
        let auth = nem_ssh::SshAuth::KeyFile {
            path: path.into(),
            passphrase: None,
        };
        let policy = nem_remote::HostKeyPolicy::TrustOnFirstUse;
        let host = nem_remote::connect(&profile, auth, policy).await.unwrap();
        let backend = Arc::new(Backend::Remote(host));
        let target = ExecTarget {
            container: "shop-api-worker-1".into(),
            ..Default::default()
        };

        let terms = Terminals::default();
        let (events, emit) = collector();
        let term = terms
            .open(
                &id,
                &backend,
                Some(&target),
                PtySize::clamped(100, 30),
                emit,
            )
            .await
            .unwrap();
        terms
            .input(&term, "echo nem-$((40+2)); sleep 8765\r".into())
            .unwrap();
        wait_for(&events, |e| {
            e.iter()
                .any(|e| matches!(e, TerminalEvent::Output { data } if data.contains("nem-42")))
        })
        .await;

        let host = remote(&backend).unwrap();
        terms.close_server_and_wait(&id).await;

        // Only the stream breaks: the shell behind it must not stay.
        let (events, emit) = collector();
        let size = PtySize::clamped(100, 30);
        let term = terms
            .open(&id, &backend, Some(&target), size, emit)
            .await
            .unwrap();
        terms
            .input(&term, "echo nem-$((40+3)); sleep 9876\r".into())
            .unwrap();
        wait_for(&events, |e| {
            e.iter()
                .any(|e| matches!(e, TerminalEvent::Output { data } if data.contains("nem-43")))
        })
        .await;
        // KILL: the Docker CLI holds on to its stream after a TERM.
        let killed = host.session().exec("pkill -9 -f '[d]ial-stdio'").await;
        assert!(killed.unwrap().success());
        wait_for(&events, |e| e.last() == Some(&TerminalEvent::Closed)).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let ps = host
            .session()
            .exec("docker top shop-api-worker-1")
            .await
            .unwrap();
        assert!(ps.success());
        for left in ["sleep 8765", "sleep 9876"] {
            assert!(!ps.stdout_trimmed().contains(left), "{left}");
        }
        host.disconnect().await;
    }

    /// The UI closes the terminals itself right before it disconnects.
    #[tokio::test]
    async fn waits_for_terminals_that_are_already_closed() {
        let terms = Terminals::default();
        let server = ServerId::new("demo");
        let other = Live::new(&terms.live, &ServerId::new("other"), "term-8");
        for all in [false, true] {
            let ending = Live::new(&terms.live, &server, "term-9");
            let started = std::time::Instant::now();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                drop(ending);
            });
            if all {
                // Never ends: the wait gives up.
                terms.close_all_and_wait().await;
                assert!(started.elapsed() >= CLOSE_TIMEOUT);
            } else {
                terms.close_server_and_wait(&server).await;
                assert!(started.elapsed() >= Duration::from_millis(200));
                assert!(started.elapsed() < CLOSE_TIMEOUT);
            }
        }
        drop(other);
        assert!(terms.live.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn demo_exec_needs_a_running_container() {
        let terms = Terminals::default();
        let server = ServerId::new("demo");
        let mock = MockDocker::sample_small_host("demo");
        let id = mock
            .list_containers(true)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.state == ContainerState::Running)
            .unwrap()
            .id;
        let backend = Arc::new(Backend::Mock(mock));
        let mut target = ExecTarget {
            container: id.clone(),
            ..Default::default()
        };
        let size = PtySize::clamped(80, 24);

        let (events, emit) = collector();
        terms
            .open(&server, &backend, Some(&target), size, emit)
            .await
            .unwrap();
        let prompt = format!("root@{}:/# ", &id[..12]);
        wait_for(&events, |e| {
            matches!(e.first(), Some(TerminalEvent::Output { data }) if data.ends_with(&prompt))
        })
        .await;

        let Backend::Mock(mock) = &*backend else {
            unreachable!()
        };
        mock.container_action(&id, nem_core::ContainerAction::Stop)
            .await
            .unwrap();
        let (_, emit) = collector();
        let err = terms
            .open(&server, &backend, Some(&target), size, emit)
            .await
            .unwrap_err();
        assert_eq!(err.code, "dockerConflict");

        target.shell = Some("sh -c id".into());
        let (_, emit) = collector();
        let err = terms
            .open(&server, &backend, Some(&target), size, emit)
            .await
            .unwrap_err();
        assert_eq!((err.code, err.field), ("invalid", Some("shell")));
        // Failed opens give their slot back.
        assert_eq!(terms.count(&server), 1);
    }

    #[tokio::test]
    async fn disconnect_closes_server_terminals() {
        use crate::state::{AppState, Options};

        let state = AppState::for_tests(Options {
            demo: true,
            dev_test_server: false,
        });
        let mut id = None;
        for profile in state.profiles().unwrap() {
            if matches!(
                state.connection(&profile.id).await,
                nem_core::ConnectionState::Connected { .. }
            ) {
                id = Some(profile.id);
                break;
            }
        }
        let id = id.expect("connected demo server");
        let backend = state.backend(&id).await.unwrap();
        let (events, emit) = collector();
        state
            .terminals
            .open(&id, &backend, None, PtySize::clamped(80, 24), emit)
            .await
            .unwrap();
        assert_eq!(state.terminals.count(&id), 1);

        state.disconnect(&id).await;
        assert_eq!(state.terminals.count(&id), 0);
        wait_for(&events, |e| e.last() == Some(&TerminalEvent::Closed)).await;
    }

    #[tokio::test]
    async fn concurrent_opens_respect_limit() {
        let terms = Arc::new(Terminals::default());
        let server = ServerId::new("demo");
        let backend = Arc::new(Backend::Mock(MockDocker::sample_small_host("demo")));

        let mut handles = Vec::new();
        for _ in 0..(MAX_PER_SERVER * 2) {
            let terms = terms.clone();
            let server = server.clone();
            let backend = backend.clone();
            handles.push(tokio::spawn(async move {
                let (_, emit) = collector();
                terms
                    .open(&server, &backend, None, PtySize::clamped(80, 24), emit)
                    .await
            }));
        }

        let mut ok = 0;
        let mut limited = 0;
        for h in handles {
            match h.await.unwrap() {
                Ok(_) => ok += 1,
                Err(e) if e.code == "terminalLimit" => limited += 1,
                Err(e) => panic!("unexpected error: {e:?}"),
            }
        }
        assert_eq!(ok, MAX_PER_SERVER);
        assert_eq!(limited, MAX_PER_SERVER);
        assert_eq!(terms.count(&server), MAX_PER_SERVER);
        terms.close_server(&server);
    }

    #[test]
    fn events_serialize_for_the_ui() {
        let json = serde_json::to_value(TerminalEvent::Exit {
            code: Some(1),
            signal: None,
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({"kind": "exit", "code": 1, "signal": null})
        );
    }
}
