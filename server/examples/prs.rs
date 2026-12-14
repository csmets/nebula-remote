//! Dev tool: the open pull requests on a checkout's GitHub repo, or one of
//! them with its diff. `cargo run --example prs -- <dir> [number]`
//! (read-only).

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let repo = std::path::Path::new(&dir);
    match std::env::args().nth(2) {
        None => {
            let list = nebula_remote::prs::list(repo).await?;
            println!("{} open, as {}", list.total, list.viewer);
            for pr in &list.prs {
                let asked = pr.requested.map(|r| format!(" [asked: {r}]")).unwrap_or_default();
                println!("#{} {} — {} on {}{asked}", pr.number, pr.title, pr.author, pr.head);
            }
        }
        Some(number) => {
            let number = number.parse()?;
            let pr = nebula_remote::prs::detail(repo, number).await?;
            println!("{}", serde_json::to_string_pretty(&pr)?);
            let target = nebula_remote::prs::target(repo, number).await?;
            println!("session: {} on {}", target.url, target.head);
            for file in nebula_remote::prs::diff(repo, number).await? {
                println!("{} {} +{} -{}", file.status, file.path, file.added, file.removed);
            }
        }
    }
    Ok(())
}
