//! nebula's ORCHESTRATOR SESSION: one agent that can list, read, message and
//! spawn sessions in every project (`nebula orchestrator …`), and hand a
//! piece of work to a task orchestrator of its own (`nebula-remote task
//! new`, see [`crate::groups`]). nebula 0.46's
//! daemon honours the role, but nothing in nebula creates the session or
//! gives it its guidance yet. `setup` does both: a folder of its own whose
//! CLAUDE.md carries the guidance, registered as a project, with the
//! orchestrator session in it.
//!
//! What you say to it by voice arrives tagged [`VOICE_TAG`], and the first
//! paragraph of its answer is read aloud ([`spoken_reply`]).

use crate::daemon;
use crate::groups;
use crate::launch::{self, created, SPAWN_TIMEOUT};
use crate::screen;
use crate::transcript::{clip, Item};
use anyhow::{bail, Context, Result};
use nebula_core::{Agent, AgentId, AgentKind, AgentRole, ClientRequest, EntityId, ProjectId, WorktreeId};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Starts a prompt that was spoken, so its answer is read aloud.
pub const VOICE_TAG: &str = "[voice]";
/// The most of an answer read aloud, in characters.
const MAX_SPOKEN: usize = 400;

const CLAUDE_MD: &str = include_str!("../../orchestrator/CLAUDE.md");
const SETTINGS: &str = include_str!("../../orchestrator/settings.json");

/// The orchestrator session, if there is one. A group's orchestrator holds
/// the same role in nebula, but it isn't this one.
pub async fn find() -> Result<Option<Agent>> {
    let (_, worktrees, agents) = daemon::snapshot().await?;
    let grouped = groups::orchestrator_ids();
    let root = groups::root();
    let in_group_folder = |a: &Agent| {
        worktrees.iter().any(|w| w.id == a.worktree_id && w.path.starts_with(&root))
    };
    Ok(agents.into_iter().find(|a| {
        a.role == AgentRole::Orchestrator
            && !a.archived
            && !grouped.contains(a.id.as_str())
            && !in_group_folder(a)
    }))
}

/// `~/projects/orchestrator`.
pub fn default_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join("projects/orchestrator")
}

pub enum Setup {
    Existing(Agent),
    Created(AgentId),
}

/// Finds the orchestrator, or makes one in `dir`: the folder with its
/// guidance and permissions, the project, and the session.
pub async fn setup(dir: &Path) -> Result<Setup> {
    if let Some(agent) = find().await? {
        return Ok(Setup::Existing(agent));
    }
    prepare_folder(dir)?;
    let (_, id) = start_in(dir, "Orchestrator", None).await?;
    Ok(Setup::Created(id))
}

/// Registers `dir` as a project, unless it is one, and starts an
/// orchestrator session called `name` in its checkout, on `first` if given.
pub(crate) async fn start_in(dir: &Path, name: &str, first: Option<String>) -> Result<(ProjectId, AgentId)> {
    let dir = dir.canonicalize()?;
    let (projects, _, _) = daemon::snapshot().await?;
    let project = match projects.iter().find(|p| same_path(&p.repo_path, &dir)) {
        Some(p) => p.id.clone(),
        None => launch::add_project(dir.clone(), false).await?,
    };
    let worktree = main_worktree(&project).await?;
    let req = ClientRequest::CreateAgent {
        req_id: 1,
        worktree,
        name: name.into(),
        kind: AgentKind::Claude,
        custom_harness: None,
        model: None,
        effort: None,
        auto_title: false,
        cloud_prompt: None,
        starting_prompt: first,
        issue_url: None,
        role: AgentRole::Orchestrator,
    };
    match created(req, SPAWN_TIMEOUT).await? {
        EntityId::Agent(id) => Ok((project, id)),
        other => bail!("nebula created {other:?}, not a session"),
    }
}

/// Writes CLAUDE.md and the Claude permissions, each only when missing, and
/// makes the folder a git repo (nebula's projects are git checkouts).
fn prepare_folder(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir.join(".claude"))?;
    for (path, text) in [(dir.join("CLAUDE.md"), CLAUDE_MD), (dir.join(".claude/settings.json"), SETTINGS)] {
        if !path.exists() {
            std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
        }
    }
    if !dir.join(".git").exists() {
        git(dir, &["init", "-q"])?;
        git(dir, &["add", "-A"])?;
        // Not fatal: nebula only needs the repo.
        if let Err(e) = git(dir, &["commit", "-q", "-m", "Orchestrator"]) {
            eprintln!("note: couldn't make the first commit ({e:#}); carrying on");
        }
    }
    Ok(())
}

pub(crate) fn git(dir: &Path, args: &[&str]) -> Result<()> {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output()?;
    if !out.status.success() {
        bail!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    a == b || a.canonicalize().is_ok_and(|a| a == b)
}

/// The project's root worktree, which nebula adds alongside the project.
async fn main_worktree(project: &nebula_core::ProjectId) -> Result<WorktreeId> {
    for _ in 0..20 {
        let (_, worktrees, _) = daemon::snapshot().await?;
        if let Some(w) = worktrees.into_iter().find(|w| &w.project_id == project && w.is_main) {
            return Ok(w.id);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    bail!("nebula added the project but not its worktree")
}

/// Types what you said into the orchestrator, tagged as spoken.
pub async fn say(text: &str) -> Result<()> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        bail!("nothing to send");
    }
    let agent = find()
        .await?
        .context("there's no orchestrator yet: run `nebula-remote orchestrator setup`")?;
    until_ready(&agent.id).await?;
    screen::send_message(&agent.id, &format!("{VOICE_TAG} {text}"), false).await
}

/// Waits for a running orchestrator's prompt box. Just started, Claude may
/// still be booting, and keys typed then are lost or answer a dialog that
/// comes up after them. A dialog already open is the user's to answer.
async fn until_ready(id: &AgentId) -> Result<()> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
    loop {
        match screen::read(id).await? {
            // Not running: `send_message` starts it and waits itself.
            None => return Ok(()),
            Some((_, Some(dialog))) => {
                bail!("The orchestrator is waiting on a question in nebula: {}", dialog.headline())
            }
            Some((lines, None)) if screen::prompt_box(&lines) => return Ok(()),
            Some(_) if tokio::time::Instant::now() > deadline => {
                bail!("The orchestrator didn't come up within 45 seconds.")
            }
            Some(_) => tokio::time::sleep(Duration::from_millis(500)).await,
        }
    }
}

/// What to read aloud when the orchestrator finishes a turn: the first
/// paragraph of its last answer, if the prompt it answered was spoken.
pub fn spoken_reply(items: &[Item]) -> Option<String> {
    let asked = items.iter().rposition(|i| matches!(i, Item::User { .. }))?;
    match &items[asked] {
        Item::User { text, .. } if text.trim_start().starts_with(VOICE_TAG) => {}
        _ => return None,
    }
    let answer = items[asked + 1..].iter().rev().find_map(|i| match i {
        Item::Assistant { text, .. } => Some(text.as_str()),
        _ => None,
    })?;
    let first = answer.split("\n\n").map(str::trim).find(|p| !p.is_empty())?;
    let spoken = speakable(first);
    (!spoken.is_empty()).then_some(spoken)
}

/// Plain words: no markdown marks or links, and cut at a sentence end
/// when it runs long.
fn speakable(text: &str) -> String {
    let words: Vec<&str> = text
        .split_whitespace()
        .filter(|w| !w.starts_with("http://") && !w.starts_with("https://"))
        .map(|w| w.trim_matches(|c| matches!(c, '*' | '`' | '#' | '_' | '>')))
        .filter(|w| !w.is_empty() && *w != "-")
        .collect();
    let text = words.join(" ");
    if text.chars().count() <= MAX_SPOKEN {
        return text;
    }
    let head: String = text.chars().take(MAX_SPOKEN).collect();
    match head.rfind(". ") {
        Some(end) if end > MAX_SPOKEN / 3 => head[..=end].to_string(),
        _ => clip(&text, MAX_SPOKEN),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(text: &str) -> Item {
        Item::User { text: text.into(), at: None }
    }
    fn said(text: &str) -> Item {
        Item::Assistant { text: text.into(), at: None }
    }
    fn tool() -> Item {
        Item::Tool {
            id: "t".into(),
            name: "Bash".into(),
            summary: "nebula orchestrator list".into(),
            state: crate::transcript::ToolState::Ok,
            at: None,
        }
    }

    #[test]
    fn reads_the_first_paragraph_of_the_answer_to_a_spoken_prompt() {
        let items = [
            user("[voice] what's waiting on me"),
            said("Let me check."),
            tool(),
            said("**Two** sessions need you: `Wrath Set Piece` and Limbo.\n\n- Wrath: agent-2\n- Limbo: agent-5"),
        ];
        assert_eq!(spoken_reply(&items).as_deref(), Some("Two sessions need you: Wrath Set Piece and Limbo."));
    }

    #[test]
    fn typed_prompts_and_unanswered_ones_stay_quiet() {
        assert_eq!(spoken_reply(&[user("what's waiting"), said("Nothing.")]), None);
        assert_eq!(spoken_reply(&[user("[voice] old"), said("Old answer."), user("[voice] new")]), None);
        assert_eq!(spoken_reply(&[user("[voice] hi"), said("Hello."), user("typed"), said("Typed answer.")]), None);
    }

    #[test]
    fn long_answers_stop_at_a_sentence() {
        let long = format!("{} Second sentence that runs on. {}", "word ".repeat(70).trim(), "more ".repeat(60));
        let spoken = speakable(&long);
        assert!(spoken.ends_with("runs on."), "{spoken}");
        assert!(spoken.chars().count() <= MAX_SPOKEN);
        assert_eq!(speakable("See https://github.com/x/y/pull/3 for it."), "See for it.");
    }
}
