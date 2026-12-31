//! Tidy: what's done with, cleared away. A sweep looks over every project
//! and finds four kinds of leftovers:
//!
//! - **merged**: a worktree whose pull request merged. Its sessions are
//!   archived, then nebula's own `CleanupMergedWorktree` removes it, which
//!   checks again that the branch and HEAD still match the PR, that the
//!   checkout is clean and that nothing runs in it.
//! - **stale**: a session finished and seen, with no PR open on its branch,
//!   untouched for some days. It is archived, so it can be restored.
//! - **closed**: a worktree whose pull request closed without merging.
//! - **empty**: a worktree with no sessions left and nothing on it that its
//!   base lacks.
//!
//! The first two happen on their own once turned on in Settings (both are
//! off until then, and with both off nothing runs in the background). The
//! rest, and everything while those are off, are suggestions on the Tidy
//! page, done in one tap after `CheckWorktree` shows what would be lost.
//!
//! Never touched: a project's main checkout (its sessions can go stale,
//! but the checkout is never removed), a worktree with a session running
//! or waiting on you, and a group orchestrator's folder or any project an
//! orchestrator lives in.

use crate::api::AppState;
use crate::config::{data_dir, write_private};
use crate::daemon::{acked, rpc_for};
use crate::launch;
use crate::prs;
use crate::screen::Conflict;
use axum::extract::Path as UrlPath;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use nebula_core::{Agent, AgentId, AgentRole, AgentStatus, ClientRequest, Project, ServerEvent, Worktree, WorktreeCheck, WorktreeId};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

/// How often the sweep runs while something is automatic.
const EVERY: Duration = Duration::from_secs(60 * 60);
/// After the server starts, before the first sweep: the tree settles.
const FIRST: Duration = Duration::from_secs(2 * 60);
/// Opening the Tidy page sweeps again when the last sweep is older.
const FRESH_MS: i64 = 10 * 60 * 1000;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// An automatic cleanup nebula refused isn't tried on its own again for a
/// day; the Tidy page can still ask.
const RETRY_AFTER_MS: i64 = DAY_MS;
/// What the log keeps.
const LOG_KEEP: usize = 200;
/// Branches asked about in one GraphQL query.
const BRANCHES_PER_QUERY: usize = 40;
/// `gh` runs at once, across projects.
const GH_AT_ONCE: usize = 4;
/// After archiving a worktree's sessions, before removing it: their
/// processes leave the checkout.
const SETTLE: Duration = Duration::from_millis(1500);

// -- settings and the log --

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Clean up a worktree on its own once its pull request merged.
    pub auto_merged: bool,
    /// Archive stale sessions on their own.
    pub auto_stale: bool,
    /// Days a finished, seen session sits untouched before it's stale.
    pub stale_days: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self { auto_merged: false, auto_stale: false, stale_days: 3 }
    }
}

impl Settings {
    fn automatic(&self) -> bool {
        self.auto_merged || self.auto_stale
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Merged,
    Closed,
    Stale,
    Empty,
}

/// A session, as the page names it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Named {
    pub id: String,
    pub name: String,
}

/// The pull request a worktree's branch had.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrRef {
    pub number: u64,
    pub url: String,
    pub title: String,
    /// Its last commit, which a merged checkout must still be on.
    pub head_sha: String,
    /// When it merged or closed (RFC 3339); empty while open.
    pub at: String,
}

/// One thing the sweep or the page did.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    /// Epoch ms.
    pub at: i64,
    pub kind: Kind,
    /// The sweep did it on its own.
    pub auto: bool,
    pub project: String,
    /// None for the main checkout.
    pub branch: Option<String>,
    pub pr: Option<PrRef>,
    /// Sessions archived (stale), or archived and removed with the worktree.
    pub sessions: Vec<Named>,
    pub ok: bool,
    /// Why it didn't happen.
    pub message: Option<String>,
    /// Sessions an undo restores.
    #[serde(default)]
    pub undo: Vec<String>,
    #[serde(default)]
    pub undone: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Tried {
    at: i64,
    message: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    settings: Settings,
    /// Newest first.
    log: Vec<Entry>,
    /// Candidates an automatic try failed on.
    failed: HashMap<String, Tried>,
    /// Sessions tidy archived as stale, with the status change they had
    /// then. One that's unarchived again (undone here, or restored from
    /// Archived) is still offered, but not archived on its own again until
    /// it's used.
    archived: HashMap<String, i64>,
}

// -- what a sweep finds --

/// Something to tidy, as the page lists it.
#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    /// `<kind>:<worktree or session id>`.
    pub id: String,
    pub kind: Kind,
    pub project_id: String,
    pub project: String,
    pub worktree_id: String,
    pub branch: String,
    pub is_main: bool,
    /// The sessions it archives: a stale one, or a worktree's live ones.
    pub sessions: Vec<Named>,
    /// Archived sessions that leave with a deleted worktree.
    pub archived: usize,
    pub pr: Option<PrRef>,
    /// What deleting the worktree would lose, as nebula checked it.
    pub check: Option<WorktreeCheck>,
    /// A stale session's last status change, epoch ms.
    pub since: i64,
    pub last_prompt: Option<String>,
    /// The sweep does this on its own.
    pub auto: bool,
    /// Why it can't be done now.
    pub blocked: Option<String>,
    /// Why the last automatic try didn't do it: not tried on its own
    /// again for a day.
    pub tried: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Problem {
    pub project: String,
    pub message: String,
}

#[derive(Default)]
struct Swept {
    at: i64,
    candidates: Vec<Candidate>,
    problems: Vec<Problem>,
}

#[derive(Serialize)]
pub struct Report {
    settings: Settings,
    /// When the last sweep finished, epoch ms.
    swept_at: Option<i64>,
    sweeping: bool,
    candidates: Vec<Candidate>,
    problems: Vec<Problem>,
    /// Newest first.
    log: Vec<Entry>,
}

struct Tidy {
    path: PathBuf,
    saved: Mutex<Saved>,
    last: Mutex<Option<Swept>>,
    /// Held by a sweep or an apply: never two at once.
    busy: tokio::sync::Mutex<()>,
    sweeping: AtomicBool,
    /// Settings changed: the background loop looks again.
    wake: tokio::sync::Notify,
}

static TIDY: LazyLock<Tidy> = LazyLock::new(|| {
    let path = data_dir().join("tidy.json");
    let saved = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    Tidy {
        path,
        saved: Mutex::new(saved),
        last: Mutex::new(None),
        busy: tokio::sync::Mutex::new(()),
        sweeping: AtomicBool::new(false),
        wake: tokio::sync::Notify::new(),
    }
});

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

impl Tidy {
    fn save(&self, saved: &Saved) {
        match serde_json::to_vec_pretty(saved) {
            Ok(bytes) => {
                if let Err(e) = write_private(&self.path, &bytes) {
                    tracing::warn!(error = %e, "couldn't save tidy.json");
                }
            }
            Err(e) => tracing::warn!(error = %e, "couldn't write tidy.json"),
        }
    }

    fn settings(&self) -> Settings {
        self.saved.lock().settings.clone()
    }

    fn log(&self, entry: Entry) {
        let mut saved = self.saved.lock();
        saved.log.insert(0, entry);
        saved.log.truncate(LOG_KEEP);
        self.save(&saved);
    }

    fn report(&self) -> Report {
        let saved = self.saved.lock();
        let last = self.last.lock();
        let now = now_ms();
        let mut candidates = last.as_ref().map(|s| s.candidates.clone()).unwrap_or_default();
        for c in &mut candidates {
            if let Some(tried) = saved.failed.get(&c.id).filter(|t| now - t.at < RETRY_AFTER_MS) {
                c.auto = false;
                c.tried = Some(tried.message.clone());
            }
        }
        Report {
            settings: saved.settings.clone(),
            swept_at: last.as_ref().map(|s| s.at),
            sweeping: self.sweeping.load(Ordering::SeqCst),
            candidates,
            problems: last.as_ref().map(|s| s.problems.clone()).unwrap_or_default(),
            log: saved.log.clone(),
        }
    }

    /// Drops what was just done from the last sweep's list.
    fn forget(&self, ids: &HashSet<String>) {
        if let Some(last) = self.last.lock().as_mut() {
            last.candidates.retain(|c| !ids.contains(&c.id));
        }
    }
}

static ENTRIES: AtomicU64 = AtomicU64::new(0);

fn entry_id(at: i64) -> String {
    format!("{at}-{}", ENTRIES.fetch_add(1, Ordering::SeqCst))
}

// -- the tree, as the sweep reads it --

#[derive(Debug, Clone)]
struct ProjectRow {
    id: String,
    name: String,
    path: PathBuf,
    /// A group orchestrator's folder, or a project an orchestrator lives
    /// in: never touched.
    protected: bool,
}

#[derive(Debug, Clone)]
struct Place {
    id: String,
    project: String,
    branch: String,
    is_main: bool,
    path: PathBuf,
}

#[derive(Debug, Clone)]
struct Session {
    id: String,
    worktree: String,
    name: String,
    status: AgentStatus,
    unseen: bool,
    changed_at: i64,
    archived: bool,
    orchestrator: bool,
    /// An ordinary session that leads a task: it stays while it does, and so
    /// does its worktree, but its project is tidied like any other.
    leads: bool,
    last_prompt: Option<String>,
}

impl Session {
    /// Mid-turn or waiting on you: its worktree is left alone.
    fn busy(&self) -> bool {
        !self.archived && matches!(self.status, AgentStatus::Running | AgentStatus::NeedsFeedback)
    }

    fn named(&self) -> Named {
        Named { id: self.id.clone(), name: self.name.clone() }
    }
}

#[derive(Debug, Default)]
struct Model {
    projects: Vec<ProjectRow>,
    places: Vec<Place>,
    sessions: Vec<Session>,
}

impl Model {
    fn of(projects: Vec<Project>, worktrees: Vec<Worktree>, agents: Vec<Agent>, fences: &Fences) -> Self {
        let places: Vec<Place> = worktrees
            .into_iter()
            .map(|w| Place {
                id: w.id.to_string(),
                project: w.project_id.to_string(),
                branch: w.branch,
                is_main: w.is_main,
                path: w.path,
            })
            .collect();
        let sessions: Vec<Session> = agents
            .into_iter()
            .map(|a| Session {
                id: a.id.to_string(),
                worktree: a.worktree_id.to_string(),
                name: a.name,
                status: a.status,
                unseen: a.unseen,
                changed_at: a.status_changed_at,
                archived: a.archived,
                orchestrator: a.role == AgentRole::Orchestrator,
                leads: fences.leaders.contains(a.id.as_str()),
                last_prompt: a.recent_prompts.last().map(|p| p.text.clone()),
            })
            .collect();
        let projects = projects
            .into_iter()
            .map(|p| {
                let id = p.id.to_string();
                let hosts_orchestrator = sessions.iter().any(|s| {
                    s.orchestrator && places.iter().any(|w| w.id == s.worktree && w.project == id)
                });
                ProjectRow { protected: hosts_orchestrator || fences.fenced(&p.repo_path), id, name: p.name, path: p.repo_path }
            })
            .collect();
        Self { projects, places, sessions }
    }

    fn project(&self, id: &str) -> Option<&ProjectRow> {
        self.projects.iter().find(|p| p.id == id)
    }

    fn place(&self, id: &str) -> Option<&Place> {
        self.places.iter().find(|w| w.id == id)
    }

    fn sessions_in<'a, 'b>(&'a self, worktree: &'b str) -> impl Iterator<Item = &'a Session> + use<'a, 'b> {
        self.sessions.iter().filter(move |s| s.worktree == worktree)
    }

    fn busy_in(&self, worktree: &str) -> Option<&Session> {
        self.sessions_in(worktree).find(|s| s.busy())
    }
}

/// Folders the sweep never touches, whatever nebula says about them.
struct Fences {
    dirs: Vec<PathBuf>,
    /// The ordinary sessions that lead a task.
    leaders: HashSet<String>,
}

impl Fences {
    fn here() -> Self {
        let dirs = [crate::groups::root(), crate::orchestrator::default_dir()];
        let canonical: Vec<PathBuf> = dirs.iter().filter_map(|d| d.canonicalize().ok()).collect();
        Self { dirs: dirs.into_iter().chain(canonical).collect(), leaders: crate::groups::leaders() }
    }

    fn fenced(&self, path: &Path) -> bool {
        self.dirs.iter().any(|d| path.starts_with(d))
    }
}

// -- what GitHub says --

/// A branch's pull requests, as far as the sweep cares.
#[derive(Debug, Clone, PartialEq)]
enum PrState {
    None,
    Open(PrRef),
    Merged(PrRef),
    Closed(PrRef),
}

#[derive(Debug, Clone, Default)]
struct ProjectPrs {
    default_branch: Option<String>,
    /// Bases of the pull requests open now: a branch one is stacked on
    /// stays.
    open_bases: HashMap<String, u64>,
    branches: HashMap<String, PrState>,
}

#[derive(Debug, Clone)]
enum Lookup {
    Found(ProjectPrs),
    /// No GitHub remote: no pull requests, ever.
    NotGithub,
    /// GitHub couldn't be asked: nothing on its branches is touched.
    Failed(String),
}

impl Lookup {
    /// A linked worktree's pull request state; None when unknown.
    fn state(&self, branch: &str) -> Option<PrState> {
        match self {
            Lookup::Found(prs) => Some(prs.branches.get(branch).cloned().unwrap_or(PrState::None)),
            Lookup::NotGithub => Some(PrState::None),
            Lookup::Failed(_) => None,
        }
    }
}

/// One query for a batch of a project's branches: each branch's newest
/// pull requests, by its own name and, for a fork's checkout
/// (`<owner>/<branch>`), by the fork's.
fn pr_query(branches: &[String]) -> String {
    const NODES: &str = "nodes { number url title state isCrossRepository headRefName headRefOid \
        headRepositoryOwner { login } mergedAt closedAt }";
    let mut query = String::from(
        "query($owner: String!, $repo: String!) { repository(owner: $owner, name: $repo) { \
         defaultBranchRef { name } open: pullRequests(states: OPEN, first: 100) { nodes { number baseRefName } } ",
    );
    for (i, branch) in branches.iter().enumerate() {
        // A JSON string is a GraphQL string: the same escapes.
        let name = Value::String(branch.clone()).to_string();
        query.push_str(&format!(
            "b{i}: pullRequests(headRefName: {name}, first: 5, orderBy: {{field: CREATED_AT, direction: DESC}}) {{ {NODES} }} "
        ));
        if let Some((_, theirs)) = branch.split_once('/').filter(|(owner, rest)| !owner.is_empty() && !rest.is_empty()) {
            let name = Value::String(theirs.to_string()).to_string();
            query.push_str(&format!(
                "f{i}: pullRequests(headRefName: {name}, first: 10, orderBy: {{field: CREATED_AT, direction: DESC}}) {{ {NODES} }} "
            ));
        }
    }
    query.push_str("} }");
    query
}

/// The branch a pull request's checkout is on, as nebula names it: its
/// head branch, or `<owner>/<head>` for a fork's.
fn checkout_branch(pr: &Value) -> String {
    let head = prs::text(pr, "headRefName");
    if !pr["isCrossRepository"].as_bool().unwrap_or(false) {
        return head;
    }
    match pr["headRepositoryOwner"]["login"].as_str().filter(|o| !o.is_empty()) {
        Some(owner) => format!("{owner}/{head}"),
        None => format!("pr-{}/{head}", pr["number"].as_u64().unwrap_or_default()),
    }
}

fn parse_prs(answer: &Value, branches: &[String], into: &mut ProjectPrs) {
    let repo = &answer["data"]["repository"];
    if into.default_branch.is_none() {
        into.default_branch = repo["defaultBranchRef"]["name"].as_str().map(str::to_string);
    }
    for pr in repo["open"]["nodes"].as_array().into_iter().flatten() {
        if let (Some(base), Some(number)) = (pr["baseRefName"].as_str(), pr["number"].as_u64()) {
            into.open_bases.insert(base.to_string(), number);
        }
    }
    for (i, branch) in branches.iter().enumerate() {
        let mut found: Vec<&Value> = [format!("b{i}"), format!("f{i}")]
            .iter()
            .flat_map(|alias| repo[alias.as_str()]["nodes"].as_array().into_iter().flatten())
            .filter(|pr| pr["number"].is_u64() && checkout_branch(pr) == *branch)
            .collect();
        found.sort_by_key(|pr| std::cmp::Reverse(pr["number"].as_u64()));
        found.dedup_by_key(|pr| pr["number"].as_u64());
        let as_ref = |pr: &Value| PrRef {
            number: pr["number"].as_u64().unwrap_or_default(),
            url: prs::text(pr, "url"),
            title: prs::text(pr, "title"),
            head_sha: prs::text(pr, "headRefOid"),
            at: prs::text(pr, if pr["state"] == "MERGED" { "mergedAt" } else { "closedAt" }),
        };
        let state = if let Some(open) = found.iter().find(|pr| pr["state"] == "OPEN") {
            PrState::Open(as_ref(open))
        } else {
            match found.first() {
                Some(pr) if pr["state"] == "MERGED" => PrState::Merged(as_ref(pr)),
                Some(pr) if pr["state"] == "CLOSED" => PrState::Closed(as_ref(pr)),
                _ => PrState::None,
            }
        };
        into.branches.insert(branch.clone(), state);
    }
}

async fn lookup(repo: &Path, branches: Vec<String>) -> Lookup {
    let mut prs = ProjectPrs::default();
    for chunk in branches.chunks(BRANCHES_PER_QUERY) {
        match prs::graphql(repo, &pr_query(chunk), &[]).await {
            Ok(answer) => parse_prs(&answer, chunk, &mut prs),
            Err(e) if e.downcast_ref::<Conflict>().is_some_and(|c| c.0.contains("isn't on GitHub")) => return Lookup::NotGithub,
            Err(e) => return Lookup::Failed(format!("{e:#}")),
        }
    }
    Lookup::Found(prs)
}

// -- planning: pure, so it can be tested --

/// A worktree that may go, before its check.
#[derive(Debug, Clone)]
struct Raw {
    kind: Kind,
    worktree: String,
    pr: Option<PrRef>,
    /// Why it can't go now, known before any check.
    blocked: Option<String>,
}

/// Worktrees that may go: merged and closed pull requests, and worktrees
/// with no sessions left. Never a main checkout, a protected project, or a
/// project's default branch.
fn worktree_candidates(model: &Model, prs: &HashMap<String, Lookup>, heads: &HashMap<String, String>) -> Vec<Raw> {
    let mut out = Vec::new();
    for place in &model.places {
        let Some(project) = model.project(&place.project) else { continue };
        if place.is_main || project.protected || model.sessions_in(&place.id).any(|s| s.orchestrator || (s.leads && !s.archived)) {
            continue;
        }
        let Some(lookup) = prs.get(&project.id) else { continue };
        let Some(state) = lookup.state(&place.branch) else { continue };
        let default = match lookup {
            Lookup::Found(p) => p.default_branch.as_deref(),
            _ => None,
        };
        if default == Some(place.branch.as_str()) {
            continue;
        }
        let busy = model.busy_in(&place.id).map(|s| match s.status {
            AgentStatus::NeedsFeedback => format!("{} is waiting on you", s.name),
            _ => format!("{} is working", s.name),
        });
        match state {
            PrState::Open(_) => {}
            PrState::Merged(pr) => {
                let stacked = match lookup {
                    Lookup::Found(p) => p.open_bases.get(&place.branch).map(|n| format!("PR #{n} is stacked on it")),
                    _ => None,
                };
                let moved = match heads.get(&place.id) {
                    Some(head) if *head != pr.head_sha => Some("it has moved on from the PR's last commit".to_string()),
                    None => Some("its HEAD couldn't be read".to_string()),
                    Some(_) => None,
                };
                out.push(Raw { kind: Kind::Merged, worktree: place.id.clone(), pr: Some(pr), blocked: busy.or(stacked).or(moved) });
            }
            PrState::Closed(pr) => out.push(Raw { kind: Kind::Closed, worktree: place.id.clone(), pr: Some(pr), blocked: busy }),
            PrState::None => {
                if !model.sessions_in(&place.id).any(|s| !s.archived) {
                    out.push(Raw { kind: Kind::Empty, worktree: place.id.clone(), pr: None, blocked: None });
                }
            }
        }
    }
    out
}

/// Why a worktree can't go, from its check: anything that would be lost
/// for a merged or empty one, and anything running in it for all.
fn check_blocks(kind: Kind, check: &WorktreeCheck) -> Option<String> {
    if let Some(p) = check.processes.first() {
        return Some(format!("{} is running in it", p.name));
    }
    if let Some(e) = check.git_error.as_ref().or(check.process_error.as_ref()) {
        return Some(format!("couldn't check it: {e}"));
    }
    match kind {
        Kind::Merged | Kind::Empty if check.changes > 0 => {
            Some(format!("{} uncommitted change{}", check.changes, if check.changes == 1 { "" } else { "s" }))
        }
        Kind::Empty if check.ahead > 0 || check.base.is_none() || check.detached => Some("it has work of its own".into()),
        _ => None,
    }
}

fn candidate(model: &Model, raw: Raw, check: Option<WorktreeCheck>, settings: &Settings) -> Option<Candidate> {
    let place = model.place(&raw.worktree)?;
    let project = model.project(&place.project)?;
    let blocked = raw.blocked.or_else(|| match &check {
        Some(check) => check_blocks(raw.kind, check),
        None => Some("couldn't check it".into()),
    });
    // An empty worktree that turns out to hold work isn't a candidate.
    if raw.kind == Kind::Empty && blocked.is_some() {
        return None;
    }
    let live: Vec<Named> = model.sessions_in(&place.id).filter(|s| !s.archived).map(Session::named).collect();
    Some(Candidate {
        id: format!("{}:{}", kind_str(raw.kind), place.id),
        kind: raw.kind,
        project_id: project.id.clone(),
        project: project.name.clone(),
        worktree_id: place.id.clone(),
        branch: place.branch.clone(),
        is_main: false,
        archived: model.sessions_in(&place.id).filter(|s| s.archived).count(),
        sessions: live,
        pr: raw.pr,
        check,
        since: 0,
        last_prompt: None,
        auto: raw.kind == Kind::Merged && settings.auto_merged && blocked.is_none(),
        blocked,
        tried: None,
    })
}

fn kind_str(kind: Kind) -> &'static str {
    match kind {
        Kind::Merged => "merged",
        Kind::Closed => "closed",
        Kind::Stale => "stale",
        Kind::Empty => "empty",
    }
}

/// Sessions finished and seen, untouched for the set days, with no pull
/// request open on their branch, in a worktree nothing is happening in.
/// Those in a worktree that goes as a whole (`covered`) are left to it.
fn stale_candidates(
    model: &Model,
    prs: &HashMap<String, Lookup>,
    covered: &HashSet<String>,
    restored: &HashMap<String, i64>,
    settings: &Settings,
    now: i64,
) -> Vec<Candidate> {
    let cutoff = now - i64::from(settings.stale_days.max(1)) * DAY_MS;
    let mut out = Vec::new();
    for place in &model.places {
        let Some(project) = model.project(&place.project) else { continue };
        if project.protected || covered.contains(&place.id) || model.busy_in(&place.id).is_some() {
            continue;
        }
        if !place.is_main {
            match prs.get(&project.id).and_then(|l| l.state(&place.branch)) {
                Some(PrState::Open(_)) | None => continue,
                Some(_) => {}
            }
        }
        for s in model.sessions_in(&place.id) {
            let idle = match s.status {
                AgentStatus::Finished => !s.unseen,
                AgentStatus::Terminated | AgentStatus::Disconnected | AgentStatus::Fresh => true,
                AgentStatus::Running | AgentStatus::NeedsFeedback => false,
            };
            if s.archived || s.orchestrator || s.leads || !idle || s.changed_at <= 0 || s.changed_at > cutoff {
                continue;
            }
            out.push(Candidate {
                id: format!("stale:{}", s.id),
                kind: Kind::Stale,
                project_id: project.id.clone(),
                project: project.name.clone(),
                worktree_id: place.id.clone(),
                branch: place.branch.clone(),
                is_main: place.is_main,
                sessions: vec![s.named()],
                archived: 0,
                pr: None,
                check: None,
                since: s.changed_at,
                last_prompt: s.last_prompt.clone(),
                auto: settings.auto_stale && restored.get(&s.id) != Some(&s.changed_at),
                blocked: None,
                tried: None,
            });
        }
    }
    out
}

// -- doing it --

/// A worktree check, as the delete confirm shows it.
async fn check(worktree: &str) -> Option<WorktreeCheck> {
    match launch::check_worktree(&WorktreeId::from(worktree.to_string())).await {
        Ok(check) => Some(check),
        Err(e) => {
            tracing::warn!(worktree, error = %e, "couldn't check a worktree for tidying");
            None
        }
    }
}

async fn head(path: &Path) -> Option<String> {
    let out = crate::changes::git(path, &["rev-parse", "HEAD"]).await.ok()?;
    let head = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !head.is_empty()).then_some(head)
}

async fn snapshot() -> anyhow::Result<Model> {
    let (projects, worktrees, agents) = crate::daemon::snapshot().await?;
    Ok(Model::of(projects, worktrees, agents, &Fences::here()))
}

/// Looks everything over, and does what's automatic.
async fn sweep() {
    let _busy = TIDY.busy.lock().await;
    TIDY.sweeping.store(true, Ordering::SeqCst);
    let swept = find().await;
    let settings = TIDY.settings();
    let failed = TIDY.saved.lock().failed.clone();
    let now = now_ms();
    let due: Vec<Candidate> = swept
        .candidates
        .iter()
        .filter(|c| c.auto && failed.get(&c.id).is_none_or(|t| now - t.at > RETRY_AFTER_MS))
        .cloned()
        .collect();
    *TIDY.last.lock() = Some(swept);
    if !due.is_empty() && settings.automatic() {
        tracing::info!(count = due.len(), "tidying on its own");
        let results = carry_out(due, true).await;
        let done: HashSet<String> = results.iter().filter(|r| r.ok).map(|r| r.id.clone()).collect();
        {
            let mut saved = TIDY.saved.lock();
            for r in &results {
                if r.ok {
                    saved.failed.remove(&r.id);
                } else {
                    saved.failed.insert(r.id.clone(), Tried { at: now, message: r.message.clone().unwrap_or_default() });
                }
            }
            TIDY.save(&saved);
        }
        TIDY.forget(&done);
    }
    TIDY.sweeping.store(false, Ordering::SeqCst);
}

/// What there is to tidy, now.
async fn find() -> Swept {
    let at = now_ms();
    let settings = TIDY.settings();
    let model = match snapshot().await {
        Ok(model) => model,
        Err(e) => {
            return Swept { at, candidates: vec![], problems: vec![Problem { project: String::new(), message: format!("{e:#}") }] };
        }
    };
    // One query per project, over the branches nebula has.
    let mut asks = tokio::task::JoinSet::new();
    let gate = Arc::new(tokio::sync::Semaphore::new(GH_AT_ONCE));
    for project in model.projects.iter().filter(|p| !p.protected) {
        let branches: Vec<String> = model
            .places
            .iter()
            .filter(|w| w.project == project.id && !w.is_main)
            .map(|w| w.branch.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        if branches.is_empty() {
            continue;
        }
        let (id, path, gate) = (project.id.clone(), project.path.clone(), gate.clone());
        asks.spawn(async move {
            let _turn = gate.acquire_owned().await;
            (id, lookup(&path, branches).await)
        });
    }
    let mut prs = HashMap::new();
    while let Some(answer) = asks.join_next().await {
        if let Ok((id, lookup)) = answer {
            prs.insert(id, lookup);
        }
    }
    let problems = prs
        .iter()
        .filter_map(|(id, l)| match l {
            Lookup::Failed(message) => Some(Problem {
                project: model.project(id).map_or_else(String::new, |p| p.name.clone()),
                message: message.clone(),
            }),
            _ => None,
        })
        .collect();

    // A merged checkout must still be on the PR's last commit.
    let mut heads = HashMap::new();
    for place in model.places.iter().filter(|w| !w.is_main) {
        let merged = prs.get(&place.project).and_then(|l| l.state(&place.branch));
        if matches!(merged, Some(PrState::Merged(_))) {
            if let Some(head) = head(&place.path).await {
                heads.insert(place.id.clone(), head);
            }
        }
    }

    let mut candidates = Vec::new();
    let mut covered = HashSet::new();
    for raw in worktree_candidates(&model, &prs, &heads) {
        let worktree = raw.worktree.clone();
        // No check needed to know it can't go now.
        let check = if raw.blocked.is_none() { check(&worktree).await } else { None };
        if let Some(c) = candidate(&model, raw, check, &settings) {
            if c.blocked.is_none() {
                covered.insert(worktree);
            }
            candidates.push(c);
        }
    }
    let archived = {
        // Forget sessions that are gone or have been used since.
        let mut saved = TIDY.saved.lock();
        saved.archived.retain(|id, at| model.sessions.iter().any(|s| s.id == *id && s.changed_at == *at));
        saved.archived.clone()
    };
    candidates.extend(stale_candidates(&model, &prs, &covered, &archived, &settings, at));
    candidates.sort_by(|a, b| a.project.cmp(&b.project).then(order(a.kind).cmp(&order(b.kind))).then(a.branch.cmp(&b.branch)));
    tracing::info!(found = candidates.len(), "tidy sweep");
    Swept { at, candidates, problems }
}

fn order(kind: Kind) -> u8 {
    match kind {
        Kind::Merged => 0,
        Kind::Closed => 1,
        Kind::Empty => 2,
        Kind::Stale => 3,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Done {
    pub id: String,
    pub ok: bool,
    pub message: Option<String>,
}

/// Carries out candidates against the tree as it is now: each one is
/// checked again first, and skipped with the reason if it no longer holds.
/// Stale sessions are archived a project at a time, as one log line.
async fn carry_out(candidates: Vec<Candidate>, auto: bool) -> Vec<Done> {
    let model = match snapshot().await {
        Ok(model) => model,
        Err(e) => {
            let message = format!("{e:#}");
            return candidates.into_iter().map(|c| Done { id: c.id, ok: false, message: Some(message.clone()) }).collect();
        }
    };
    let mut results = Vec::new();
    let mut stale: BTreeMap<String, Vec<Candidate>> = BTreeMap::new();
    for c in candidates {
        if c.kind == Kind::Stale {
            stale.entry(c.project_id.clone()).or_default().push(c);
        } else {
            results.push(retire(&model, &c, auto).await);
        }
    }
    for (_, group) in stale {
        results.extend(archive_stale(&model, group, auto).await);
    }
    results
}

fn skip(c: &Candidate, why: impl Into<String>) -> Done {
    Done { id: c.id.clone(), ok: false, message: Some(why.into()) }
}

async fn archive_stale(model: &Model, group: Vec<Candidate>, auto: bool) -> Vec<Done> {
    let mut results = Vec::new();
    let mut archived = Vec::new();
    let (project, branch) = (group[0].project.clone(), group[0].branch.clone());
    let one_branch = group.iter().all(|c| c.branch == branch && !c.is_main);
    for c in &group {
        let Some(named) = c.sessions.first() else { continue };
        let Some(s) = model.sessions.iter().find(|s| s.id == named.id) else {
            results.push(skip(c, "it's gone"));
            continue;
        };
        let protected = model.place(&s.worktree).and_then(|w| model.project(&w.project)).is_none_or(|p| p.protected);
        let why = if s.archived {
            Some("it's archived already")
        } else if s.orchestrator || protected {
            Some("it's an orchestrator's")
        } else if s.leads {
            Some("it leads a task")
        } else if s.changed_at != c.since || s.busy() || (s.status == AgentStatus::Finished && s.unseen) {
            Some("it has been used since")
        } else if model.busy_in(&s.worktree).is_some() {
            Some("another session is working beside it")
        } else {
            None
        };
        if let Some(why) = why {
            results.push(skip(c, why));
            continue;
        }
        match acked(ClientRequest::ArchiveAgent { req_id: 1, id: AgentId::from(s.id.clone()) }, 1).await {
            Ok(()) => {
                archived.push(s.named());
                TIDY.saved.lock().archived.insert(s.id.clone(), s.changed_at);
                results.push(Done { id: c.id.clone(), ok: true, message: None });
            }
            Err(e) => results.push(skip(c, format!("{e:#}"))),
        }
    }
    if !archived.is_empty() {
        tracing::info!(project, count = archived.len(), auto, "archived stale sessions");
        let at = now_ms();
        TIDY.log(Entry {
            id: entry_id(at),
            at,
            kind: Kind::Stale,
            auto,
            project,
            branch: one_branch.then_some(branch),
            pr: None,
            undo: archived.iter().map(|n| n.id.clone()).collect(),
            sessions: archived,
            ok: true,
            message: None,
            undone: false,
        });
    }
    results
}

/// Archives a worktree's sessions and removes it: nebula's merged cleanup
/// for a merged pull request, else a delete after the check. Sessions come
/// back if the worktree stays.
async fn retire(model: &Model, c: &Candidate, auto: bool) -> Done {
    let Some(place) = model.place(&c.worktree_id) else { return skip(c, "it's gone") };
    let Some(project) = model.project(&place.project) else { return skip(c, "its project is gone") };
    if place.is_main || project.protected {
        return skip(c, "it's never tidied");
    }
    if place.branch != c.branch {
        return skip(c, format!("it's on {} now", place.branch));
    }
    if let Some(s) = model.busy_in(&place.id) {
        return skip(c, format!("{} is busy in it", s.name));
    }
    let live: Vec<&Session> = model.sessions_in(&place.id).filter(|s| !s.archived).collect();
    if live.iter().any(|s| s.orchestrator) {
        return skip(c, "an orchestrator lives in it");
    }
    if let Some(s) = live.iter().find(|s| s.leads) {
        return skip(c, format!("{} leads a task from it", s.name));
    }
    if live.iter().any(|s| !c.sessions.iter().any(|n| n.id == s.id)) {
        return skip(c, "a session started in it since");
    }
    let Some(now) = check(&place.id).await else { return skip(c, "couldn't check it") };
    let worse = match &c.check {
        // What you saw is what goes: refuse if there's more to lose now.
        Some(seen) if c.kind == Kind::Closed => {
            (now.changes > seen.changes || now.ahead > seen.ahead).then(|| "it changed since you looked; check again".to_string())
        }
        _ => None,
    };
    if let Some(why) = check_blocks(c.kind, &now).or(worse) {
        return skip(c, why);
    }
    let pr = c.pr.clone();
    if c.kind == Kind::Merged {
        let Some(pr) = &pr else { return skip(c, "no pull request") };
        if head(&place.path).await.as_deref() != Some(pr.head_sha.as_str()) {
            return skip(c, "it has moved on from the PR's last commit");
        }
    }

    let mut archived = Vec::new();
    for s in &live {
        match acked(ClientRequest::ArchiveAgent { req_id: 1, id: AgentId::from(s.id.clone()) }, 1).await {
            Ok(()) => archived.push(s.named()),
            Err(e) => {
                restore(&archived).await;
                return skip(c, format!("couldn't archive {}: {e:#}", s.name));
            }
        }
    }
    if !archived.is_empty() {
        tokio::time::sleep(SETTLE).await;
    }
    let id = WorktreeId::from(place.id.clone());
    let removed = match (c.kind, &pr) {
        (Kind::Merged, Some(pr)) => clean_up_merged(&id, &place.branch, pr).await,
        _ => launch::delete_worktree(&id, now.changes > 0).await,
    };
    let at = now_ms();
    let entry = |ok: bool, message: Option<String>, sessions: Vec<Named>| Entry {
        id: entry_id(at),
        at,
        kind: c.kind,
        auto,
        project: project.name.clone(),
        branch: Some(place.branch.clone()),
        pr: pr.clone(),
        sessions,
        ok,
        message,
        undo: vec![],
        undone: false,
    };
    match removed {
        Ok(()) => {
            crate::diagram::forget(&place.id);
            tracing::info!(branch = %place.branch, kind = kind_str(c.kind), auto, "tidied a worktree away");
            TIDY.log(entry(true, None, archived));
            Done { id: c.id.clone(), ok: true, message: None }
        }
        Err(e) => {
            restore(&archived).await;
            let message = refusal(&e);
            tracing::info!(branch = %place.branch, kind = kind_str(c.kind), auto, %message, "nebula kept a worktree");
            TIDY.log(entry(false, Some(message.clone()), vec![]));
            skip(c, message)
        }
    }
}

/// nebula's words for why it refused, without the prefix.
fn refusal(e: &anyhow::Error) -> String {
    let text = format!("{e:#}");
    text.strip_prefix("nebula: ").unwrap_or(&text).to_string()
}

async fn restore(sessions: &[Named]) {
    for s in sessions {
        let id = AgentId::from(s.id.clone());
        if let Err(e) = acked(ClientRequest::UnarchiveAgent { req_id: 1, id }, 1).await {
            tracing::warn!(agent = %s.id, error = %e, "couldn't restore a session tidy archived");
        }
    }
}

/// The seam for deciding on a pull request (#20): once one is merged, its
/// worktree goes the way the sweep's would (sessions archived, nebula's
/// merged cleanup, a line in the Tidy log), or stays with the reason.
pub async fn retire_merged(worktree: &WorktreeId, pr: PrRef) -> Result<(), String> {
    let _busy = TIDY.busy.lock().await;
    let model = snapshot().await.map_err(|e| format!("{e:#}"))?;
    let place = model.place(worktree.as_str()).ok_or("no such worktree")?;
    let project = model.project(&place.project).ok_or("no such project")?;
    let c = Candidate {
        id: format!("merged:{}", place.id),
        kind: Kind::Merged,
        project_id: project.id.clone(),
        project: project.name.clone(),
        worktree_id: place.id.clone(),
        branch: place.branch.clone(),
        is_main: place.is_main,
        sessions: model.sessions_in(&place.id).filter(|s| !s.archived).map(Session::named).collect(),
        archived: 0,
        pr: Some(pr),
        check: None,
        since: 0,
        last_prompt: None,
        auto: false,
        blocked: None,
        tried: None,
    };
    let done = retire(&model, &c, false).await;
    if done.ok {
        TIDY.forget(&HashSet::from([c.id]));
        Ok(())
    } else {
        Err(done.message.unwrap_or_default())
    }
}

/// nebula's cleanup of a merged pull request's worktree. The daemon checks
/// again, before touching disk, that the branch and HEAD still match the
/// PR, the checkout is clean, and nothing runs in it. A session just
/// archived can take a moment to leave, so a "still running" is asked
/// again once.
async fn clean_up_merged(worktree: &WorktreeId, branch: &str, pr: &PrRef) -> anyhow::Result<()> {
    let ask = || {
        let req = ClientRequest::CleanupMergedWorktree {
            req_id: 1,
            id: worktree.clone(),
            branch: branch.to_string(),
            pr_number: pr.number,
            pr_url: pr.url.clone(),
            head_sha: pr.head_sha.clone(),
        };
        rpc_for(req, Some(1), launch::WORKTREE_TIMEOUT, |event| match event {
            ServerEvent::Ack { req_id: 1, .. } => Some(()),
            _ => None,
        })
    };
    match ask().await {
        Err(e) if ["still running", "is working in it"].iter().any(|n| e.to_string().contains(n)) => {
            tokio::time::sleep(Duration::from_secs(3)).await;
            ask().await
        }
        other => other,
    }
}

/// Runs in the background for the life of the server: sweeps every hour
/// while something is automatic, and at once when that's turned on. With
/// nothing automatic it does nothing; the Tidy page sweeps when opened.
pub async fn run() {
    tokio::time::sleep(FIRST).await;
    loop {
        if TIDY.settings().automatic() {
            sweep().await;
        }
        tokio::select! {
            _ = tokio::time::sleep(EVERY) => {}
            _ = TIDY.wake.notified() => {}
        }
    }
}

/// Starts a sweep unless one is running.
fn sweep_soon() {
    if TIDY.sweeping.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
        tokio::spawn(sweep());
    }
}

// -- HTTP --

type ApiResult<T> = Result<T, (StatusCode, String)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/tidy", get(report))
        .route("/tidy/sweep", post(sweep_now))
        .route("/tidy/apply", post(apply))
        .route("/tidy/undo/{entry}", post(undo))
        .route("/tidy/settings", get(get_settings).post(set_settings))
}

/// What the last sweep found and what's been done. A sweep starts when the
/// last is older than a few minutes; the page asks again while it runs.
async fn report() -> Json<Report> {
    let stale = TIDY.last.lock().as_ref().is_none_or(|s| now_ms() - s.at > FRESH_MS);
    if stale {
        sweep_soon();
    }
    Json(TIDY.report())
}

async fn sweep_now() -> Json<Report> {
    sweep_soon();
    Json(TIDY.report())
}

#[derive(Deserialize)]
struct Apply {
    ids: Vec<String>,
}

#[derive(Serialize)]
struct Applied {
    results: Vec<Done>,
    report: Report,
}

/// Tidies what the page ticked, as listed by the last sweep.
async fn apply(Json(body): Json<Apply>) -> ApiResult<Json<Applied>> {
    let _busy = TIDY.busy.lock().await;
    let listed: Vec<Candidate> = TIDY.last.lock().as_ref().map(|s| s.candidates.clone()).unwrap_or_default();
    let mut picked = Vec::new();
    let mut results = Vec::new();
    for id in body.ids {
        match listed.iter().find(|c| c.id == id) {
            Some(c) if c.blocked.is_some() => results.push(skip(c, c.blocked.clone().unwrap_or_default())),
            Some(c) => picked.push(c.clone()),
            None => results.push(Done { id, ok: false, message: Some("it's no longer listed; check again".into()) }),
        }
    }
    results.extend(carry_out(picked, false).await);
    let done: HashSet<String> = results.iter().filter(|r| r.ok).map(|r| r.id.clone()).collect();
    {
        let mut saved = TIDY.saved.lock();
        saved.failed.retain(|id, _| !done.contains(id));
        TIDY.save(&saved);
    }
    TIDY.forget(&done);
    Ok(Json(Applied { results, report: TIDY.report() }))
}

/// Restores the sessions an entry archived, as far as they're still
/// archived in nebula.
async fn undo(UrlPath(entry): UrlPath<String>) -> ApiResult<Json<Report>> {
    let ids = {
        let saved = TIDY.saved.lock();
        let e = saved.log.iter().find(|e| e.id == entry).ok_or((StatusCode::NOT_FOUND, "no such entry".to_string()))?;
        if e.undone || e.undo.is_empty() {
            return Err((StatusCode::CONFLICT, "there's nothing to undo".into()));
        }
        e.undo.clone()
    };
    let model = snapshot().await.map_err(|e| (StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
    let still: Vec<Named> = model.sessions.iter().filter(|s| s.archived && ids.contains(&s.id)).map(Session::named).collect();
    restore(&still).await;
    {
        let mut saved = TIDY.saved.lock();
        if let Some(e) = saved.log.iter_mut().find(|e| e.id == entry) {
            e.undone = true;
        }
        TIDY.save(&saved);
    }
    tracing::info!(entry, restored = still.len(), "undid a tidy");
    Ok(Json(TIDY.report()))
}

async fn get_settings() -> Json<Settings> {
    Json(TIDY.settings())
}

async fn set_settings(Json(settings): Json<Settings>) -> ApiResult<Json<Settings>> {
    if !(1..=60).contains(&settings.stale_days) {
        return Err((StatusCode::BAD_REQUEST, "stale_days must be 1–60".into()));
    }
    {
        let mut saved = TIDY.saved.lock();
        if saved.settings == settings {
            return Ok(Json(settings));
        }
        saved.settings = settings.clone();
        TIDY.save(&saved);
    }
    // The list's "on its own" marks follow the settings.
    if let Some(last) = TIDY.last.lock().as_mut() {
        last.at = 0;
    }
    tracing::info!(auto_merged = settings.auto_merged, auto_stale = settings.auto_stale, days = settings.stale_days, "tidy settings");
    TIDY.wake.notify_one();
    Ok(Json(settings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 100 * DAY_MS;

    fn project(id: &str, path: &str) -> ProjectRow {
        ProjectRow { id: id.into(), name: id.into(), path: path.into(), protected: false }
    }

    fn place(id: &str, project: &str, branch: &str, is_main: bool) -> Place {
        Place { id: id.into(), project: project.into(), branch: branch.into(), is_main, path: format!("/w/{id}").into() }
    }

    fn session(id: &str, worktree: &str, status: AgentStatus, days_ago: i64) -> Session {
        Session {
            id: id.into(),
            worktree: worktree.into(),
            name: id.into(),
            status,
            unseen: false,
            changed_at: NOW - days_ago * DAY_MS,
            archived: false,
            orchestrator: false,
            leads: false,
            last_prompt: None,
        }
    }

    fn pr(number: u64, sha: &str) -> PrRef {
        PrRef { number, url: format!("https://github.com/o/r/pull/{number}"), title: "t".into(), head_sha: sha.into(), at: String::new() }
    }

    fn found(branches: &[(&str, PrState)]) -> Lookup {
        Lookup::Found(ProjectPrs {
            default_branch: Some("main".into()),
            open_bases: HashMap::new(),
            branches: branches.iter().map(|(b, s)| (b.to_string(), s.clone())).collect(),
        })
    }

    fn clean() -> WorktreeCheck {
        WorktreeCheck { base: Some("origin/main".into()), ..Default::default() }
    }

    fn on() -> Settings {
        Settings { auto_merged: true, auto_stale: true, stale_days: 3 }
    }

    /// Everything a sweep would list, with every check clean.
    fn plan(model: &Model, prs: &HashMap<String, Lookup>, heads: &HashMap<String, String>, settings: &Settings) -> Vec<Candidate> {
        let mut out = Vec::new();
        let mut covered = HashSet::new();
        for raw in worktree_candidates(model, prs, heads) {
            let check = raw.blocked.is_none().then(clean);
            if let Some(c) = candidate(model, raw, check, settings) {
                if c.blocked.is_none() {
                    covered.insert(c.worktree_id.clone());
                }
                out.push(c);
            }
        }
        out.extend(stale_candidates(model, prs, &covered, &HashMap::new(), settings, NOW));
        out
    }

    fn ids(candidates: &[Candidate]) -> Vec<&str> {
        let mut ids: Vec<&str> = candidates.iter().map(|c| c.id.as_str()).collect();
        ids.sort();
        ids
    }

    #[test]
    fn off_until_turned_on() {
        let s = Settings::default();
        assert!(!s.auto_merged && !s.auto_stale && !s.automatic());
        assert_eq!(s.stale_days, 3);
        let saved: Saved = serde_json::from_str("{}").unwrap();
        assert!(!saved.settings.automatic());
    }

    #[test]
    fn never_touches_main_checkouts_or_group_folders() {
        let fences = Fences { dirs: vec!["/data/groups".into(), "/home/me/projects/orchestrator".into()], leaders: HashSet::new() };
        assert!(fences.fenced(Path::new("/data/groups/g1")));
        assert!(fences.fenced(Path::new("/home/me/projects/orchestrator")));
        assert!(!fences.fenced(Path::new("/home/me/projects/app")));

        let mut group = project("group", "/data/groups/g1");
        group.protected = true;
        let model = Model {
            projects: vec![project("app", "/p/app"), group],
            places: vec![
                // A main checkout whose branch GitHub calls merged.
                place("app-main", "app", "release", true),
                place("g-main", "group", "main", true),
                place("g-wt", "group", "feature", false),
            ],
            sessions: vec![
                session("old-on-main", "app-main", AgentStatus::Finished, 9),
                session("g-old", "g-main", AgentStatus::Finished, 9),
                session("g-wt-old", "g-wt", AgentStatus::Finished, 9),
            ],
        };
        let prs = HashMap::from([
            ("app".to_string(), found(&[("release", PrState::Merged(pr(1, "a")))])),
            ("group".to_string(), found(&[("feature", PrState::Merged(pr(2, "b")))])),
        ]);
        let heads = HashMap::from([("app-main".to_string(), "a".to_string()), ("g-wt".to_string(), "b".to_string())]);
        let plan = plan(&model, &prs, &heads, &on());
        // The main checkout's old session may be archived; the checkout
        // itself never goes, and nothing in the group's folder is touched.
        assert_eq!(ids(&plan), ["stale:old-on-main"]);
        assert!(plan.iter().all(|c| c.kind == Kind::Stale || !c.is_main));
    }

    #[test]
    fn a_project_an_orchestrator_lives_in_is_protected() {
        let fences = Fences { dirs: vec![], leaders: HashSet::from(["lead".to_string()]) };
        let projects = vec![
            Project { id: "o".to_string().into(), name: "orch".into(), repo_path: "/p/orch".into(), sort_order: 0 },
            Project { id: "a".to_string().into(), name: "app".into(), repo_path: "/p/app".into(), sort_order: 1 },
        ];
        let worktrees = vec![
            Worktree { id: "o-main".to_string().into(), project_id: "o".to_string().into(), path: "/p/orch".into(), branch: "main".into(), is_main: true, sort_order: 0 },
            Worktree { id: "a-main".to_string().into(), project_id: "a".to_string().into(), path: "/p/app".into(), branch: "main".into(), is_main: true, sort_order: 0 },
        ];
        let agent = |id: &str, wt: &str, role: &str| -> Agent {
            serde_json::from_value(json!({
                "id": id, "worktree_id": wt, "name": id, "status": "finished", "archived": false,
                "status_changed_at": NOW - 9 * DAY_MS, "session_id": null, "role": role, "sort_order": 0, "alive": false,
            }))
            .unwrap()
        };
        let model = Model::of(projects, worktrees, vec![agent("boss", "o-main", "orchestrator"), agent("w", "o-main", "worker"), agent("x", "a-main", "worker"), agent("lead", "a-main", "worker")], &fences);
        // A session that leads a task stays; its project is tidied all the same.
        assert!(model.project("o").unwrap().protected);
        assert!(!model.project("a").unwrap().protected);
        assert_eq!(ids(&plan(&model, &HashMap::new(), &HashMap::new(), &on())), ["stale:x"]);
    }

    #[test]
    fn stale_means_finished_seen_and_old() {
        let mut unseen = session("unseen", "m", AgentStatus::Finished, 9);
        unseen.unseen = true;
        let mut archived = session("archived", "m", AgentStatus::Finished, 9);
        archived.archived = true;
        let mut orchestrator = session("orch", "m", AgentStatus::Finished, 9);
        orchestrator.orchestrator = true;
        let mut never = session("never", "m", AgentStatus::Fresh, 0);
        never.changed_at = 0;
        let model = Model {
            projects: vec![project("p", "/p")],
            places: vec![place("m", "p", "main", true)],
            sessions: vec![
                session("old", "m", AgentStatus::Finished, 4),
                session("died", "m", AgentStatus::Terminated, 30),
                session("recent", "m", AgentStatus::Finished, 2),
                unseen,
                archived,
                orchestrator,
                never,
            ],
        };
        let found = plan(&model, &HashMap::new(), &HashMap::new(), &on());
        assert_eq!(ids(&found), ["stale:died", "stale:old"]);
        assert!(found.iter().all(|c| c.auto));
        let week = Settings { stale_days: 7, ..on() };
        assert_eq!(ids(&plan(&model, &HashMap::new(), &HashMap::new(), &week)), ["stale:died"]);
        let off = Settings::default();
        assert!(plan(&model, &HashMap::new(), &HashMap::new(), &off).iter().all(|c| !c.auto));
    }

    #[test]
    fn a_restored_session_is_not_archived_again_on_its_own() {
        let model = Model {
            projects: vec![project("p", "/p")],
            places: vec![place("m", "p", "main", true)],
            sessions: vec![session("back", "m", AgentStatus::Finished, 9), session("used", "m", AgentStatus::Finished, 8)],
        };
        let used = model.sessions[1].changed_at - DAY_MS;
        let restored = HashMap::from([("back".to_string(), model.sessions[0].changed_at), ("used".to_string(), used)]);
        let found = stale_candidates(&model, &HashMap::new(), &HashSet::new(), &restored, &on(), NOW);
        let auto: Vec<(&str, bool)> = found.iter().map(|c| (c.id.as_str(), c.auto)).collect();
        // Still offered; only one that's been used since is archived on its own again.
        assert_eq!(auto, [("stale:back", false), ("stale:used", true)]);
    }

    #[test]
    fn a_busy_worktree_is_left_alone() {
        let model = Model {
            projects: vec![project("p", "/p")],
            places: vec![place("m", "p", "main", true), place("w", "p", "done", false)],
            sessions: vec![
                session("old", "m", AgentStatus::Finished, 9),
                session("asking", "m", AgentStatus::NeedsFeedback, 0),
                session("wt-old", "w", AgentStatus::Finished, 9),
                session("wt-busy", "w", AgentStatus::Running, 0),
            ],
        };
        let prs = HashMap::from([("p".to_string(), found(&[("done", PrState::Merged(pr(3, "s")))]))]);
        let heads = HashMap::from([("w".to_string(), "s".to_string())]);
        let found = plan(&model, &prs, &heads, &on());
        assert_eq!(ids(&found), ["merged:w"]);
        assert_eq!(found[0].blocked.as_deref(), Some("wt-busy is working"));
        assert!(!found[0].auto);
    }

    #[test]
    fn merged_closed_and_empty_worktrees() {
        let mut gone = session("gone", "empty", AgentStatus::Finished, 1);
        gone.archived = true;
        let model = Model {
            projects: vec![project("p", "/p")],
            places: vec![
                place("main", "p", "main", true),
                place("merged", "p", "feat", false),
                place("closed", "p", "nope", false),
                place("open", "p", "wip", false),
                place("empty", "p", "spike", false),
                place("default", "p", "main", false),
            ],
            sessions: vec![
                session("m1", "merged", AgentStatus::Finished, 1),
                session("c1", "closed", AgentStatus::Finished, 9),
                session("o1", "open", AgentStatus::Finished, 9),
                gone,
            ],
        };
        let prs = HashMap::from([(
            "p".to_string(),
            found(&[
                ("feat", PrState::Merged(pr(1, "h"))),
                ("nope", PrState::Closed(pr(2, "x"))),
                ("wip", PrState::Open(pr(3, "y"))),
                ("main", PrState::Merged(pr(4, "z"))),
            ]),
        )]);
        let heads = HashMap::from([("merged".to_string(), "h".to_string())]);
        let found = plan(&model, &prs, &heads, &on());
        // Sessions in a worktree that goes go with it; an open PR keeps its
        // sessions; the default branch never goes.
        assert_eq!(ids(&found), ["closed:closed", "empty:empty", "merged:merged"]);
        let by = |id: &str| found.iter().find(|c| c.id == id).unwrap();
        assert!(by("merged:merged").auto);
        assert_eq!(by("merged:merged").sessions, vec![Named { id: "m1".into(), name: "m1".into() }]);
        assert!(!by("closed:closed").auto, "closed is only ever a suggestion");
        assert!(!by("empty:empty").auto);
        assert_eq!(by("empty:empty").archived, 1);
    }

    #[test]
    fn a_merge_is_kept_when_stacked_on_or_moved_on() {
        let model = Model {
            projects: vec![project("p", "/p")],
            places: vec![place("a", "p", "base", false), place("b", "p", "moved", false), place("c", "p", "unread", false)],
            sessions: vec![session("s", "b", AgentStatus::Finished, 9)],
        };
        let mut prs = ProjectPrs { default_branch: Some("main".into()), ..Default::default() };
        prs.open_bases.insert("base".into(), 7);
        prs.branches.insert("base".into(), PrState::Merged(pr(1, "a")));
        prs.branches.insert("moved".into(), PrState::Merged(pr(2, "b")));
        prs.branches.insert("unread".into(), PrState::Merged(pr(3, "c")));
        let prs = HashMap::from([("p".to_string(), Lookup::Found(prs))]);
        let heads = HashMap::from([("a".to_string(), "a".to_string()), ("b".to_string(), "b2".to_string())]);
        let found = plan(&model, &prs, &heads, &on());
        let blocked = |id: &str| found.iter().find(|c| c.id == id).unwrap().blocked.clone();
        assert_eq!(blocked("merged:a").as_deref(), Some("PR #7 is stacked on it"));
        assert_eq!(blocked("merged:b").as_deref(), Some("it has moved on from the PR's last commit"));
        assert_eq!(blocked("merged:c").as_deref(), Some("its HEAD couldn't be read"));
        assert!(found.iter().filter(|c| c.kind == Kind::Merged).all(|c| !c.auto));
        // A worktree that can't go still lets its old sessions be archived.
        assert!(found.iter().any(|c| c.id == "stale:s"));
    }

    #[test]
    fn unknown_pull_requests_leave_branches_alone() {
        let model = Model {
            projects: vec![project("p", "/p"), project("local", "/l")],
            places: vec![place("m", "p", "main", true), place("w", "p", "feat", false), place("lw", "local", "spike", false)],
            sessions: vec![
                session("main-old", "m", AgentStatus::Finished, 9),
                session("wt-old", "w", AgentStatus::Finished, 9),
                session("local-old", "lw", AgentStatus::Finished, 9),
            ],
        };
        let prs = HashMap::from([
            ("p".to_string(), Lookup::Failed("GitHub is down".into())),
            ("local".to_string(), Lookup::NotGithub),
        ]);
        // GitHub couldn't say: only the main checkout's session. A repo
        // that isn't on GitHub has no pull requests to wait for.
        assert_eq!(ids(&plan(&model, &prs, &HashMap::new(), &on())), ["stale:local-old", "stale:main-old"]);
    }

    #[test]
    fn checks_decide_what_would_be_lost() {
        let dirty = WorktreeCheck { changes: 2, ..clean() };
        let ahead = WorktreeCheck { ahead: 3, ..clean() };
        let running = WorktreeCheck { processes: vec![nebula_core::WorktreeProcess { pid: 1, name: "cargo".into() }], ..clean() };
        assert_eq!(check_blocks(Kind::Merged, &dirty).as_deref(), Some("2 uncommitted changes"));
        assert_eq!(check_blocks(Kind::Merged, &ahead), None, "a merged branch's commits are on GitHub");
        assert_eq!(check_blocks(Kind::Closed, &dirty), None, "a closed one shows what's lost and asks");
        assert_eq!(check_blocks(Kind::Closed, &running).as_deref(), Some("cargo is running in it"));
        assert_eq!(check_blocks(Kind::Empty, &ahead).as_deref(), Some("it has work of its own"));
        assert_eq!(check_blocks(Kind::Empty, &WorktreeCheck::default()).as_deref(), Some("it has work of its own"));
        assert_eq!(check_blocks(Kind::Empty, &clean()), None);
    }

    #[test]
    fn asks_github_about_every_branch_in_one_query() {
        let branches = vec!["feat".to_string(), "fan/main".to_string(), "say \"hi\"".to_string()];
        let query = pr_query(&branches);
        assert!(query.contains(r#"b0: pullRequests(headRefName: "feat""#));
        assert!(query.contains(r#"b1: pullRequests(headRefName: "fan/main""#));
        assert!(query.contains(r#"f1: pullRequests(headRefName: "main""#));
        assert!(query.contains(r#"b2: pullRequests(headRefName: "say \"hi\"""#));
        assert!(!query.contains("f0:") && !query.contains("f2:"));
    }

    #[test]
    fn reads_what_github_says_about_each_branch() {
        let node = |number: u64, state: &str, head: &str, fork: Option<&str>| {
            json!({
                "number": number, "url": format!("https://github.com/o/r/pull/{number}"), "title": "t", "state": state,
                "isCrossRepository": fork.is_some(), "headRefName": head, "headRefOid": format!("sha{number}"),
                "headRepositoryOwner": { "login": fork.unwrap_or("o") }, "mergedAt": "2026-12-10T00:00:00Z", "closedAt": "2026-12-11T00:00:00Z",
            })
        };
        let answer = json!({ "data": { "repository": {
            "defaultBranchRef": { "name": "main" },
            "open": { "nodes": [{ "number": 9, "baseRefName": "feat" }] },
            // Merged after an earlier closed one: merged.
            "b0": { "nodes": [node(5, "MERGED", "feat", None), node(2, "CLOSED", "feat", None)] },
            // An open one wins over an older merge.
            "b1": { "nodes": [node(8, "OPEN", "again", None), node(3, "MERGED", "again", None)] },
            // A fork's PR from a branch of the same name isn't ours.
            "b2": { "nodes": [node(6, "MERGED", "fix", Some("stranger"))] },
            // A fork's checkout matches its owner's PR.
            "b3": { "nodes": [] },
            "f3": { "nodes": [node(7, "CLOSED", "main", Some("fan")), node(4, "MERGED", "main", Some("other"))] },
            "b4": { "nodes": [] },
        } } });
        let branches: Vec<String> = ["feat", "again", "fix", "fan/main", "none"].map(String::from).to_vec();
        let mut prs = ProjectPrs::default();
        parse_prs(&answer, &branches, &mut prs);
        assert_eq!(prs.default_branch.as_deref(), Some("main"));
        assert_eq!(prs.open_bases.get("feat"), Some(&9));
        let merged = PrRef { number: 5, url: "https://github.com/o/r/pull/5".into(), title: "t".into(), head_sha: "sha5".into(), at: "2026-12-10T00:00:00Z".into() };
        assert_eq!(prs.branches["feat"], PrState::Merged(merged));
        assert!(matches!(&prs.branches["again"], PrState::Open(p) if p.number == 8));
        assert_eq!(prs.branches["fix"], PrState::None);
        assert!(matches!(&prs.branches["fan/main"], PrState::Closed(p) if p.number == 7 && p.at == "2026-12-11T00:00:00Z"));
        assert_eq!(prs.branches["none"], PrState::None);
    }
}
