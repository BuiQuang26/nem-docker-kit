//! Interactive shells in containers: `POST /containers/{id}/exec`, then
//! `POST /exec/{id}/start`, whose connection turns into a raw byte stream
//! to the exec's TTY.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hyper::body::Bytes;
use hyper::client::conn::http1;
use hyper::upgrade::Upgraded;
use hyper::{Method, StatusCode};
use hyper_util::rt::TokioIo;
use nem_core::ExecTarget;
use serde::Deserialize;

use crate::http::{build_request, read_response};
use crate::{Connector, DockerError, HttpDocker};

/// Starts `bash` when the image has it, else `sh`.
const AUTO_SHELL: &str = "command -v bash >/dev/null 2>&1 && exec bash; exec sh";

/// The daemon swallows its detach keys, and holds back the first of them
/// until the next key. The default (Ctrl-P, Ctrl-Q) breaks "previous
/// command", so use a sequence nobody types.
const DETACH_KEYS: &str = "ctrl-^,ctrl-@,ctrl-_";

/// Environment variable that marks the processes of one exec.
const MARKER: &str = "NEM_EXEC";

/// Hangs up the shell marked `$1`. Its parent is outside the container's
/// PID namespace (`PPid: 0`); what the user left running with `nohup` or
/// `setsid` is not touched.
const HANGUP: &str = r#"for d in /proc/[0-9]*; do
  grep -qs "NEM_EXEC=$1" "$d/environ" &&
    grep -qs '^PPid:[[:space:]]*0$' "$d/status" &&
    [ "${d#/proc/}" != "$$" ] &&
    kill -HUP "${d#/proc/}"
done"#;

const CONTROL_TIMEOUT: Duration = Duration::from_secs(10);

/// Raw byte stream to an exec's TTY.
pub type ExecStream = TokioIo<Upgraded>;

/// Identifies a started exec for the calls that go beside its stream.
#[derive(Debug, Clone)]
pub struct ExecHandle {
    id: String,
    token: String,
    target: ExecTarget,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Created {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Inspect {
    running: bool,
    exit_code: Option<i64>,
}

impl<C: Connector> HttpDocker<C> {
    /// Starts a shell with a TTY in a running container, on a connection of
    /// its own.
    pub async fn open_exec(
        &self,
        target: &ExecTarget,
        cols: u16,
        rows: u16,
    ) -> Result<(ExecHandle, ExecStream), DockerError> {
        check_target(target)?;
        let token = new_token();
        let body = serde_json::json!({
            "AttachStdin": true,
            "AttachStdout": true,
            "AttachStderr": true,
            "Tty": true,
            "ConsoleSize": [rows, cols],
            "DetachKeys": DETACH_KEYS,
            "Env": ["TERM=xterm-256color", format!("{MARKER}={token}")],
            "User": target.user.as_deref().unwrap_or(""),
            "Cmd": shell_command(target),
        });
        let timed_out = |_| DockerError::Transport("exec: timed out".into());
        let deadline = tokio::time::Instant::now() + self.timeout;
        let id = tokio::time::timeout_at(deadline, self.create_exec(&target.container, &body))
            .await
            .map_err(timed_out)??;
        let handle = ExecHandle {
            id,
            token,
            target: target.clone(),
        };
        let started = tokio::time::timeout_at(deadline, self.start_exec(&handle.id, cols, rows))
            .await
            .map_err(timed_out)
            .flatten();
        match started {
            Ok(stream) => Ok((handle, stream)),
            Err(e) => {
                // Without the daemon's answer the shell may well be running.
                if matches!(e, DockerError::Transport(_)) {
                    let hangup = self.hangup_exec(&handle);
                    let _ = tokio::time::timeout(CONTROL_TIMEOUT, hangup).await;
                }
                Err(e)
            }
        }
    }

    /// `POST /exec/{id}/resize`.
    pub async fn resize_exec(
        &self,
        exec: &ExecHandle,
        cols: u16,
        rows: u16,
    ) -> Result<(), DockerError> {
        let path = self
            .versioned(&format!("/exec/{}/resize?h={rows}&w={cols}", exec.id))
            .await?;
        // Not on the shared connection: a slow request there (disk usage)
        // would hold the resize back.
        self.request_alone(Method::POST, &path, Bytes::new(), CONTROL_TIMEOUT)
            .await
            .map(drop)
    }

    /// Exit code once the shell ended; `None` while it still runs.
    pub async fn exec_exit_code(&self, exec: &ExecHandle) -> Result<Option<i64>, DockerError> {
        let path = self.versioned(&format!("/exec/{}/json", exec.id)).await?;
        let body = self
            .request_alone(Method::GET, &path, Bytes::new(), CONTROL_TIMEOUT)
            .await?;
        let inspect: Inspect = serde_json::from_slice(&body)?;
        Ok(if inspect.running {
            None
        } else {
            inspect.exit_code
        })
    }

    /// Ends a shell whose terminal was closed. The daemon has no call for
    /// it and leaves the process running when its stream closes, so this
    /// sends SIGHUP from inside the container. Best effort: it needs `sh`
    /// and `grep` there, and a PID namespace of the container's own.
    pub async fn hangup_exec(&self, exec: &ExecHandle) -> Result<(), DockerError> {
        let done = self.run_hangup(exec, "sh").await;
        match (&done, exec.target.shell.as_deref()) {
            // No `sh` on the PATH: the chosen shell may be one (`/busybox/sh`).
            // Not first, as it may not read this script (`fish`).
            (Err(DockerError::Api { .. }), Some(shell)) if shell != "sh" => {
                self.run_hangup(exec, shell).await
            }
            _ => done,
        }
    }

    async fn run_hangup(&self, exec: &ExecHandle, shell: &str) -> Result<(), DockerError> {
        let body = serde_json::json!({
            "User": exec.target.user.as_deref().unwrap_or(""),
            "Cmd": [shell, "-c", HANGUP, "sh", exec.token],
        });
        let id = self.create_exec(&exec.target.container, &body).await?;
        let path = self.versioned(&format!("/exec/{id}/start")).await?;
        self.request_alone(
            Method::POST,
            &path,
            Bytes::from_static(br#"{"Detach":true}"#),
            CONTROL_TIMEOUT,
        )
        .await
        .map(drop)
    }

    pub(crate) async fn create_exec(
        &self,
        container: &str,
        body: &serde_json::Value,
    ) -> Result<String, DockerError> {
        let path = self
            .versioned(&format!("/containers/{container}/exec"))
            .await?;
        let answer = self
            .request_alone(
                Method::POST,
                &path,
                Bytes::from(body.to_string()),
                CONTROL_TIMEOUT,
            )
            .await?;
        Ok(serde_json::from_slice::<Created>(&answer)?.id)
    }

    async fn start_exec(&self, id: &str, cols: u16, rows: u16) -> Result<ExecStream, DockerError> {
        let path = self.versioned(&format!("/exec/{id}/start")).await?;
        let failed = |e: hyper::Error| DockerError::Transport(format!("{path}: {e}"));

        let stream = self.connector().connect().await?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
            .await
            .map_err(failed)?;
        tokio::spawn(async move {
            if let Err(e) = connection.with_upgrades().await {
                tracing::debug!("exec connection ended: {e}");
            }
        });

        let body = serde_json::json!({
            "Detach": false,
            "Tty": true,
            "ConsoleSize": [rows, cols],
        });
        let mut req = build_request(&Method::POST, &path, Bytes::from(body.to_string()))?;
        let headers = req.headers_mut();
        headers.insert(
            hyper::header::CONNECTION,
            hyper::header::HeaderValue::from_static("Upgrade"),
        );
        headers.insert(
            hyper::header::UPGRADE,
            hyper::header::HeaderValue::from_static("tcp"),
        );
        let resp = sender.send_request(req).await.map_err(failed)?;
        if resp.status() != StatusCode::SWITCHING_PROTOCOLS {
            read_response(&path, resp).await?;
            return Err(DockerError::Transport(format!(
                "{path}: the daemon did not open a terminal stream"
            )));
        }
        let upgraded = hyper::upgrade::on(resp).await.map_err(failed)?;
        Ok(TokioIo::new(upgraded))
    }
}

/// Refuses targets that could change the API path or are not a shell.
pub fn check_target(target: &ExecTarget) -> Result<(), DockerError> {
    target.validate().map_err(|field| DockerError::Api {
        status: 400,
        message: format!("invalid exec {field}"),
    })
}

fn shell_command(target: &ExecTarget) -> Vec<&str> {
    match &target.shell {
        Some(shell) => vec![shell],
        None => vec!["sh", "-c", AUTO_SHELL],
    }
}

/// Unique among the execs of a container, across app runs.
fn new_token() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    // The final `x` (not a hex digit) keeps one token from being the
    // prefix of another.
    format!("{now:x}-{:x}x", NEXT.fetch_add(1, Ordering::Relaxed))
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::{Arc, Mutex};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixStream;

    use super::*;

    /// Fake daemon: answers by path, then echoes on a hijacked connection.
    #[derive(Clone, Default)]
    struct Daemon {
        seen: Arc<Mutex<Vec<String>>>,
        stopped: bool,
        /// `/exec/e1/start` never answers.
        stuck: bool,
        /// The container has no `sh`.
        no_sh: bool,
    }

    impl Connector for Daemon {
        type Stream = UnixStream;

        async fn connect(&self) -> Result<UnixStream, DockerError> {
            let (client, mut server) =
                UnixStream::pair().map_err(|e| DockerError::Transport(e.to_string()))?;
            let daemon = self.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                loop {
                    let n = server.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let line = req.lines().next().unwrap_or_default().to_owned();
                    daemon.seen.lock().unwrap().push(req);
                    let (status, body) = if line.contains("/version") {
                        ("200 OK", r#"{"Version":"27.3.1","ApiVersion":"1.47"}"#)
                    } else if line.contains("/exec/hangup-sh/start") && daemon.no_sh {
                        (
                            "400 Bad Request",
                            r#"{"message":"exec: \"sh\": not found"}"#,
                        )
                    } else if line.contains("/exec/hangup") {
                        ("200 OK", "")
                    } else if line.contains("/exec/e1/start") && daemon.stuck {
                        std::future::pending().await
                    } else if line.contains("/exec/e1/start") {
                        let head = "HTTP/1.1 101 UPGRADED\r\nConnection: Upgrade\r\nUpgrade: tcp\r\n\r\n/ # ";
                        server.write_all(head.as_bytes()).await.unwrap();
                        while let Ok(n @ 1..) = server.read(&mut buf).await {
                            server.write_all(&buf[..n]).await.unwrap();
                        }
                        return;
                    } else if line.contains("/exec/e1/json") {
                        ("200 OK", r#"{"Running":false,"ExitCode":3}"#)
                    } else if line.contains("/exec/e1/resize") {
                        ("200 OK", "")
                    } else if daemon.stopped {
                        (
                            "409 Conflict",
                            r#"{"message":"container web is not running"}"#,
                        )
                    } else if daemon
                        .seen
                        .lock()
                        .unwrap()
                        .last()
                        .unwrap()
                        .contains("kill -HUP")
                    {
                        if daemon
                            .seen
                            .lock()
                            .unwrap()
                            .last()
                            .unwrap()
                            .contains(r#""Cmd":["sh""#)
                        {
                            ("201 Created", r#"{"Id":"hangup-sh"}"#)
                        } else {
                            ("201 Created", r#"{"Id":"hangup-own"}"#)
                        }
                    } else {
                        ("201 Created", r#"{"Id":"e1"}"#)
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    server.write_all(resp.as_bytes()).await.unwrap();
                }
            });
            Ok(client)
        }
    }

    fn web() -> ExecTarget {
        ExecTarget {
            container: "web".into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn opens_a_raw_stream() {
        let daemon = Daemon::default();
        let docker = HttpDocker::new(daemon.clone());
        let (exec, mut stream) = docker.open_exec(&web(), 100, 30).await.unwrap();

        // Bytes sent right behind the 101 answer are not lost.
        let mut buf = [0u8; 4];
        stream.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"/ # ");
        stream.write_all(b"\x1b[A\xff").await.unwrap();
        stream.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"\x1b[A\xff");

        docker.resize_exec(&exec, 120, 40).await.unwrap();
        assert_eq!(docker.exec_exit_code(&exec).await.unwrap(), Some(3));

        let seen = daemon.seen.lock().unwrap().join("\n");
        assert!(seen.contains("POST /v1.47/containers/web/exec "));
        assert!(seen.contains(r#""ConsoleSize":[30,100]"#));
        assert!(seen.contains("POST /v1.47/exec/e1/resize?h=40&w=120 "));
    }

    #[tokio::test]
    async fn reports_why_the_daemon_refused() {
        let docker = HttpDocker::new(Daemon {
            stopped: true,
            ..Default::default()
        });
        let err = docker.open_exec(&web(), 80, 24).await.err().unwrap();
        assert!(
            matches!(&err, DockerError::Api { status: 409, message } if message.contains("not running")),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn hangs_up_with_sh_before_the_chosen_shell() {
        for (no_sh, own) in [(false, false), (true, true)] {
            let daemon = Daemon {
                no_sh,
                ..Default::default()
            };
            let docker = HttpDocker::new(daemon.clone());
            let target = ExecTarget {
                shell: Some("fish".into()),
                ..web()
            };
            let (exec, _stream) = docker.open_exec(&target, 80, 24).await.unwrap();
            docker.hangup_exec(&exec).await.unwrap();
            let seen = daemon.seen.lock().unwrap().join("\n");
            assert!(seen.contains("/exec/hangup-sh/start"));
            assert_eq!(seen.contains("/exec/hangup-own/start"), own);
        }
    }

    #[tokio::test]
    async fn hangs_up_a_shell_that_opened_too_late() {
        let daemon = Daemon {
            stuck: true,
            ..Default::default()
        };
        let docker = HttpDocker::new(daemon.clone()).with_timeout(Duration::from_millis(200));
        let err = docker.open_exec(&web(), 80, 24).await.err().unwrap();
        assert!(err.to_string().contains("timed out"), "{err}");
        let seen = daemon.seen.lock().unwrap().join("\n");
        assert!(seen.contains("/exec/hangup-sh/start"));
    }

    #[test]
    fn chooses_the_command() {
        assert_eq!(shell_command(&web()), ["sh", "-c", AUTO_SHELL]);
        let zsh = ExecTarget {
            shell: Some("/bin/zsh".into()),
            ..web()
        };
        assert_eq!(shell_command(&zsh), ["/bin/zsh"]);
    }
}
