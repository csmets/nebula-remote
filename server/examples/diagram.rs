//! Dev tool: draws a diagram of a checkout's uncommitted changes, as the
//! phone's "How it works" does, and prints it.
//! `cargo run --example diagram -- <dir>` (runs Claude Code, read-only).

use nebula_remote::{changes, diagram};
use std::path::PathBuf;
use std::time::Duration;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let dir = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".".into()));
    let changes = changes::read(&dir, &dir, changes::Scope::Uncommitted, None).await?;
    eprintln!("{} files, fingerprint {}", changes.files.len(), changes.fingerprint);
    let started = diagram::start("dev", "uncommitted", dir, changes, false);
    eprintln!("{}", started.state);
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let d = diagram::get("dev", "uncommitted").expect("started");
        if d.state != "running" {
            println!("{}", serde_json::to_string_pretty(&d)?);
            return Ok(());
        }
    }
}
