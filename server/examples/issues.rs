//! Dev tool: the open issues on a checkout's GitHub repo, or one of them
//! with its conversation. `cargo run --example issues -- <dir> [number]`
//! (read-only).

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let repo = std::path::Path::new(&dir);
    match std::env::args().nth(2) {
        None => {
            let list = nebula_remote::issues::list(repo).await?;
            println!("{} open, as {}", list.total, list.viewer);
            for issue in &list.issues {
                let labels: Vec<&str> = issue.labels.iter().map(|l| l.name.as_str()).collect();
                println!("#{} {} — {} [{}] {} comments", issue.number, issue.title, issue.author, labels.join(", "), issue.comments);
            }
        }
        Some(number) => {
            let number = number.parse()?;
            let issue = nebula_remote::issues::detail(repo, number).await?;
            println!("{}", serde_json::to_string_pretty(&issue)?);
            match nebula_remote::issues::url(repo, number).await {
                Ok(url) => println!("session for: {url}"),
                Err(e) => println!("no session: {e:#}"),
            }
        }
    }
    Ok(())
}
