//! Dev tool: the pull request for the branch checked out in a directory.
//! `cargo run --example pr -- <dir>` (read-only).

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let pr = nebula_remote::changes::pull_request(std::path::Path::new(&dir)).await?;
    println!("{}", serde_json::to_string_pretty(&pr)?);
    Ok(())
}
