//! The small subset of https://docs.discord.com/developers/topics/rpc
//! required for Rich Presence. Local desktop IPC only. No account tokens.
use std::io;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc::UnboundedSender, watch};
use tokio::time::{sleep_until, timeout, Instant};

use super::{Message, Status};

#[cfg(test)]
mod tests;

const WAIT: Duration = Duration::from_secs(4);
const MAX_FRAME: usize = 64 * 1024;
const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;

pub(super) struct Worker {
    pub id: String,
    tx: watch::Sender<Option<Value>>,
    handle: tokio::task::JoinHandle<()>,
}

impl Worker {
    pub fn new(id: &str, output: UnboundedSender<Message>) -> Self {
        let (tx, mut rx) = watch::channel(None);
        let key = id.to_owned();
        let handle = tokio::spawn(async move {
            let report = |state| {
                let _ = output.send(Message::DiscordStatus(key.clone(), state));
            };
            let mut previous = None;
            let mut status = |state| {
                if previous != Some(state) {
                    previous = Some(state);
                    report(state);
                }
            };
            while rx.has_changed().is_ok() {
                let result = match timeout(WAIT, connect()).await {
                    Ok(Ok(stream)) => session(stream, &key, &mut rx, &mut status).await,
                    _ => Err(io::ErrorKind::NotConnected.into()),
                };
                if rx.has_changed().is_err() {
                    break;
                }
                let rejected = result.is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied);
                status(if rejected {
                    Status::Rejected
                } else {
                    Status::Waiting
                });
                // Keep only the latest song while the desktop client is closed.
                let retry = Instant::now() + Duration::from_secs(if rejected { 60 } else { 10 });
                loop {
                    tokio::select! {
                        _ = sleep_until(retry) => break,
                        changed = rx.changed() => if changed.is_err() { return; },
                    }
                }
            }
        });
        Self {
            id: id.into(),
            tx,
            handle,
        }
    }

    /// Observe the dispatcher's output without opening a pipe.
    #[cfg(test)]
    pub(super) fn simulated(id: &str) -> (Self, watch::Receiver<Option<Value>>) {
        let (tx, rx) = watch::channel(None);
        (
            Self {
                id: id.to_owned(),
                tx,
                handle: tokio::spawn(async {}),
            },
            rx,
        )
    }

    pub fn publish(&self, value: Option<Value>) {
        self.tx.send_replace(value);
    }

    pub async fn shutdown(self) {
        drop(self.tx);
        let _ = timeout(Duration::from_millis(250), self.handle).await;
    }
}

#[cfg(windows)]
async fn connect() -> io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    use tokio::net::windows::named_pipe::ClientOptions;
    for n in 0..10 {
        if let Ok(pipe) = ClientOptions::new().open(format!(r"\\?\pipe\discord-ipc-{n}")) {
            return Ok(pipe);
        }
    }
    Err(io::ErrorKind::NotConnected.into())
}

#[cfg(unix)]
async fn connect() -> io::Result<tokio::net::UnixStream> {
    use std::path::PathBuf;
    let dirs = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .chain([PathBuf::from("/tmp")]);
    for dir in dirs.filter(|dir| dir.is_absolute()) {
        for n in 0..10 {
            let path = dir.join(format!("discord-ipc-{n}"));
            if let Ok(stream) = tokio::net::UnixStream::connect(path).await {
                return Ok(stream);
            }
        }
    }
    Err(io::ErrorKind::NotConnected.into())
}

async fn send(writer: &mut (impl AsyncWrite + Unpin), op: u32, data: &Value) -> io::Result<()> {
    // Keep the header with its body, including on message-mode pipes.
    let mut frame = Vec::with_capacity(512);
    frame.extend_from_slice(&op.to_le_bytes());
    frame.extend_from_slice(&[0; 4]);
    serde_json::to_writer(&mut frame, data)?;
    let size = frame.len() - 8;
    if size > MAX_FRAME {
        return Err(io::ErrorKind::InvalidData.into());
    }
    frame[4..8].copy_from_slice(&(size as u32).to_le_bytes());
    timeout(WAIT, async {
        writer.write_all(&frame).await?;
        writer.flush().await
    })
    .await?
}

async fn receive(reader: &mut (impl AsyncRead + Unpin)) -> io::Result<(u32, Value)> {
    let op = reader.read_u32_le().await?;
    let size = reader.read_u32_le().await? as usize;
    if size > MAX_FRAME {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes).await?;
    Ok((op, serde_json::from_slice(&bytes)?))
}

fn command(nonce: u64, activity: &Option<Value>) -> Value {
    json!({"cmd":"SET_ACTIVITY", "args":{"pid":std::process::id(), "activity":activity}, "nonce":nonce.to_string()})
}

async fn session(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    id: &str,
    rx: &mut watch::Receiver<Option<Value>>,
    mut status: impl FnMut(Status),
) -> io::Result<()> {
    send(&mut stream, HANDSHAKE, &json!({"v":1,"client_id":id})).await?;
    let (op, hello) = timeout(WAIT, receive(&mut stream)).await??;
    if op != FRAME || hello["cmd"] != "DISPATCH" || hello["evt"] != "READY" {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if rx.has_changed().is_err() {
        return Ok(());
    }
    status(Status::Ready);
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut desired = rx.borrow_and_update().clone();
    let mut sent = None;
    let mut nonce = 0_u64;
    let mut pending = false;
    let mut next = Instant::now();
    let mut deadline = next;

    loop {
        // Keep the read future across watch updates. Dropping a partially
        // read frame would lose the boundary between two responses.
        let incoming = receive(&mut reader);
        tokio::pin!(incoming);
        loop {
            let clear = desired.is_none();
            tokio::select! {
                biased;
                change = rx.changed() => {
                    if change.is_err() {
                        if sent.is_some() {
                            send(&mut writer, FRAME, &command(nonce + 1, &None)).await?;
                        }
                        return Ok(());
                    }
                    desired = rx.borrow_and_update().clone();
                }
                result = &mut incoming => {
                    let (op, data) = result?;
                    match op {
                        PING => send(&mut writer, PONG, &data).await?,
                        CLOSE => return Err(io::ErrorKind::ConnectionAborted.into()),
                        FRAME if pending && data["nonce"].as_str().and_then(|n| n.parse::<u64>().ok()) == Some(nonce) => {
                            if data["evt"] == "ERROR" || data["cmd"] != "SET_ACTIVITY" {
                                return Err(io::ErrorKind::PermissionDenied.into());
                            }
                            pending = false;
                            status(if sent.is_some() {Status::Sharing} else {Status::Ready});
                        }
                        _ => {}
                    }
                    break;
                }
                _ = sleep_until(deadline), if pending => return Err(io::ErrorKind::TimedOut.into()),
                _ = sleep_until(if clear {Instant::now()} else {next}),
                    if desired != sent && (!pending || clear) => {
                    nonce += 1;
                    send(&mut writer, FRAME, &command(nonce, &desired)).await?;
                    sent.clone_from(&desired);
                    pending = true;
                    deadline = Instant::now() + WAIT;
                    // Coalesce rapid skips and seeks. Clearing is immediate.
                    next = Instant::now() + Duration::from_secs(4);
                }
            }
        }
    }
}
