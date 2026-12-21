//! Interactive login shell on a PTY (the server's SSH terminal).

use russh::client;
use russh::{ChannelMsg, ChannelReadHalf, ChannelWriteHalf, Pty, Sig};

use crate::SshError;

/// Terminal size in character cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PtySize {
    pub cols: u16,
    pub rows: u16,
}

impl PtySize {
    /// Clamps to a sane range: some servers reject 0 or huge sizes.
    pub fn clamped(cols: u16, rows: u16) -> Self {
        Self {
            cols: cols.clamp(2, 1000),
            rows: rows.clamp(1, 1000),
        }
    }
}

/// What the remote shell sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellEvent {
    /// Terminal output (stdout and stderr share the PTY).
    Output(Vec<u8>),
    /// The shell exited with this status.
    Exit(u32),
    /// The shell was killed by a signal.
    Signal(String),
    /// The server refused the PTY or shell request.
    Refused,
}

/// Reading side of a shell channel.
pub struct ShellReader {
    half: ChannelReadHalf,
}

impl ShellReader {
    /// The next event, or `None` once the channel is closed.
    pub async fn next(&mut self) -> Option<ShellEvent> {
        loop {
            let msg = self.half.wait().await?;
            return Some(match msg {
                ChannelMsg::Data { data } => ShellEvent::Output(data.to_vec()),
                ChannelMsg::ExtendedData { data, .. } => ShellEvent::Output(data.to_vec()),
                ChannelMsg::ExitStatus { exit_status } => ShellEvent::Exit(exit_status),
                ChannelMsg::ExitSignal { signal_name, .. } => {
                    ShellEvent::Signal(format_signal(signal_name))
                }
                ChannelMsg::Failure => ShellEvent::Refused,
                ChannelMsg::Close => return None,
                _ => continue,
            });
        }
    }
}

/// Writing side of a shell channel: keystrokes, resizes, close.
pub struct ShellWriter {
    half: ChannelWriteHalf<client::Msg>,
}

impl ShellWriter {
    pub async fn write(&self, bytes: Vec<u8>) -> Result<(), SshError> {
        self.half
            .data_bytes(bytes)
            .await
            .map_err(|e| SshError::Channel(format!("shell input: {e}")))
    }

    pub async fn resize(&self, size: PtySize) -> Result<(), SshError> {
        self.half
            .window_change(size.cols.into(), size.rows.into(), 0, 0)
            .await
            .map_err(|e| SshError::Channel(format!("shell resize: {e}")))
    }

    pub async fn close(&self) {
        let _ = self.half.eof().await;
        let _ = self.half.close().await;
    }
}

/// Terminal modes sent with the PTY request: UTF-8 input, echo on.
const MODES: &[(Pty, u32)] = &[(Pty::IUTF8, 1), (Pty::ECHO, 1)];

pub(crate) async fn open(
    handle: &client::Handle<impl client::Handler>,
    size: PtySize,
) -> Result<(ShellReader, ShellWriter), SshError> {
    let channel = handle
        .channel_open_session()
        .await
        .map_err(|e| SshError::Channel(e.to_string()))?;
    channel
        .request_pty(
            true,
            "xterm-256color",
            size.cols.into(),
            size.rows.into(),
            0,
            0,
            MODES,
        )
        .await
        .map_err(|e| SshError::Channel(format!("pty: {e}")))?;
    channel
        .request_shell(true)
        .await
        .map_err(|e| SshError::Channel(format!("shell: {e}")))?;
    let (read, write) = channel.split();
    Ok((ShellReader { half: read }, ShellWriter { half: write }))
}

/// Human-readable signal name (strips the `Custom(...)` wrapper).
fn format_signal(sig: Sig) -> String {
    match sig {
        Sig::Custom(name) => name,
        other => format!("{other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_clamped() {
        assert_eq!(PtySize::clamped(0, 0), PtySize { cols: 2, rows: 1 });
        assert_eq!(PtySize::clamped(80, 24), PtySize { cols: 80, rows: 24 });
        assert_eq!(
            PtySize::clamped(5000, 5000),
            PtySize {
                cols: 1000,
                rows: 1000
            }
        );
    }

    #[test]
    fn signal_names_are_clean() {
        assert_eq!(format_signal(Sig::KILL), "KILL");
        assert_eq!(format_signal(Sig::Custom("USR2".into())), "USR2");
    }
}
