//! One forwarded TCP connection (`direct-tcpip`, like `ssh -L`).

use std::future::Future;
use std::time::Duration;

use russh::{Channel, ChannelMsg, client};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{Notify, mpsc};

/// Messages (up to 32 KiB each) kept for a local program that reads slowly.
const QUEUE: usize = 256;
/// How long that queue may stay full. russh grants the server more window
/// before we read, so a program that stops reading would end up blocking every
/// other channel of the session: its connection is cut instead.
const STALL_TIMEOUT: Duration = Duration::from_secs(10);

/// Why a forwarded connection ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunnelEnd {
    /// One of the two programs closed it, or the caller asked to stop.
    Closed,
    /// The local program stopped reading while data kept coming.
    Stalled,
    /// The SSH session dropped.
    Lost,
}

/// An open channel to the target, not yet tied to a local connection.
pub struct Tunnel {
    pub(crate) channel: Channel<client::Msg>,
}

impl Tunnel {
    /// Copies both ways until either side is done or `stop` resolves. Unless
    /// the connection ended cleanly, `local` is reset, so the program does not
    /// take half an answer for a whole one.
    pub async fn run(self, mut local: TcpStream, stop: impl Future<Output = ()>) -> TunnelEnd {
        let (mut read, write) = self.channel.split();
        let (mut local_read, mut local_write) = local.split();
        let (queue, mut queued) = mpsc::channel(QUEUE);
        let sent_all = Notify::new();

        let send = async {
            let mut buf = vec![0; 32 * 1024];
            loop {
                match local_read.read(&mut buf).await {
                    Ok(0) => break,
                    Ok(n) if write.data_bytes(buf[..n].to_vec()).await.is_err() => {
                        return TunnelEnd::Lost;
                    }
                    Ok(_) => {}
                    Err(_) => return TunnelEnd::Closed,
                }
            }
            let _ = write.eof().await;
            sent_all.notify_one();
            // The target may still be answering: `receive` decides.
            std::future::pending().await
        };
        let receive = async {
            // Dropped at the target's EOF, which lets `deliver` finish.
            let mut queue = Some(queue);
            loop {
                let msg = tokio::select! {
                    msg = read.wait() => msg,
                    () = sent_all.notified(), if queue.is_none() => return Ok(()),
                };
                match (msg, &queue) {
                    (Some(ChannelMsg::Data { data }), Some(q)) => {
                        match q.send_timeout(data, STALL_TIMEOUT).await {
                            Ok(()) => {}
                            Err(mpsc::error::SendTimeoutError::Timeout(_)) => {
                                return Err(TunnelEnd::Stalled);
                            }
                            Err(mpsc::error::SendTimeoutError::Closed(_)) => {
                                return Err(TunnelEnd::Closed);
                            }
                        }
                    }
                    (Some(ChannelMsg::Eof), _) => queue = None,
                    (Some(ChannelMsg::Close), _) => return Ok(()),
                    (None, None) => return Ok(()),
                    (None, Some(_)) => return Err(TunnelEnd::Lost),
                    _ => {}
                }
            }
        };
        let deliver = async {
            while let Some(data) = queued.recv().await {
                if local_write.write_all(&data).await.is_err() {
                    return Err(TunnelEnd::Closed);
                }
            }
            let _ = local_write.shutdown().await;
            Ok(())
        };

        let end = tokio::select! {
            end = send => Err(end),
            end = async { tokio::try_join!(receive, deliver).map(drop) } => end,
            () = stop => Err(TunnelEnd::Closed),
        };
        let _ = write.close().await;
        match end {
            Ok(()) => TunnelEnd::Closed,
            Err(why) => {
                reset(&local);
                why
            }
        }
    }
}

/// Makes closing `stream` look like a failure to the program behind it.
pub fn reset(stream: &TcpStream) {
    let _ = stream.set_zero_linger();
}
