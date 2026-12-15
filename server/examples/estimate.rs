//! Dev tool: how well turn estimates match what really happened. Takes a
//! project's latest timed turns from its transcripts, sizes each from only
//! the history before it, and compares. Spends one small-model call a turn.
//!
//! cargo run --example estimate -- ~/projects/nebula-remote [turns]
//!
//! With `--live`, sizes what the sessions working right now were asked, as
//! the server does (read-only: a snapshot, no attach).
use nebula_core::{AgentStatus, ClientRequest, ServerEvent};
use nebula_remote::daemon::Connection;
use nebula_remote::estimate::{estimate, project_history, prompt_in, Ask, Size};
use nebula_remote::transcript::Transcripts;
use std::path::PathBuf;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().map(String::as_str) == Some("--live") {
        return live().await;
    }
    let repo = PathBuf::from(args.next().expect("usage: estimate <repo path> [turns] | --live"));
    let count: usize = args.next().map(|n| n.parse()).transpose()?.unwrap_or(30);
    let history = project_history(&repo, &[]);
    let project = repo.file_name().unwrap().to_string_lossy().into_owned();
    println!("{} timed turns on record; sizing the last {count}", history.len());

    let tests: Vec<_> = history.iter().rev().take(count).rev().cloned().collect();
    let mut jobs = tokio::task::JoinSet::new();
    let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(4));
    for (i, turn) in tests.iter().cloned().enumerate() {
        let history = history.clone();
        let project = project.clone();
        let gate = gate.clone();
        jobs.spawn(async move {
            let _slot = gate.acquire().await;
            let ask = Ask { project, branch: "?".into(), prompt: turn.prompt.clone(), before: turn.before.clone(), earlier: vec![] };
            (i, estimate(&ask, &history, turn.at).await)
        });
    }
    let mut guesses: Vec<Option<anyhow::Result<Size>>> = (0..tests.len()).map(|_| None).collect();
    while let Some(done) = jobs.join_next().await {
        let (i, guess) = done?;
        guesses[i] = Some(guess);
    }

    let (mut exact, mut near, mut sized) = (0, 0, 0);
    let mut grid = [[0usize; 4]; 4];
    for (turn, guess) in tests.iter().zip(guesses) {
        let actual = Size::of_secs(turn.secs);
        let line: String = turn.prompt.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(70).collect();
        match guess.unwrap() {
            Ok(size) => {
                sized += 1;
                exact += (size == actual) as usize;
                near += ((size as i32 - actual as i32).abs() <= 1) as usize;
                grid[actual as usize][size as usize] += 1;
                let mark = if size == actual { "✓" } else { " " };
                println!("{mark} guessed {:<6} took {:<6} {:>4} min  {line}", size.word(), actual.word(), turn.secs / 60);
            }
            Err(e) => println!("! {e:#}  {line}"),
        }
    }
    println!("\nexact {exact}/{sized}, within one size {near}/{sized}");
    println!("rows: actual, columns: guessed (quick short medium long)");
    for (size, row) in Size::ALL.iter().zip(grid) {
        println!("{:<7}{:?}", size.word(), row);
    }
    // What always guessing the project's most common size would score.
    let mut counts = [0usize; 4];
    for t in &tests {
        counts[Size::of_secs(t.secs) as usize] += 1;
    }
    let most = counts.iter().max().unwrap();
    println!("always guessing the most common size: {most}/{}", tests.len());
    Ok(())
}

async fn live() -> anyhow::Result<()> {
    let mut conn = Connection::connect().await?;
    conn.send(&ClientRequest::Subscribe).await?;
    let (projects, worktrees, agents) = loop {
        if let ServerEvent::Snapshot { projects, worktrees, agents, .. } = conn.recv().await? {
            break (projects, worktrees, agents);
        }
    };
    let transcripts = Transcripts::default();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as i64;
    for a in agents.iter().filter(|a| !a.archived && a.status == AgentStatus::Running) {
        let Some(prompt) = a.recent_prompts.last() else { continue };
        let Some(w) = worktrees.iter().find(|w| w.id == a.worktree_id) else { continue };
        let Some(p) = projects.iter().find(|p| p.id == w.project_id) else { continue };
        let paths: Vec<PathBuf> = worktrees.iter().filter(|x| x.project_id == p.id).map(|x| x.path.clone()).collect();
        let mut ask = Ask {
            project: p.name.clone(),
            branch: w.branch.clone(),
            prompt: prompt.text.clone(),
            before: None,
            earlier: a.recent_prompts[..a.recent_prompts.len() - 1].iter().map(|p| p.text.clone()).collect(),
        };
        if let Some(c) = a.session_id.as_deref().and_then(|s| transcripts.read(s)) {
            let (full, before) = prompt_in(&c.items, &ask.prompt);
            ask.prompt = full.unwrap_or(ask.prompt);
            ask.before = before;
        }
        let history = project_history(&p.repo_path, &paths);
        let started = std::time::Instant::now();
        let size = estimate(&ask, &history, prompt.submitted_at).await;
        let line: String = ask.prompt.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(70).collect();
        println!(
            "{} / {} · {} · {} past turns · working {} min · {:?} in {:.1}s\n   {line}\n   before: {}",
            p.name,
            w.branch,
            a.name,
            history.len(),
            (now - prompt.submitted_at) / 60_000,
            size.map(|s| s.word()),
            started.elapsed().as_secs_f32(),
            ask.before.as_deref().map(|b| b.chars().take(80).collect::<String>()).unwrap_or_default().replace('\n', " "),
        );
    }
    Ok(())
}
