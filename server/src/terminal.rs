//! The live terminal: a WebSocket bridged to an attachment on a session's
//! PTY. Binary frames carry output to the browser and keystrokes back.
//! Text frames are JSON notices from the server: `hello` (the grid size),
//! `reset` (a full replay follows), `exited`, `dead` (no PTY), `error`.
//!
//! The phone attaches at the PTY's own size, so the desktop's view is left
//! alone — unless it asks to `fit`, which borrows the PTY at the phone's
//! size and hands the old size back when the phone leaves.

use crate::daemon::{self, Connection};
use crate::screen::START_SIZE;
use anyhow::{anyhow, Result};
use axum::extract::ws::{Message, WebSocket};
use nebula_core::{AgentId, ClientRequest, ServerEvent, SessionRef};
use serde_json::json;

pub struct Options {
    /// Start the session when it has no PTY.
    pub start: bool,
    /// Resize the PTY to this `(cols, rows)` while attached.
    pub fit: Option<(u16, u16)>,
}

pub async fn bridge(mut socket: WebSocket, id: AgentId, options: Options) {
    if let Err(e) = run(&mut socket, &id, options).await {
        tracing::warn!(agent = %id, error = %e, "terminal ended");
        let _ = notice(&mut socket, json!({ "type": "error", "message": e.to_string() })).await;
    }
    let _ = socket.send(Message::Close(None)).await;
}

async fn notice(socket: &mut WebSocket, value: serde_json::Value) -> Result<()> {
    socket.send(Message::Text(value.to_string().into())).await?;
    Ok(())
}

async fn run(socket: &mut WebSocket, id: &AgentId, options: Options) -> Result<()> {
    let session = SessionRef::Agent(id.clone());
    let own = match daemon::pty_size(session.clone()).await? {
        Some(size) => size,
        None if options.start => START_SIZE,
        None => return notice(socket, json!({ "type": "dead" })).await,
    };
    let size = options.fit.unwrap_or(own);
    let (mut writer, mut events) = Connection::connect().await?.split();
    writer
        .send(&ClientRequest::Attach { session: session.clone(), from_seq: None, cols: size.0, rows: size.1 })
        .await?;
    notice(socket, json!({ "type": "hello", "cols": size.0, "rows": size.1 })).await?;

    let result: Result<()> = async {
        loop {
            tokio::select! {
                event = events.recv() => match event {
                    Some(ServerEvent::Scrollback { data, .. }) => {
                        notice(socket, json!({ "type": "reset" })).await?;
                        socket.send(Message::Binary(data.into())).await?;
                    }
                    Some(ServerEvent::Output { data, .. }) => socket.send(Message::Binary(data.into())).await?,
                    Some(ServerEvent::SessionExited { .. }) => notice(socket, json!({ "type": "exited" })).await?,
                    Some(ServerEvent::AttachRefused { message, .. }) => return Err(anyhow!("nebula refused: {message}")),
                    Some(_) => {}
                    None => return Err(anyhow!("nebula daemon closed the connection")),
                },
                message = socket.recv() => match message {
                    Some(Ok(Message::Binary(data))) => {
                        writer.send(&ClientRequest::Input { session: session.clone(), data: data.to_vec() }).await?;
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return Ok(()),
                    Some(Ok(_)) => {}
                },
            }
        }
    }
    .await;

    let _ = writer.send(&ClientRequest::Detach { session: session.clone() }).await;
    // Hand a borrowed size back, unless something else has resized it since.
    if size != own && daemon::pty_size(session.clone()).await.ok().flatten() == Some(size) {
        let _ = daemon::send_only(ClientRequest::Resize { session, cols: own.0, rows: own.1 }).await;
    }
    result
}
