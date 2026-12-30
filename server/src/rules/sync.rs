//! Keeps the shared rule sets the same on linked machines, for each link
//! it's turned on for (Settings → Machines). The machine that has the link
//! does the asking: it sends its sets, the other folds them into its own and
//! answers with the result, and that's folded in here. So one link carries
//! changes both ways, and being off or out of reach only delays them.
//! Which projects use a set stays each machine's own.

use super::{install, shared};
use crate::peers::Peers;
use std::sync::Arc;
use std::time::Duration;

/// How often to look for changes made on the other machines. One made here
/// goes at once.
const EVERY: Duration = Duration::from_secs(15);
const TIMEOUT: Duration = Duration::from_secs(20);

pub async fn run(peers: Arc<Peers>) {
    let mut changes = shared::changes();
    loop {
        // Before reading the sets, so a change made meanwhile runs it again.
        changes.borrow_and_update();
        for link in peers.sharing_rules() {
            let done = match tokio::time::timeout(TIMEOUT, sync(&peers, &link)).await {
                Ok(done) => done,
                Err(_) => Err("it took too long to answer".into()),
            };
            peers.rules_synced(&link, done.err());
        }
        tokio::select! {
            _ = changes.changed() => {}
            _ = tokio::time::sleep(EVERY) => {}
        }
    }
}

async fn sync(peers: &Peers, link: &str) -> Result<(), String> {
    let mine = tokio::task::spawn_blocking(shared::state).await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:#}"))?;
    let body = serde_json::to_value(mine).map_err(|e| e.to_string())?;
    let theirs: shared::Sets = peers.ask(link, reqwest::Method::POST, "/rule-sync", Some(&body)).await.map_err(|e| e.to_string())?;
    // Turned off, or unlinked, while it answered.
    if !peers.sharing_rules().iter().any(|l| l == link) {
        return Ok(());
    }
    take(theirs).await.map(|_| ()).map_err(|e| format!("{e:#}"))
}

/// Folds another machine's sets into this one's; returns the result.
pub async fn take(theirs: shared::Sets) -> anyhow::Result<shared::Sets> {
    tokio::task::spawn_blocking(move || {
        let (sets, changed) = shared::merge(theirs)?;
        if changed {
            install::ensure_if_needed();
        }
        Ok(sets)
    })
    .await?
}
