//! A client of the nebula daemon, on the same socket and protocol the TUI uses.

use anyhow::{bail, Context, Result};
use nebula_core::codec::{read_frame, write_frame};
use nebula_core::{
    paths, Agent, ClientRequest, Project, ServerEvent, SessionRef, Worktree,
    MIN_COMPATIBLE_PROTOCOL, PROTOCOL_VERSION,
};
use std::time::Duration;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::UnixStream;
use tokio::sync::mpsc;

pub struct Connection {
    reader: OwnedReadHalf,
    writer: OwnedWriteHalf,
    pub daemon_pid: u32,
    pub daemon_protocol: u32,
}

impl Connection {
    /// Connects and completes the handshake. A daemon whose protocol this
    /// build can't speak is an error naming the fix.
    pub async fn connect() -> Result<Self> {
        let path = paths::socket_path();
        let stream = UnixStream::connect(&path).await.with_context(|| {
            format!("no nebula daemon at {} (start `nebula` once)", path.display())
        })?;
        let (reader, writer) = stream.into_split();
        let mut conn = Self {
            reader,
            writer,
            daemon_pid: 0,
            daemon_protocol: 0,
        };
        conn.send(&ClientRequest::Hello {
            protocol_version: PROTOCOL_VERSION,
        })
        .await?;
        match conn.recv().await? {
            ServerEvent::HelloOk {
                protocol_version,
                daemon_pid,
            } if protocol_version >= MIN_COMPATIBLE_PROTOCOL => {
                conn.daemon_pid = daemon_pid;
                conn.daemon_protocol = protocol_version;
                Ok(conn)
            }
            ServerEvent::HelloOk {
                protocol_version, ..
            }
            | ServerEvent::Incompatible {
                daemon_protocol_version: protocol_version,
            } => bail!(
                "nebula daemon speaks protocol {protocol_version}, this build speaks \
                 {MIN_COMPATIBLE_PROTOCOL}..={PROTOCOL_VERSION}; run `make sync-nebula`"
            ),
            other => bail!("unexpected handshake reply: {other:?}"),
        }
    }

    pub async fn send(&mut self, req: &ClientRequest) -> Result<()> {
        write_frame(&mut self.writer, req).await?;
        Ok(())
    }

    pub async fn recv(&mut self) -> Result<ServerEvent> {
        read_frame(&mut self.reader)
            .await?
            .context("nebula daemon closed the connection")
    }

    /// Hands reading to a task, so events can be awaited with a timeout or
    /// beside other work (cancelling a frame read midway would lose the
    /// framing). The receiver closes when the connection does.
    pub fn split(self) -> (Writer, mpsc::Receiver<ServerEvent>) {
        let (tx, rx) = mpsc::channel(256);
        let mut reader = self.reader;
        tokio::spawn(async move {
            while let Ok(Some(event)) = read_frame(&mut reader).await {
                if tx.send(event).await.is_err() {
                    break;
                }
            }
        });
        (Writer(self.writer), rx)
    }
}

pub struct Writer(OwnedWriteHalf);

impl Writer {
    pub async fn send(&mut self, req: &ClientRequest) -> Result<()> {
        write_frame(&mut self.0, req).await?;
        Ok(())
    }
}

const RPC_TIMEOUT: Duration = Duration::from_secs(10);

/// One request on a connection of its own, as the `nebula` CLI does it:
/// returns the first event `reply` accepts. An `Error` aimed at the request
/// fails it.
pub async fn rpc<T>(
    req: ClientRequest,
    req_id: Option<u64>,
    reply: impl FnMut(ServerEvent) -> Option<T>,
) -> Result<T> {
    rpc_for(req, req_id, RPC_TIMEOUT, reply).await
}

/// [`rpc`] for requests that take longer, such as cutting a worktree.
pub async fn rpc_for<T>(
    req: ClientRequest,
    req_id: Option<u64>,
    timeout: Duration,
    mut reply: impl FnMut(ServerEvent) -> Option<T>,
) -> Result<T> {
    tokio::time::timeout(timeout, async {
        let mut conn = Connection::connect().await?;
        conn.send(&req).await?;
        loop {
            match conn.recv().await? {
                ServerEvent::Error {
                    req_id: id,
                    message,
                } if id.is_none() || id == req_id => bail!("nebula: {message}"),
                event => {
                    if let Some(out) = reply(event) {
                        return Ok(out);
                    }
                }
            }
        }
    })
    .await
    .context("nebula daemon did not answer")?
}

/// Sends a request that has no reply.
pub async fn send_only(req: ClientRequest) -> Result<()> {
    Connection::connect().await?.send(&req).await
}

/// Sends an entity request and waits for its `Ack`.
pub async fn acked(req: ClientRequest, req_id: u64) -> Result<()> {
    rpc(req, Some(req_id), |event| match event {
        ServerEvent::Ack { req_id: id, .. } if id == req_id => Some(()),
        _ => None,
    })
    .await
}

/// A live session's PTY size, or None when it has no PTY.
pub async fn pty_size(session: SessionRef) -> Result<Option<(u16, u16)>> {
    let req = ClientRequest::TailOutput { req_id: 1, session, max_bytes: 0, after_seq: None };
    rpc(req, Some(1), |event| match event {
        ServerEvent::OutputTail { tail, .. } => Some(tail.map(|t| (t.cols, t.rows))),
        _ => None,
    })
    .await
}

/// The daemon's current agent rows. Status deltas don't carry a session's
/// Claude session id, so a fresh read is how a new or `/clear`ed session's
/// transcript is found.
pub async fn agents() -> Result<Vec<Agent>> {
    Ok(snapshot().await?.2)
}

/// The daemon's whole tree, as a client sees it on connect.
pub async fn snapshot() -> Result<(Vec<Project>, Vec<Worktree>, Vec<Agent>)> {
    rpc(ClientRequest::Subscribe, None, |event| match event {
        ServerEvent::Snapshot { projects, worktrees, agents, .. } => Some((projects, worktrees, agents)),
        _ => None,
    })
    .await
}
