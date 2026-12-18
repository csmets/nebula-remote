//! What a finished session did, without opening it: an outcome card. What it
//! said last and the question it ends on, the tests and builds its turn ran,
//! what its branch changed, and its pull request. The transcript part is read
//! fresh each time (the transcript is parsed incrementally, so that's cheap);
//! the git and GitHub part is cached per session and read again only once
//! the session has run, or its checkout's git state has moved.

pub mod checks;
pub mod digest;
pub mod git;
pub mod text;

use crate::api::AppState;
use crate::hub::Hub;
use crate::transcript::{Conversation, Item};
use anyhow::{Context, Result};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use checks::{Kind, Run, Verdict};
use git::{Diffstat, Pr};
use nebula_core::{Agent, AgentId, AgentKind, AgentRole, AgentStatus, Worktree};
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

/// A branch that hasn't moved is still read again after this long: edits
/// made by hand, not staged, don't move its git state.
const CHANGES_TTL: Duration = Duration::from_secs(15 * 60);
/// A running session's changes move without its status changing.
const RUNNING_TTL: Duration = Duration::from_secs(20);
/// How often a pull request is asked about again while nothing local moved:
/// while its checks run or GitHub works out whether it merges...
const PR_SETTLING_TTL: Duration = Duration::from_secs(60);
/// ...while it's open (a review can come in)...
const PR_OPEN_TTL: Duration = Duration::from_secs(10 * 60);
/// ...when there was none (one may be opened on GitHub), or asking failed.
const PR_NONE_TTL: Duration = Duration::from_secs(30 * 60);
const PR_ERROR_TTL: Duration = Duration::from_secs(2 * 60);
/// How long a finish notification waits for its card before going without.
const PUSH_WAIT: Duration = Duration::from_secs(10);
/// Cards kept before the ones of sessions gone are dropped.
const PRUNE_AT: usize = 300;

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    /// Its last message's first sentence or two.
    pub said: Option<String>,
    /// The question its last message ends on: a "Done" that waits on you.
    pub asks: Option<String>,
    /// Its turn's tests and builds, the latest of each.
    pub checks: Vec<Run>,
    /// The turn ran none: these are from the last turn that did.
    pub checks_earlier: bool,
    /// What it found checking its work against the project's rules.
    pub rules: Option<crate::rules::hook::Card>,
    pub changed: Option<Diffstat>,
    pub changed_error: Option<String>,
    pub pr: Option<Pr>,
    pub pr_error: Option<String>,
    /// All of it on one line: "PR #184 open, checks passing, 6 files +210 −14".
    pub digest: String,
    /// Epoch ms the git and GitHub part was read.
    pub read_at: i64,
}

/// What the transcript says.
#[derive(Default)]
struct Talk {
    said: Option<String>,
    asks: Option<String>,
    checks: Vec<Run>,
    checks_earlier: bool,
}

/// What git and GitHub say, kept per session.
#[derive(Clone)]
struct Facts {
    /// The session's status change and its checkout's git stamp, as read.
    key: (i64, u64),
    changed: std::result::Result<Diffstat, String>,
    changed_read: Instant,
    pr: Option<std::result::Result<Option<Pr>, String>>,
    pr_read: Instant,
    read_at: i64,
}

type Slot = Arc<tokio::sync::Mutex<Option<Facts>>>;

/// Per session: one read at a time, and the last one kept.
static CACHE: LazyLock<Mutex<HashMap<String, Slot>>> = LazyLock::new(Default::default);

/// `GET /agents/{id}/outcome`, for the private API.
pub fn routes() -> Router<AppState> {
    Router::new().route("/agents/{id}/outcome", get(outcome))
}

async fn outcome(State(state): State<AppState>, Path(id): Path<String>) -> std::result::Result<Json<Outcome>, (StatusCode, String)> {
    let id = AgentId::from(id);
    if state.hub.agent(&id).is_none() {
        return Err((StatusCode::NOT_FOUND, "no such session".into()));
    }
    let outcome = read(&state.hub, &id).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    Ok(Json(outcome))
}

/// A session's outcome card, from the cache where nothing moved.
pub async fn read(hub: &Hub, id: &AgentId) -> Result<Outcome> {
    let agent = hub.agent(id).context("no such session")?;
    let worktree = hub.worktree(&agent.worktree_id).context("its worktree is gone")?;
    let repo = hub.project_path(&worktree.project_id).unwrap_or_else(|| worktree.path.clone());

    let (talk, rules) = match agent.kind {
        AgentKind::Claude => match hub.fresh_session_id(id).await {
            Some(sid) => {
                let transcripts = hub.transcripts.clone();
                let read = tokio::task::spawn_blocking(move || (transcripts.read(&sid), crate::rules::hook::card(&sid))).await.ok();
                let (conversation, rules) = read.unwrap_or_default();
                (conversation.map(|c| talk(&c)).unwrap_or_default(), rules)
            }
            None => (Talk::default(), None),
        },
        // Other harnesses keep no transcript nebula-remote reads, and run no hooks.
        _ => (Talk::default(), None),
    };
    let facts = facts(&agent, &worktree, &repo).await;
    prune(hub);
    Ok(compose(talk, rules, facts))
}

fn compose(talk: Talk, rules: Option<crate::rules::hook::Card>, facts: Facts) -> Outcome {
    let (changed, changed_error) = match facts.changed {
        Ok(stat) => (Some(stat), None),
        Err(e) => (None, Some(e)),
    };
    let (pr, pr_error) = match facts.pr {
        Some(Ok(pr)) => (pr, None),
        Some(Err(e)) => (None, Some(e)),
        None => (None, None),
    };
    let mut outcome = Outcome {
        said: talk.said,
        asks: talk.asks,
        checks: talk.checks,
        checks_earlier: talk.checks_earlier,
        rules,
        changed,
        changed_error,
        pr,
        pr_error,
        digest: String::new(),
        read_at: facts.read_at,
    };
    outcome.digest = digest::facts(&outcome);
    outcome
}

/// Said, asks and checked, from the conversation.
fn talk(conversation: &Conversation) -> Talk {
    let items = &conversation.items;
    let turn_start = items.iter().rposition(|i| matches!(i, Item::User { .. })).map_or(0, |i| i + 1);
    let last_said = items.iter().rposition(|i| matches!(i, Item::Assistant { .. }));
    let mut talk = Talk::default();
    if let Some(at) = last_said {
        let Item::Assistant { text: message, .. } = &items[at] else { unreachable!() };
        talk.said = text::said(message);
        // Only a question the turn ends on: nothing done after it.
        let ends_turn = at >= turn_start && items[at + 1..].iter().all(|i| matches!(i, Item::System { .. }));
        if ends_turn {
            talk.asks = text::asks(message);
        }
    }
    let runs: Vec<&Run> = conversation.checks.iter().filter(|r| r.verdict != Verdict::Unknown).collect();
    let this_turn: Vec<&Run> = runs.iter().copied().filter(|r| r.item >= turn_start).collect();
    let (chosen, earlier) = if !this_turn.is_empty() {
        (this_turn, false)
    } else if let Some(last) = runs.last() {
        // The turn that ran the latest check: from the prompt before it.
        let start = items[..last.item].iter().rposition(|i| matches!(i, Item::User { .. })).map_or(0, |i| i + 1);
        (runs.iter().copied().filter(|r| r.item >= start).collect(), true)
    } else {
        (Vec::new(), false)
    };
    talk.checks = latest_per_label(&chosen);
    talk.checks_earlier = earlier && !talk.checks.is_empty();
    talk
}

/// Each check's latest run, in the order they first ran.
fn latest_per_label(runs: &[&Run]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for run in runs {
        match out.iter_mut().find(|r| r.label == run.label) {
            Some(slot) => *slot = (*run).clone(),
            None => out.push((*run).clone()),
        }
    }
    out
}

/// The git and GitHub facts, read again only where something moved.
async fn facts(agent: &Agent, worktree: &Worktree, repo: &std::path::Path) -> Facts {
    let slot: Slot = CACHE.lock().entry(agent.id.to_string()).or_default().clone();
    let mut slot = slot.lock().await;
    let path = worktree.path.clone();
    let stamp = tokio::task::spawn_blocking(move || git::stamp(&path)).await.unwrap_or_default();
    let key = (agent.status_changed_at, stamp);
    let running = agent.status == AgentStatus::Running;

    let cached = slot.as_ref();
    let moved = cached.is_none_or(|c| c.key != key);
    let need_changes = moved
        || cached.is_some_and(|c| {
            let ttl = if running { RUNNING_TTL } else { CHANGES_TTL };
            c.changed_read.elapsed() >= ttl
        });
    let need_pr = !worktree.is_main && (moved || cached.is_some_and(pr_due));
    if !need_changes && !need_pr {
        return cached.cloned().expect("a card that didn't move is cached");
    }

    tracing::debug!(agent = %agent.id, moved, need_changes, need_pr, "reading the card's git and GitHub facts");
    let now = Instant::now();
    let (pr, pr_read) = if need_pr {
        let pr = git::pull_request(&worktree.path).await.map_err(|e| format!("{e:#}"));
        if let Err(e) = &pr {
            tracing::info!(agent = %agent.id, error = %e, "couldn't read the session's pull request");
        }
        (Some(pr), now)
    } else {
        cached.map_or((None, now), |c| (c.pr.clone(), c.pr_read))
    };
    let (changed, changed_read) = if need_changes {
        // A pull request's branch is measured against the pull request's base.
        let pr_base = match &pr {
            Some(Ok(Some(pr))) if matches!(pr.state.as_str(), "open" | "draft") => Some(pr.base.clone()),
            _ => None,
        };
        let base = pr_base.or_else(crate::launch::base_branch);
        let stat = git::diffstat(&worktree.path, repo, worktree.is_main, base.as_deref()).await.map_err(|e| format!("{e:#}"));
        (stat, now)
    } else {
        let c = cached.expect("unmoved changes are cached");
        (c.changed.clone(), c.changed_read)
    };
    let facts = Facts { key, changed, changed_read, pr, pr_read, read_at: now_ms() };
    *slot = Some(facts.clone());
    facts
}

/// Whether a pull request is worth asking about again though nothing local
/// moved: GitHub's side changes on its own.
fn pr_due(facts: &Facts) -> bool {
    let age = facts.pr_read.elapsed();
    match &facts.pr {
        None => true,
        Some(Err(_)) => age >= PR_ERROR_TTL,
        Some(Ok(None)) => age >= PR_NONE_TTL,
        Some(Ok(Some(pr))) if pr.settling() => age >= PR_SETTLING_TTL,
        Some(Ok(Some(pr))) if matches!(pr.state.as_str(), "open" | "draft") => age >= PR_OPEN_TTL,
        // Merged or closed: only a push would change it.
        Some(Ok(Some(_))) => false,
    }
}

/// Forgets the cards of sessions nebula no longer has.
fn prune(hub: &Hub) {
    let mut cache = CACHE.lock();
    if cache.len() < PRUNE_AT {
        return;
    }
    cache.retain(|id, _| hub.agent(&AgentId::from(id.clone())).is_some_and(|a| !a.archived));
}

/// The body of a finish notification: what it asks, or "Done" with the
/// card's digest and what it said. None when there's nothing to add to the
/// plain "Done — <what it said>".
pub async fn finish_body(hub: &Hub, id: &AgentId) -> Option<String> {
    let agent = hub.agent(id)?;
    if agent.role == AgentRole::Orchestrator {
        return None;
    }
    let outcome = match tokio::time::timeout(PUSH_WAIT, read(hub, id)).await {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(e)) => {
            tracing::info!(agent = %id, error = %format!("{e:#}"), "no outcome for the notification");
            return None;
        }
        Err(_) => {
            tracing::info!(agent = %id, "the outcome took too long; notifying without it");
            return None;
        }
    };
    let body = digest::finish_body(&outcome);
    tracing::debug!(agent = %id, body = body.as_deref().unwrap_or("(plain)"), "finish notification");
    body
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// The kind's name on a card and in a notification.
pub(crate) fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Test => "tests",
        Kind::Build => "build",
        Kind::Lint => "lint",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation(items: Vec<Item>, checks: Vec<Run>) -> Conversation {
        Conversation { items, truncated: false, checks }
    }
    fn user(text: &str) -> Item {
        Item::User { text: text.into(), at: None }
    }
    fn said(text: &str) -> Item {
        Item::Assistant { text: text.into(), at: None }
    }
    fn tool() -> Item {
        Item::Tool { id: "t".into(), name: "Bash".into(), summary: "cargo test".into(), state: crate::transcript::ToolState::Ok, at: None }
    }
    fn run(label: &str, verdict: Verdict, item: usize) -> Run {
        Run { label: label.into(), kind: Kind::Test, verdict, command: label.into(), at: None, item }
    }

    #[test]
    fn the_turn_s_checks_and_the_question_it_ends_on() {
        let c = conversation(
            vec![user("fix it"), tool(), tool(), tool(), said("Fixed. Tests pass.\n\nWant me to open a PR?")],
            vec![run("cargo test", Verdict::Failed, 1), run("cargo build", Verdict::Passed, 2), run("cargo test", Verdict::Passed, 3)],
        );
        let t = talk(&c);
        assert_eq!(t.said.as_deref(), Some("Fixed. Tests pass."));
        assert_eq!(t.asks.as_deref(), Some("Want me to open a PR?"));
        let checks: Vec<(&str, Verdict)> = t.checks.iter().map(|r| (r.label.as_str(), r.verdict)).collect();
        assert_eq!(checks, [("cargo test", Verdict::Passed), ("cargo build", Verdict::Passed)]);
        assert!(!t.checks_earlier);
    }

    #[test]
    fn a_turn_without_checks_shows_the_last_turn_that_had_some() {
        let c = conversation(
            vec![user("fix it"), tool(), said("Fixed?"), user("push it"), tool(), said("Pushed.")],
            vec![run("cargo test", Verdict::Passed, 1)],
        );
        let t = talk(&c);
        assert_eq!(t.checks.len(), 1);
        assert!(t.checks_earlier);
        // The question was a turn ago, and answered.
        assert_eq!(t.asks, None);
    }

    #[test]
    fn a_question_followed_by_more_work_isnt_open() {
        let c = conversation(vec![user("go"), said("Should I? I'll check."), tool()], vec![]);
        assert_eq!(talk(&c).asks, None);
    }
}
