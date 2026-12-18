//! The live terminal: a WebSocket bridged to an attachment on a PTY — an
//! agent's session, or a shell nebula keeps open in a checkout. Binary
//! frames carry output to the browser and keystrokes back. Text frames from
//! the server are JSON notices: `hello` (the grid size), `reset` (a full
//! replay follows), `exited`, `dead` (no PTY), `error`. The browser may send
//! one text frame of its own, `{"type":"resize","cols":..,"rows":..}`, while
//! it fits.
//!
//! The phone attaches at the PTY's own size, so the desktop's view is left
//! alone — unless it asks to `fit`, which borrows the PTY at the phone's
//! size and hands the old size back when the phone leaves.

use crate::daemon::{self, Connection};
use crate::screen::START_SIZE;
use anyhow::{anyhow, Result};
use axum::extract::ws::{Message, WebSocket};
use nebula_core::{ClientRequest, ServerEvent, SessionRef};
use serde::Deserialize;
use serde_json::json;

pub struct Options {
    /// Start the session when it has no PTY.
    pub start: bool,
    /// Resize the PTY to this `(cols, rows)` while attached.
    pub fit: Option<(u16, u16)>,
}

/// The one thing the browser says in text: the grid it now fits.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum FromBrowser {
    Resize { cols: u16, rows: u16 },
}

/// The sizes a fitted grid may take, as the API accepts them.
pub fn sane_size(cols: u16, rows: u16) -> bool {
    (20..=400).contains(&cols) && (8..=200).contains(&rows)
}

pub async fn bridge(mut socket: WebSocket, session: SessionRef, options: Options) {
    if let Err(e) = run(&mut socket, session.clone(), options).await {
        tracing::warn!(session = ?session, error = %e, "terminal ended");
        let _ = notice(&mut socket, json!({ "type": "error", "message": e.to_string() })).await;
    }
    let _ = socket.send(Message::Close(None)).await;
}

async fn notice(socket: &mut WebSocket, value: serde_json::Value) -> Result<()> {
    socket.send(Message::Text(value.to_string().into())).await?;
    Ok(())
}

async fn run(socket: &mut WebSocket, session: SessionRef, options: Options) -> Result<()> {
    let own = match daemon::pty_size(session.clone()).await? {
        Some(size) => size,
        // Started here, at the size it's wanted: nothing to hand back.
        None if options.start => options.fit.unwrap_or(START_SIZE),
        None => return notice(socket, json!({ "type": "dead" })).await,
    };
    let mut size = options.fit.unwrap_or(own);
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
                    // Only a fitted grid follows its pane; the PTY's own size is left alone.
                    Some(Ok(Message::Text(text))) if options.fit.is_some() => {
                        if let Ok(FromBrowser::Resize { cols, rows }) = serde_json::from_str(&text) {
                            if sane_size(cols, rows) && (cols, rows) != size {
                                size = (cols, rows);
                                writer.send(&ClientRequest::Resize { session: session.clone(), cols, rows }).await?;
                            }
                        }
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
