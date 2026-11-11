//! Dev tool: count OSC 9;4 progress reports in each live session's recent
//! output (read-only: `TailOutput`, no attach).
use nebula_core::{ClientRequest, ServerEvent, SessionRef};
use nebula_remote::daemon::rpc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let sessions = rpc(ClientRequest::ListSessions { req_id: 1 }, Some(1), |e| match e {
        ServerEvent::SessionList { sessions, .. } => Some(sessions),
        _ => None,
    })
    .await?;
    for s in sessions.iter().filter(|s| s.alive) {
        let req = ClientRequest::TailOutput { req_id: 2, session: s.session.clone(), max_bytes: 65536, after_seq: None };
        let tail = rpc(req, Some(2), |e| match e {
            ServerEvent::OutputTail { tail, .. } => Some(tail),
            _ => None,
        })
        .await?;
        let data = tail.map(|t| t.data).unwrap_or_default();
        let count = data.windows(5).filter(|w| w == b"\x1b]9;4").count();
        let SessionRef::Agent(_) = &s.session else { continue };
        println!("{:<40} {:>6} bytes  {count} progress reports", s.name, data.len());
    }
    Ok(())
}
