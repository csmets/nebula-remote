//! A worktree's changes explained with Mermaid diagrams, drawn by Claude
//! Code run headless in the worktree. Drawing takes a while, so it runs as a
//! job the phone starts and then polls: leaving the page doesn't stop it,
//! and coming back shows what it drew.

use crate::changes::{Changes, FileDiff};
use anyhow::{bail, Context, Result};
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::task::AbortHandle;

/// How long Claude gets to draw.
const TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Patch bytes Claude is handed; past it, files come as their names only
/// and Claude reads what it needs.
const PATCH_BYTES: usize = 200_000;
/// What Claude says when it fails, kept for the error shown.
const STDERR_BYTES: usize = 2_000;

#[derive(Clone, Serialize)]
pub struct Diagram {
    /// running, done or failed.
    pub state: &'static str,
    /// The changes it was drawn from (see [`Changes::fingerprint`]).
    pub fingerprint: String,
    /// Epoch ms.
    pub started_at: i64,
    pub finished_at: Option<i64>,
    /// A short summary and the diagrams, as Markdown with ```mermaid blocks.
    pub markdown: Option<String>,
    pub error: Option<String>,
}

struct Job {
    diagram: Diagram,
    /// Which start this is, so a replaced run can't write over its successor.
    run: u64,
    task: Option<AbortHandle>,
}

/// One job per worktree and scope.
static JOBS: LazyLock<Mutex<HashMap<String, Job>>> = LazyLock::new(Default::default);
static RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn key(worktree_id: &str, scope: &str) -> String {
    format!("{worktree_id}:{scope}")
}

/// The last diagram drawn, or being drawn, for a worktree's scope.
pub fn get(worktree_id: &str, scope: &str) -> Option<Diagram> {
    JOBS.lock().get(&key(worktree_id, scope)).map(|j| j.diagram.clone())
}

/// Starts drawing `changes`, unless the diagram for them is drawn or being
/// drawn already (`redraw` draws a finished one again). Whatever ran for
/// older changes is stopped.
pub fn start(worktree_id: &str, scope: &str, worktree: PathBuf, changes: Changes, redraw: bool) -> Diagram {
    let key = key(worktree_id, scope);
    let mut jobs = JOBS.lock();
    if let Some(job) = jobs.get(&key) {
        let same = job.diagram.fingerprint == changes.fingerprint;
        if same && (job.diagram.state == "running" || (job.diagram.state == "done" && !redraw)) {
            return job.diagram.clone();
        }
        if let Some(task) = &job.task {
            task.abort();
        }
    }
    let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let diagram = Diagram {
        state: "running",
        fingerprint: changes.fingerprint.clone(),
        started_at: now_ms(),
        finished_at: None,
        markdown: None,
        error: None,
    };
    let task_key = key.clone();
    let task = tokio::spawn(async move {
        let outcome = draw(&worktree, &changes).await;
        let mut jobs = JOBS.lock();
        let Some(job) = jobs.get_mut(&task_key).filter(|j| j.run == run) else { return };
        job.task = None;
        job.diagram.finished_at = Some(now_ms());
        match outcome {
            Ok(markdown) => {
                job.diagram.state = "done";
                job.diagram.markdown = Some(markdown);
            }
            Err(e) => {
                tracing::warn!(key = %task_key, "drawing a diagram failed: {e:#}");
                job.diagram.state = "failed";
                job.diagram.error = Some(format!("{e:#}"));
            }
        }
    });
    jobs.insert(key, Job { diagram: diagram.clone(), run, task: Some(task.abort_handle()) });
    diagram
}

/// Forgets a worktree's diagrams, stopping any being drawn.
pub fn forget(worktree_id: &str) {
    let prefix = format!("{worktree_id}:");
    JOBS.lock().retain(|k, job| {
        let keep = !k.starts_with(&prefix);
        if !keep {
            if let Some(task) = &job.task {
                task.abort();
            }
        }
        keep
    });
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

/// `$NEBULA_REMOTE_CLAUDE`, else whatever PATH finds.
pub fn claude_command() -> PathBuf {
    std::env::var_os("NEBULA_REMOTE_CLAUDE")
        .filter(|c| !c.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| "claude".into())
}

/// `$NEBULA_REMOTE_DIAGRAM_MODEL`, else Sonnet: quick, and good at this.
fn model() -> String {
    std::env::var("NEBULA_REMOTE_DIAGRAM_MODEL")
        .ok()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| "sonnet".into())
}

const PROMPT: &str = r#"Standard input holds a change to the code in this directory: its commits, then a patch per file. Help a reviewer understand how the change works by explaining it with Mermaid diagrams. They read your answer on a phone.

You may read the surrounding code (Read, Grep, Glob) where the patch alone doesn't show how the pieces connect, but keep it brief.

Answer with Markdown only, nothing before or after it:
1. A summary of 2 to 4 sentences: what the change does and the main idea of how.
2. Then 1 to 3 sections, one per aspect worth seeing (a request's path through the code, data or state flow, how components or types now relate, a state machine). Each section is a `### ` heading, one or two sentences, and one ```mermaid block. Pick the diagram type that fits: flowchart, sequenceDiagram, classDiagram, stateDiagram-v2 or erDiagram. Make clear which parts are new or changed, for instance by saying "(new)" in a label.

The diagrams must parse with Mermaid 11. To keep them valid:
- Put every flowchart node label in double quotes: A["label"], B{"question?"}. Edge labels too: A -->|"label"| B.
- Never use double quotes, backticks, semicolons or `#` inside a label or message. Use single quotes if needed.
- Node ids are plain letters and digits, never a keyword like end, graph or subgraph.
- In sequenceDiagram, declare participants with short ids and unquoted aliases: participant W as Web app. Keep messages short.
- Keep each diagram to about 15 nodes or fewer, prefer `flowchart TD` (it fits a phone better than LR), and name real functions, files and endpoints from the change.
- Never use `click` lines or links: the diagram must not lead anywhere outside it.

Link the boxes to the code, so a tap on one opens it. Inside each ```mermaid block, after the diagram's last line and before the closing ```, add one comment line per box (a node, participant, class, state or entity) that stands for code in one file of this directory:
%% file <id> <path>:<line>
where <id> is the box's id as the diagram declares it, <path> is relative to this directory (src/api.rs, not ./ or an absolute path), and <line> is where that code starts in the file as it is now (Grep finds it). Leave off :<line> when the box is a whole file. Link every box you can, and only to files that exist."#;

async fn draw(worktree: &Path, changes: &Changes) -> Result<String> {
    if changes.files.is_empty() {
        bail!("there are no changes to draw");
    }
    let mut child = tokio::process::Command::new(claude_command())
        .args(["-p", PROMPT, "--model", &model()])
        .args(["--tools", "Read,Grep,Glob", "--permission-prompts", "none"])
        .args(["--no-session-persistence", "--output-format", "text"])
        .current_dir(worktree)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("starting Claude Code (is `claude` on the service's PATH? set NEBULA_REMOTE_CLAUDE)")?;
    let input = describe(changes);
    let mut stdin = child.stdin.take().context("no stdin")?;
    // Written alongside the wait: a full pipe would otherwise stall both.
    let writing = tokio::spawn(async move {
        let _ = stdin.write_all(input.as_bytes()).await;
    });
    let out = tokio::time::timeout(TIMEOUT, child.wait_with_output())
        .await
        .context("Claude took too long to draw it")?
        .context("running Claude Code")?;
    writing.abort();
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let said = String::from_utf8_lossy(&out.stdout);
        let reason = [err.trim(), said.trim()].into_iter().find(|s| !s.is_empty()).unwrap_or("no reason given");
        bail!("Claude Code failed: {}", tail(reason, STDERR_BYTES));
    }
    let markdown = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if markdown.is_empty() {
        bail!("Claude Code gave no answer");
    }
    Ok(checked_links(&markdown, worktree))
}

/// The `%% file <id> <path>[:<line>]` lines that link a box to code,
/// without those whose file isn't in the worktree.
fn checked_links(markdown: &str, worktree: &Path) -> String {
    let mut out = String::with_capacity(markdown.len());
    for line in markdown.lines() {
        let keep = match file_link(line) {
            Some((_, path, _)) => inside(path) && worktree.join(path).is_file(),
            None => true,
        };
        if keep {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// A `%% file <id> <path>[:<line>]` line's parts.
fn file_link(line: &str) -> Option<(&str, &str, Option<u32>)> {
    let rest = line.trim().strip_prefix("%%")?.trim_start().strip_prefix("file ")?.trim();
    let (id, target) = rest.split_once(char::is_whitespace)?;
    let target = target.trim();
    let (path, at) = match target.rsplit_once(':') {
        Some((path, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => (path, n.parse().ok()),
        _ => (target, None),
    };
    (!path.is_empty()).then_some((id, path, at))
}

/// A relative path that stays inside the directory it's read from.
fn inside(path: &str) -> bool {
    use std::path::Component;
    Path::new(path).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

fn tail(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut at = text.len() - max;
    while !text.is_char_boundary(at) {
        at += 1;
    }
    &text[at..]
}

/// The changes as Claude reads them: commits, then each file's patch while
/// they fit, then the rest by name.
fn describe(changes: &Changes) -> String {
    let mut text = format!("Compared with: {}\n", changes.base);
    if !changes.commits.is_empty() {
        text.push_str("\nCommits, newest first:\n");
        for c in &changes.commits {
            text.push_str(&format!("- {} {}\n", c.sha, c.subject));
        }
    }
    text.push('\n');
    let mut budget = PATCH_BYTES;
    let mut left_out: Vec<&FileDiff> = Vec::new();
    for f in &changes.files {
        if f.binary || f.patch.is_empty() || f.patch.len() > budget {
            left_out.push(f);
            continue;
        }
        budget -= f.patch.len();
        text.push_str(&header(f));
        text.push_str(&f.patch);
        if f.truncated {
            text.push_str("[patch cut short]\n");
        }
        text.push('\n');
    }
    if !left_out.is_empty() {
        text.push_str("Files whose patch isn't shown (too big, or binary): read them if they matter.\n");
        for f in left_out {
            text.push_str(&format!("- {} ({}, +{} -{})\n", f.path, f.status, f.added, f.removed));
        }
    }
    text
}

fn header(f: &FileDiff) -> String {
    match &f.old_path {
        Some(old) => format!("=== {} (renamed from {old}), +{} -{}\n", f.path, f.added, f.removed),
        None => format!("=== {} ({}), +{} -{}\n", f.path, f.status, f.added, f.removed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::Commit;

    fn file(path: &str, patch: &str) -> FileDiff {
        FileDiff { path: path.into(), status: "modified", added: 1, removed: 1, patch: patch.into(), ..Default::default() }
    }

    #[test]
    fn describes_patches_then_what_didnt_fit() {
        let big = "+x\n".repeat(PATCH_BYTES);
        let changes = Changes {
            base: "origin/main".into(),
            from: "abc".into(),
            commits: vec![Commit { sha: "abc1234".into(), subject: "Add a thing".into(), at: 0 }],
            files: vec![file("a.rs", "@@ -1 +1 @@\n-a\n+b\n"), file("big.rs", &big), FileDiff { binary: true, ..file("logo.png", "") }],
            fingerprint: String::new(),
        };
        let text = describe(&changes);
        assert!(text.contains("- abc1234 Add a thing\n"));
        assert!(text.contains("=== a.rs (modified), +1 -1\n@@ -1 +1 @@\n-a\n+b\n"));
        assert!(!text.contains("+x\n+x"));
        assert!(text.contains("- big.rs (modified, +1 -1)\n"));
        assert!(text.contains("- logo.png (modified, +1 -1)\n"));
    }

    #[test]
    fn reads_file_links() {
        assert_eq!(file_link("%% file A src/api.rs:42"), Some(("A", "src/api.rs", Some(42))));
        assert_eq!(file_link("  %%file W web/src/a.tsx"), Some(("W", "web/src/a.tsx", None)));
        assert_eq!(file_link("    %% file W web/src/a b.tsx"), Some(("W", "web/src/a b.tsx", None)));
        assert_eq!(file_link("%% file C C:\\x"), Some(("C", "C:\\x", None)));
        assert_eq!(file_link("%% just a comment"), None);
        assert_eq!(file_link("A --> B"), None);
    }

    #[test]
    fn drops_links_to_files_that_arent_there() {
        let dir = std::env::temp_dir().join(format!("nebula-remote-diagram-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.rs"), "fn a() {}").unwrap();
        let markdown = "Summary\n```mermaid\nflowchart TD\n  A --> B\n%% file A src/a.rs:1\n%% file B src/gone.rs:3\n%% file C ../outside.rs\n%% file D /etc/passwd\n%% file E src\n```";
        let checked = checked_links(markdown, &dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(checked, "Summary\n```mermaid\nflowchart TD\n  A --> B\n%% file A src/a.rs:1\n```");
    }

    #[test]
    fn keeps_the_end_of_long_errors() {
        assert_eq!(tail("abcdef", 3), "def");
        assert_eq!(tail("ab", 3), "ab");
        assert_eq!(tail("aé", 1), "");
    }
}
