//! Decisions: your agents' pull requests that are ready for you, one per
//! screen on the phone, and the three answers to each. **Keep** merges it,
//! **Tune** sends the session on its branch a change to make, **Cut**
//! closes it. Keep and Cut then archive the branch's sessions and delete its
//! worktree, when nebula's check finds nothing there to lose.
//!
//! Ready means GitHub calls it `MERGEABLE` with no check failing or still
//! running, and no session on its branch is mid-turn or waiting on you. Only
//! your own pull requests whose branch has a nebula worktree are asked
//! about: one GraphQL query per project, a field per branch, so a pull
//! request opened a moment ago is there at once (search lags).

use crate::api::AppState;
use crate::launch;
use crate::screen::{self, Conflict};
use anyhow::{bail, Context, Result};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use nebula_core::{Agent, AgentId, AgentKind, AgentRole, AgentStatus, ClientRequest, Project, ProjectId, Worktree, WorktreeCheck};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// How long a project's answer from GitHub is reused. Sessions are read
/// fresh every time: a Tune shows at once.
const FRESH_FOR: Duration = Duration::from_secs(30);
/// Projects asked of GitHub at once.
const AT_ONCE: usize = 6;
/// A merge or close: GitHub can take a while on a big repo.
const ACT_TIMEOUT: Duration = Duration::from_secs(90);
/// After archiving, for the sessions' processes to leave the worktree
/// before the check looks for any.
const ARCHIVE_SETTLE: Duration = Duration::from_millis(1500);
/// The most of a reason for closing that goes to GitHub.
const MAX_REASON: usize = 4000;

/// What each pull request is asked: enough to decide on it, and the rollup
/// of its checks counted by state (one number each, never the contexts).
const FIELDS: &str = "number url title state isDraft headRefName headRefOid baseRefName isCrossRepository \
    author { login } createdAt updatedAt additions deletions changedFiles mergeable mergeStateStatus reviewDecision \
    commits(last: 1) { nodes { commit { statusCheckRollup { state contexts { \
    checkRunCountsByState { state count } statusContextCountsByState { state count } } } } } }";

/// The repo's own name for `gh --repo`, and how you merge there by default
/// (what GitHub's merge button offers you first).
const REPO_FIELDS: &str = "nameWithOwner viewerDefaultMergeMethod";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/decisions", get(queue))
        .route("/decisions/{project}/{number}/keep", post(keep))
        .route("/decisions/{project}/{number}/tune", post(tune))
        .route("/decisions/{project}/{number}/cut", post(cut))
}

// -- what the phone gets --

/// One pull request to decide on.
#[derive(Debug, Serialize)]
pub struct Decision {
    pub project_id: String,
    pub project: String,
    /// The worktree on its branch.
    pub worktree_id: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub head: String,
    /// The commit GitHub has at its head. Keep and Cut act only while it's
    /// still this one, so a push after you looked is never merged unseen.
    pub head_sha: String,
    pub base: String,
    /// RFC 3339.
    pub created_at: String,
    pub updated_at: String,
    pub additions: u64,
    pub deletions: u64,
    pub changed_files: u64,
    /// MERGEABLE, CONFLICTING, or UNKNOWN while GitHub works it out.
    pub mergeable: String,
    /// GitHub's merge state: CLEAN, BLOCKED (its rules aren't met yet),
    /// BEHIND, UNSTABLE, DIRTY, ...
    pub merge_state: String,
    /// The checks' rollup: passing, failing or pending. None: no checks.
    pub checks: Option<&'static str>,
    pub check_counts: CheckCounts,
    /// GitHub's review decision, where the repo asks for reviews.
    pub review: Option<String>,
    /// How Keep merges: merge, squash or rebase.
    pub merge_method: &'static str,
    /// Why it can't be kept yet. Empty: it's ready.
    pub blockers: Vec<String>,
    /// The session that owns the branch: the latest active one there.
    pub owner: Option<String>,
    /// What that session said last.
    pub summary: Option<String>,
    /// An agent's review of it (#18), once there is one.
    pub review_summary: Option<String>,
    /// Checks' evidence, such as before and after images (#19), once there
    /// is some.
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct CheckCounts {
    pub passed: u32,
    pub failed: u32,
    pub pending: u32,
}

#[derive(Debug, Serialize)]
pub struct Evidence {
    pub label: String,
    /// An image's address.
    pub image: String,
}

#[derive(Serialize)]
pub struct QueueView {
    /// Ready, in the order to decide them: oldest first, except that one
    /// another is stacked on comes before it.
    pub ready: Vec<Decision>,
    /// Your other open pull requests from nebula worktrees, with why each
    /// isn't ready, oldest first.
    pub waiting: Vec<Decision>,
    /// Projects GitHub couldn't be asked about.
    pub errors: Vec<Trouble>,
}

#[derive(Serialize)]
pub struct Trouble {
    pub project_id: String,
    pub project: String,
    pub error: String,
}

/// What Keep or Cut tidied up after itself.
#[derive(Debug, Default, Serialize)]
pub struct Cleanup {
    pub worktree_id: String,
    /// Sessions archived (undoable from Archived).
    pub archived: Vec<String>,
    /// The worktree left the disk.
    pub deleted: bool,
    /// What the check found, when the worktree was kept for you to look at.
    pub check: Option<WorktreeCheck>,
    /// A step that failed, and why.
    pub error: Option<String>,
}

#[derive(Serialize)]
struct Done {
    cleanup: Cleanup,
    /// Why the branch on GitHub is still there after a Keep.
    branch_error: Option<String>,
}

// -- what GitHub says --

#[derive(Debug, Clone)]
struct Repo {
    /// `owner/name`.
    name: String,
    viewer: String,
    method: &'static str,
    prs: Vec<Pr>,
}

#[derive(Debug, Clone)]
struct Pr {
    number: u64,
    url: String,
    title: String,
    /// OPEN, CLOSED or MERGED.
    state: String,
    draft: bool,
    head: String,
    head_sha: String,
    base: String,
    cross_repo: bool,
    author: String,
    created_at: String,
    updated_at: String,
    additions: u64,
    deletions: u64,
    changed_files: u64,
    mergeable: String,
    merge_state: String,
    review: Option<String>,
    rollup: Option<&'static str>,
    counts: CheckCounts,
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_string()
}

fn merge_method(v: Option<&str>) -> &'static str {
    match v {
        Some("SQUASH") => "squash",
        Some("REBASE") => "rebase",
        _ => "merge",
    }
}

fn tally(counts: &mut CheckCounts, state: &str, n: u32) {
    match state {
        "SUCCESS" | "NEUTRAL" | "SKIPPED" | "COMPLETED" => counts.passed += n,
        "PENDING" | "EXPECTED" | "QUEUED" | "IN_PROGRESS" | "WAITING" | "REQUESTED" => counts.pending += n,
        _ => counts.failed += n,
    }
}

fn parse_pr(v: &Value) -> Option<Pr> {
    let number = v["number"].as_u64()?;
    let rollup = v.pointer("/commits/nodes/0/commit/statusCheckRollup").filter(|r| r.is_object());
    let mut counts = CheckCounts::default();
    if let Some(contexts) = rollup.map(|r| &r["contexts"]) {
        for by in ["checkRunCountsByState", "statusContextCountsByState"] {
            for c in contexts[by].as_array().into_iter().flatten() {
                let n = c["count"].as_u64().unwrap_or_default() as u32;
                if n > 0 {
                    tally(&mut counts, c["state"].as_str().unwrap_or_default(), n);
                }
            }
        }
    }
    Some(Pr {
        number,
        url: text(v, "url"),
        title: text(v, "title"),
        state: text(v, "state"),
        draft: v["isDraft"].as_bool().unwrap_or(false),
        head: text(v, "headRefName"),
        head_sha: text(v, "headRefOid"),
        base: text(v, "baseRefName"),
        cross_repo: v["isCrossRepository"].as_bool().unwrap_or(false),
        author: text(&v["author"], "login"),
        created_at: text(v, "createdAt"),
        updated_at: text(v, "updatedAt"),
        additions: v["additions"].as_u64().unwrap_or_default(),
        deletions: v["deletions"].as_u64().unwrap_or_default(),
        changed_files: v["changedFiles"].as_u64().unwrap_or_default(),
        mergeable: text(v, "mergeable"),
        merge_state: text(v, "mergeStateStatus"),
        review: Some(text(v, "reviewDecision")).filter(|r| !r.is_empty()),
        rollup: rollup.and_then(|r| r["state"].as_str()).map(|state| match state {
            "SUCCESS" => "passing",
            "FAILURE" | "ERROR" => "failing",
            _ => "pending",
        }),
        counts,
    })
}

/// The repo and its pull requests, from either query: `b0`, `b1`, … (one
/// per branch) or `pullRequest` (one by number).
fn parse_repo(answer: &Value) -> Result<Repo> {
    let data = &answer["data"];
    let repo = &data["repository"];
    let Some(fields) = repo.as_object() else { bail!("GitHub sent no repository") };
    let mut prs: Vec<Pr> = fields
        .iter()
        .filter(|(key, _)| key.starts_with('b') && key[1..].parse::<u32>().is_ok())
        .flat_map(|(_, list)| list["nodes"].as_array().cloned().unwrap_or_default())
        .filter_map(|v| parse_pr(&v))
        .chain(parse_pr(&repo["pullRequest"]))
        .collect();
    prs.sort_by_key(|p| p.number);
    prs.dedup_by_key(|p| p.number);
    Ok(Repo {
        name: text(repo, "nameWithOwner"),
        viewer: text(&data["viewer"], "login"),
        method: merge_method(repo["viewerDefaultMergeMethod"].as_str()),
        prs,
    })
}

/// The open pull requests whose head is one of `branches`. Each name goes
/// in as a GraphQL string literal, whose escapes are JSON's.
fn branches_query(branches: &[String]) -> String {
    let lists: String = branches
        .iter()
        .enumerate()
        .map(|(i, branch)| {
            let name = serde_json::to_string(branch).unwrap_or_default();
            format!("b{i}: pullRequests(states: OPEN, headRefName: {name}, first: 3) {{ nodes {{ {FIELDS} }} }} ")
        })
        .collect();
    format!(
        "query($owner: String!, $repo: String!) {{ viewer {{ login }} \
         repository(owner: $owner, name: $repo) {{ {REPO_FIELDS} {lists}}} }}"
    )
}

fn one_query() -> String {
    format!(
        "query($owner: String!, $repo: String!, $number: Int!) {{ viewer {{ login }} \
         repository(owner: $owner, name: $repo) {{ {REPO_FIELDS} pullRequest(number: $number) {{ {FIELDS} }} }} }}"
    )
}

/// A project's answer, kept for [`FRESH_FOR`], with the branches it was
/// asked for.
struct Cached {
    at: Instant,
    branches: Vec<String>,
    repo: Repo,
}

static CACHE: LazyLock<Mutex<HashMap<String, Cached>>> = LazyLock::new(Default::default);
/// One build at a time: a second one waiting finds the first's answers.
static BUILDING: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);
static GITHUB: LazyLock<tokio::sync::Semaphore> = LazyLock::new(|| tokio::sync::Semaphore::new(AT_ONCE));

fn forget(project: &str) {
    CACHE.lock().remove(project);
}

/// Your open pull requests on a project's nebula branches.
async fn branch_prs(project: &str, checkout: &std::path::Path, branches: Vec<String>, fresh: bool) -> Result<Repo> {
    if !fresh {
        let cache = CACHE.lock();
        if let Some(hit) = cache.get(project).filter(|c| c.at.elapsed() < FRESH_FOR && c.branches == branches) {
            return Ok(hit.repo.clone());
        }
    }
    let _turn = GITHUB.acquire().await?;
    let repo = parse_repo(&crate::prs::graphql(checkout, &branches_query(&branches), &[]).await?)?;
    CACHE.lock().insert(project.to_string(), Cached { at: Instant::now(), branches, repo: repo.clone() });
    Ok(repo)
}

/// One pull request, asked of GitHub now.
async fn one_pr(checkout: &std::path::Path, number: u64) -> Result<(Repo, Pr)> {
    let mut repo = parse_repo(&crate::prs::graphql(checkout, &one_query(), &[("number", number.to_string())]).await?)?;
    let pr = repo.prs.pop().ok_or_else(|| Conflict("No such pull request on this repo.".into()))?;
    Ok((repo, pr))
}

fn not_on_github(e: &anyhow::Error) -> bool {
    e.downcast_ref::<Conflict>().is_some_and(|c| c.0.contains("isn't on GitHub"))
}

// -- deciding --

/// A session on the branch, as the rules need it.
#[derive(Debug, Clone)]
struct Session {
    id: String,
    name: String,
    status: AgentStatus,
    changed_at: i64,
}

/// The live worker sessions in a worktree. Orchestrators coordinate; they
/// never own a branch.
fn sessions_in(agents: &[Agent], worktree: &Worktree) -> Vec<Session> {
    agents
        .iter()
        .filter(|a| a.worktree_id == worktree.id && !a.archived && a.role != AgentRole::Orchestrator)
        .map(|a| Session { id: a.id.to_string(), name: a.name.clone(), status: a.status, changed_at: a.status_changed_at })
        .collect()
}

fn owner(sessions: &[Session]) -> Option<&Session> {
    sessions.iter().max_by_key(|s| s.changed_at)
}

/// A Tune sent: the pull request stays out of the queue until that
/// session's next turn ends.
#[derive(Debug, Clone)]
struct Tuned {
    agent: String,
    /// Epoch ms, just before the message went.
    at: i64,
}

static TUNED: LazyLock<Mutex<HashMap<(String, u64), Tuned>>> = LazyLock::new(Default::default);

fn busy(status: AgentStatus) -> bool {
    matches!(status, AgentStatus::Running | AgentStatus::NeedsFeedback)
}

/// The tuned session, while its turn since the Tune hasn't ended.
fn still_tuning<'a>(tuned: &Tuned, sessions: &'a [Session]) -> Option<&'a Session> {
    let s = sessions.iter().find(|s| s.id == tuned.agent)?;
    let ended = s.changed_at > tuned.at && !busy(s.status);
    (!ended).then_some(s)
}

/// Why a pull request can't be kept now; none when it's ready.
fn blockers(pr: &Pr, sessions: &[Session], tuned: Option<&Tuned>) -> Vec<String> {
    let mut why = Vec::new();
    if pr.state != "OPEN" {
        why.push(format!("It's {} already.", pr.state.to_lowercase()));
        return why;
    }
    if pr.draft {
        why.push("It's a draft.".into());
    }
    match pr.mergeable.as_str() {
        "MERGEABLE" => {}
        "CONFLICTING" => why.push(format!("It conflicts with {}.", pr.base)),
        _ => why.push("GitHub is still working out whether it merges cleanly.".into()),
    }
    match pr.rollup {
        None | Some("passing") => {}
        Some("failing") => why.push(match pr.counts.failed {
            0 => "A check is failing.".into(),
            1 => "1 check is failing.".into(),
            n => format!("{n} checks are failing."),
        }),
        Some(_) => why.push("Its checks are still running.".into()),
    }
    for s in sessions {
        match s.status {
            AgentStatus::Running => why.push(format!("{} is still working on it.", s.name)),
            AgentStatus::NeedsFeedback => why.push(format!("{} is waiting on you.", s.name)),
            _ => {}
        }
    }
    if let Some(s) = tuned.and_then(|t| still_tuning(t, sessions)).filter(|s| !busy(s.status)) {
        why.push(format!("You tuned it: it's back once {}'s turn ends.", s.name));
    }
    why
}

/// A pull request as a decision, when it's yours and its branch has a
/// nebula worktree. A fork's is someone else's to change.
fn decide(project: &Project, repo: &Repo, pr: &Pr, worktrees: &[Worktree], agents: &[Agent]) -> Option<Decision> {
    if pr.cross_repo || repo.viewer.is_empty() || pr.author != repo.viewer {
        return None;
    }
    let worktree = worktrees.iter().find(|w| w.project_id == project.id && !w.is_main && w.branch == pr.head)?;
    let sessions = sessions_in(agents, worktree);
    let tuned = TUNED.lock().get(&(project.id.to_string(), pr.number)).cloned();
    Some(Decision {
        project_id: project.id.to_string(),
        project: project.name.clone(),
        worktree_id: worktree.id.to_string(),
        number: pr.number,
        title: pr.title.clone(),
        url: pr.url.clone(),
        head: pr.head.clone(),
        head_sha: pr.head_sha.clone(),
        base: pr.base.clone(),
        created_at: pr.created_at.clone(),
        updated_at: pr.updated_at.clone(),
        additions: pr.additions,
        deletions: pr.deletions,
        changed_files: pr.changed_files,
        mergeable: pr.mergeable.clone(),
        merge_state: pr.merge_state.clone(),
        checks: pr.rollup,
        check_counts: pr.counts.clone(),
        review: pr.review.clone(),
        merge_method: repo.method,
        blockers: blockers(pr, &sessions, tuned.as_ref()),
        owner: owner(&sessions).map(|s| s.id.clone()),
        summary: None,
        review_summary: None,
        evidence: Vec::new(),
    })
}

/// Fills in what the owning session said last (its transcript's
/// headline), and the seams later work fills: an agent's review (#18) and
/// the checks' evidence (#19).
async fn annotate(state: &AppState, decisions: &mut [Decision], agents: &[Agent]) {
    let wanted: Vec<(usize, String)> = decisions
        .iter()
        .enumerate()
        .filter_map(|(i, d)| {
            let agent = agents.iter().find(|a| Some(a.id.as_str()) == d.owner.as_deref())?;
            (agent.kind == AgentKind::Claude).then_some((i, agent.session_id.clone()?))
        })
        .collect();
    let transcripts = state.hub.transcripts.clone();
    let lines = tokio::task::spawn_blocking(move || {
        wanted.into_iter().map(|(i, sid)| (i, transcripts.headline(&sid, false))).collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    for (i, line) in lines {
        decisions[i].summary = line;
    }
}

/// Oldest first; a pull request stacked on another (its base is the
/// other's head) comes after the one it's stacked on.
fn order(mut list: Vec<Decision>) -> Vec<Decision> {
    list.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.project_id.cmp(&b.project_id)).then(a.number.cmp(&b.number)));
    fn place(i: usize, list: &[Decision], placed: &mut [bool], out: &mut Vec<usize>) {
        if placed[i] {
            return;
        }
        placed[i] = true;
        let d = &list[i];
        if let Some(under) = list.iter().position(|o| o.project_id == d.project_id && o.head == d.base) {
            place(under, list, placed, out);
        }
        out.push(i);
    }
    let mut placed = vec![false; list.len()];
    let mut out = Vec::with_capacity(list.len());
    for i in 0..list.len() {
        place(i, &list, &mut placed, &mut out);
    }
    let mut slots: Vec<Option<Decision>> = list.into_iter().map(Some).collect();
    out.into_iter().filter_map(|i| slots[i].take()).collect()
}

/// The queue: every project with a feature worktree asked of GitHub (or
/// its answer from the last 30 s), then weighed against the sessions as
/// they are now.
async fn build(state: &AppState, fresh: bool) -> Result<QueueView> {
    let (projects, worktrees, agents) = crate::daemon::snapshot().await?;
    let answers = {
        let _one = BUILDING.lock().await;
        let mut jobs = tokio::task::JoinSet::new();
        for p in &projects {
            let mut branches: Vec<String> =
                worktrees.iter().filter(|w| w.project_id == p.id && !w.is_main).map(|w| w.branch.clone()).collect();
            if branches.is_empty() {
                continue;
            }
            branches.sort();
            branches.dedup();
            let (id, checkout) = (p.id.to_string(), p.repo_path.clone());
            jobs.spawn(async move {
                let answer = branch_prs(&id, &checkout, branches, fresh).await;
                (id, answer)
            });
        }
        let mut answers = Vec::new();
        while let Some(joined) = jobs.join_next().await {
            answers.extend(joined.ok());
        }
        answers
    };

    let mut decisions = Vec::new();
    let mut errors = Vec::new();
    let mut open = Vec::new();
    for (id, answer) in answers {
        let Some(project) = projects.iter().find(|p| p.id.as_str() == id) else { continue };
        match answer {
            Ok(repo) => {
                for pr in &repo.prs {
                    open.push((id.clone(), pr.number));
                    decisions.extend(decide(project, &repo, pr, &worktrees, &agents));
                }
            }
            Err(e) if not_on_github(&e) => {}
            Err(e) => errors.push(Trouble { project_id: id.clone(), project: project.name.clone(), error: format!("{e:#}") }),
        }
    }
    // A Tune is forgotten once its turn has ended, or its pull request is
    // no longer open on a branch here.
    TUNED.lock().retain(|key, tuned| {
        open.contains(key)
            && decisions.iter().filter(|d| (d.project_id.as_str(), d.number) == (key.0.as_str(), key.1)).any(|d| {
                let w = worktrees.iter().find(|w| w.id.as_str() == d.worktree_id);
                w.is_some_and(|w| still_tuning(tuned, &sessions_in(&agents, w)).is_some())
            })
    });
    annotate(state, &mut decisions, &agents).await;
    let (ready, waiting): (Vec<_>, Vec<_>) = decisions.into_iter().partition(|d| d.blockers.is_empty());
    errors.sort_by(|a, b| a.project.cmp(&b.project));
    Ok(QueueView { ready: order(ready), waiting: order(waiting), errors })
}

// -- handlers --

type ApiResult<T> = Result<T, (StatusCode, String)>;

fn refused(e: anyhow::Error) -> (StatusCode, String) {
    match e.downcast_ref::<Conflict>() {
        Some(conflict) => (StatusCode::CONFLICT, conflict.to_string()),
        None => (StatusCode::BAD_GATEWAY, format!("{e:#}")),
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct QueueQuery {
    /// Ask GitHub again rather than reuse its last answers.
    fresh: bool,
}

async fn queue(State(state): State<AppState>, Query(query): Query<QueueQuery>) -> ApiResult<Json<QueueView>> {
    Ok(Json(build(&state, query.fresh).await.map_err(refused)?))
}

/// One pull request as a decision, asked of GitHub now (`fresh`) or taken
/// from the last answer, with the project's checkout.
async fn current(state: &AppState, project: &str, number: u64, fresh: bool) -> ApiResult<(Decision, Repo)> {
    let id = ProjectId::from(project.to_string());
    let checkout = state.hub.project_path(&id).ok_or((StatusCode::NOT_FOUND, "no such project".into()))?;
    let (projects, worktrees, agents) = crate::daemon::snapshot().await.map_err(refused)?;
    let project = projects.into_iter().find(|p| p.id == id).ok_or((StatusCode::NOT_FOUND, "no such project".into()))?;
    let cached = if fresh {
        None
    } else {
        let cache = CACHE.lock();
        cache
            .get(id.as_str())
            .filter(|c| c.at.elapsed() < FRESH_FOR)
            .and_then(|c| c.repo.prs.iter().find(|p| p.number == number).map(|pr| (c.repo.clone(), pr.clone())))
    };
    let (repo, pr) = match cached {
        Some(hit) => hit,
        None => one_pr(&checkout, number).await.map_err(refused)?,
    };
    let mut decision = decide(&project, &repo, &pr, &worktrees, &agents).ok_or((
        StatusCode::CONFLICT,
        "That isn't one of your pull requests from a nebula worktree.".into(),
    ))?;
    annotate(state, std::slice::from_mut(&mut decision), &agents).await;
    Ok((decision, repo))
}

#[derive(Deserialize)]
struct Act {
    /// The head commit the phone showed.
    head_sha: String,
    /// Cut: why, posted on the pull request as a comment.
    #[serde(default)]
    reason: String,
}

fn unchanged(decision: &Decision, shown: &str) -> ApiResult<()> {
    if decision.head_sha != shown {
        return Err((
            StatusCode::CONFLICT,
            format!("#{} has new commits since you looked. Look again before deciding.", decision.number),
        ));
    }
    Ok(())
}

/// Keep: merge it the repo's way, delete its branch on GitHub, then archive
/// its sessions and delete its worktree if nothing's left there to lose.
/// Runs to the end even if the phone goes away mid-way.
async fn keep(
    State(state): State<AppState>,
    Path((project, number)): Path<(String, u64)>,
    Json(body): Json<Act>,
) -> ApiResult<Json<Done>> {
    let (decision, repo) = current(&state, &project, number, true).await?;
    unchanged(&decision, &body.head_sha)?;
    if !decision.blockers.is_empty() {
        return Err((StatusCode::CONFLICT, format!("It can't be kept yet. {}", decision.blockers.join(" "))));
    }
    let checkout = state.hub.project_path(&ProjectId::from(project.clone())).unwrap_or_default();
    let done = tokio::spawn(async move {
        merge(&checkout, &repo.name, number, repo.method, &decision.head_sha).await?;
        tracing::info!(project = %decision.project_id, pr = number, method = repo.method, "kept (merged) a pull request");
        forget(&decision.project_id);
        TUNED.lock().remove(&(decision.project_id.clone(), number));
        let branch_error = delete_branch(&checkout, &repo.name, &decision.head).await.err().map(|e| format!("{e:#}"));
        sync_open_prs(&decision.project_id);
        let cleanup = clean_up(&decision).await;
        anyhow::Ok(Done { cleanup, branch_error })
    })
    .await
    .map_err(|e| refused(e.into()))?
    .map_err(refused)?;
    Ok(Json(done))
}

/// Cut: close it, with your reason as a comment, then clean up as Keep
/// does. Its branch stays on GitHub, so it can be reopened.
async fn cut(
    State(state): State<AppState>,
    Path((project, number)): Path<(String, u64)>,
    Json(body): Json<Act>,
) -> ApiResult<Json<Done>> {
    let (decision, repo) = current(&state, &project, number, true).await?;
    unchanged(&decision, &body.head_sha)?;
    let reason: String = body.reason.trim().chars().take(MAX_REASON).collect();
    let checkout = state.hub.project_path(&ProjectId::from(project.clone())).unwrap_or_default();
    let done = tokio::spawn(async move {
        close(&checkout, &repo.name, number, &reason).await?;
        tracing::info!(project = %decision.project_id, pr = number, "cut (closed) a pull request");
        forget(&decision.project_id);
        TUNED.lock().remove(&(decision.project_id.clone(), number));
        let cleanup = clean_up(&decision).await;
        anyhow::Ok(Done { cleanup, branch_error: None })
    })
    .await
    .map_err(|e| refused(e.into()))?
    .map_err(refused)?;
    Ok(Json(done))
}

#[derive(Deserialize)]
struct TuneBody {
    text: String,
    /// The session to tell, else the branch's owner.
    #[serde(default)]
    agent: Option<String>,
    /// Close a question open in the session first (Esc).
    #[serde(default)]
    dismiss: bool,
}

/// Tune: the change goes to the session on the branch, and the pull request
/// leaves the queue until that session's turn ends.
async fn tune(
    State(state): State<AppState>,
    Path((project, number)): Path<(String, u64)>,
    Json(body): Json<TuneBody>,
) -> ApiResult<Json<Value>> {
    let text = body.text.trim_end();
    if text.trim().is_empty() {
        return Err((StatusCode::BAD_REQUEST, "say what to change".into()));
    }
    let (decision, _) = current(&state, &project, number, false).await?;
    let to = match body.agent {
        Some(agent) => {
            let here = state.hub.agent(&AgentId::from(agent.clone())).is_some_and(|a| {
                !a.archived && a.role != AgentRole::Orchestrator && a.worktree_id.as_str() == decision.worktree_id
            });
            if !here {
                return Err((StatusCode::CONFLICT, "That session isn't on this pull request's branch.".into()));
            }
            agent
        }
        None => decision
            .owner
            .clone()
            .ok_or((StatusCode::CONFLICT, "No session is on this branch to tune it: start one there.".into()))?,
    };
    let key = (decision.project_id.clone(), number);
    TUNED.lock().insert(key.clone(), Tuned { agent: to.clone(), at: now_ms() });
    if let Err(e) = screen::send_message(&AgentId::from(to.clone()), text, body.dismiss).await {
        TUNED.lock().remove(&key);
        return Err(refused(e));
    }
    tracing::info!(project = %decision.project_id, pr = number, agent = %to, "tuned a pull request");
    Ok(Json(serde_json::json!({ "agent_id": to })))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

// -- acting on GitHub --

/// `gh` in the project's checkout. Its refusal comes back as GitHub worded
/// it, for the phone to show.
async fn gh(dir: &std::path::Path, args: &[&str]) -> Result<String> {
    let run = tokio::process::Command::new("gh")
        .args(args)
        .current_dir(dir)
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(ACT_TIMEOUT, run)
        .await
        .context("GitHub took too long to answer")?
        .context("running gh (is the GitHub CLI installed?)")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(Conflict(if err.is_empty() { "GitHub refused.".into() } else { err }).into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Merges with the repo's method, only while its head is still `head_sha`.
/// With `--repo`, gh leaves the local checkouts alone: the worktree's
/// branch is checked out, and nebula deletes the worktree.
async fn merge(dir: &std::path::Path, repo: &str, number: u64, method: &str, head_sha: &str) -> Result<()> {
    let number = number.to_string();
    let method = format!("--{method}");
    gh(dir, &["pr", "merge", &number, "--repo", repo, &method, "--match-head-commit", head_sha]).await?;
    Ok(())
}

async fn close(dir: &std::path::Path, repo: &str, number: u64, reason: &str) -> Result<()> {
    let number = number.to_string();
    let mut args = vec!["pr", "close", &number, "--repo", repo];
    if !reason.is_empty() {
        args.extend(["--comment", reason]);
    }
    gh(dir, &args).await?;
    Ok(())
}

/// A branch name as a path in GitHub's API: its slashes stay.
fn ref_path(branch: &str) -> String {
    branch
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Deletes the merged branch on GitHub, as `gh pr merge --delete-branch`
/// does. Gone already (the repo deletes merged branches itself) is fine.
async fn delete_branch(dir: &std::path::Path, repo: &str, branch: &str) -> Result<()> {
    let endpoint = format!("repos/{repo}/git/refs/heads/{}", ref_path(branch));
    match gh(dir, &["api", "-X", "DELETE", &endpoint]).await {
        Err(e) if ["Reference does not exist", "HTTP 422", "HTTP 404"].iter().any(|m| format!("{e:#}").contains(m)) => Ok(()),
        other => other.map(drop),
    }
}

/// Where #17 brings the project's other open pull requests up to date with
/// what was just merged. Until it exists, they're left as they are.
fn sync_open_prs(project: &str) {
    tracing::debug!(project, "a pull request was kept; syncing the others is #17's");
}

// -- cleaning up --

/// Nothing a delete would lose: no edits, no process working there, and
/// every commit on GitHub (the pull request's head is the checkout's).
/// nebula keeps the branch itself either way.
fn safe_to_delete(check: &WorktreeCheck, local_head: Option<&str>, pr_head: &str) -> bool {
    let on_github = check.ahead == 0 || (!pr_head.is_empty() && local_head == Some(pr_head));
    check.changes == 0
        && check.processes.is_empty()
        && check.process_error.is_none()
        && check.git_error.is_none()
        && !check.detached
        && on_github
}

/// Archives the branch's sessions, checks the worktree, and deletes it when
/// the check finds nothing to lose; otherwise answers what it found, for
/// the phone to ask about (the same check and delete as the map's).
async fn clean_up(decision: &Decision) -> Cleanup {
    let mut out = Cleanup { worktree_id: decision.worktree_id.clone(), ..Default::default() };
    let (worktrees, agents) = match crate::daemon::snapshot().await {
        Ok((_, w, a)) => (w, a),
        Err(e) => {
            out.error = Some(format!("{e:#}"));
            return out;
        }
    };
    let Some(worktree) = worktrees.iter().find(|w| w.id.as_str() == decision.worktree_id) else {
        out.deleted = true;
        return out;
    };
    for s in sessions_in(&agents, worktree) {
        let req = ClientRequest::ArchiveAgent { req_id: 1, id: AgentId::from(s.id.clone()) };
        match crate::daemon::acked(req, 1).await {
            Ok(()) => out.archived.push(s.id),
            Err(e) => {
                out.error = Some(format!("Couldn't archive {}: {e:#}", s.name));
                return out;
            }
        }
    }
    if !out.archived.is_empty() {
        tokio::time::sleep(ARCHIVE_SETTLE).await;
    }
    let check = match launch::check_worktree(&worktree.id).await {
        Ok(check) => check,
        Err(e) => {
            out.error = Some(format!("{e:#}"));
            return out;
        }
    };
    let local_head = match crate::changes::git(&worktree.path, &["rev-parse", "HEAD"]).await {
        Ok(o) if o.status.success() => Some(String::from_utf8_lossy(&o.stdout).trim().to_string()),
        _ => None,
    };
    if !safe_to_delete(&check, local_head.as_deref(), &decision.head_sha) {
        out.check = Some(check);
        return out;
    }
    match launch::delete_worktree(&worktree.id, false).await {
        Ok(()) => {
            crate::diagram::forget(&decision.worktree_id);
            tracing::info!(worktree = %decision.worktree_id, "deleted a decided pull request's worktree");
            out.deleted = true;
        }
        Err(e) => {
            out.error = Some(format!("{e:#}"));
            out.check = Some(check);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pr_json(number: u64, head: &str, mergeable: &str, rollup: Value) -> Value {
        json!({
            "number": number, "url": format!("https://github.com/o/r/pull/{number}"), "title": format!("PR {number}"),
            "state": "OPEN", "isDraft": false, "headRefName": head, "headRefOid": format!("sha{number}"),
            "baseRefName": "main", "isCrossRepository": false, "author": { "login": "me" },
            "createdAt": "2026-12-01T10:00:00Z", "updatedAt": "2026-12-02T10:00:00Z",
            "additions": 10, "deletions": 2, "changedFiles": 3, "mergeable": mergeable,
            "mergeStateStatus": "CLEAN", "reviewDecision": null,
            "commits": { "nodes": [{ "commit": { "statusCheckRollup": rollup } }] },
        })
    }

    fn pr(state: &str, mergeable: &str, rollup: Option<&'static str>) -> Pr {
        let mut p = parse_pr(&pr_json(1, "feat", mergeable, Value::Null)).unwrap();
        p.state = state.into();
        p.rollup = rollup;
        p
    }

    fn session(id: &str, status: AgentStatus, changed_at: i64) -> Session {
        Session { id: id.into(), name: format!("agent-{id}"), status, changed_at }
    }

    #[test]
    fn reads_each_branchs_pull_requests() {
        let rollup = json!({ "state": "FAILURE", "contexts": {
            "checkRunCountsByState": [{ "state": "SUCCESS", "count": 3 }, { "state": "FAILURE", "count": 0 }, { "state": "IN_PROGRESS", "count": 1 }],
            "statusContextCountsByState": [{ "state": "ERROR", "count": 1 }],
        } });
        let answer = json!({ "data": {
            "viewer": { "login": "me" },
            "repository": {
                "nameWithOwner": "o/r", "viewerDefaultMergeMethod": "SQUASH",
                "b0": { "nodes": [pr_json(7, "b", "MERGEABLE", rollup)] },
                "b1": { "nodes": [] },
                "b2": { "nodes": [pr_json(3, "a", "UNKNOWN", Value::Null), { "no": "number" }] },
            },
        } });
        let repo = parse_repo(&answer).unwrap();
        assert_eq!((repo.name.as_str(), repo.viewer.as_str(), repo.method), ("o/r", "me", "squash"));
        assert_eq!(repo.prs.iter().map(|p| p.number).collect::<Vec<_>>(), [3, 7]);
        let seven = &repo.prs[1];
        assert_eq!((seven.rollup, seven.head_sha.as_str()), (Some("failing"), "sha7"));
        assert_eq!(seven.counts, CheckCounts { passed: 3, failed: 1, pending: 1 });
        assert_eq!((repo.prs[0].rollup, repo.prs[0].counts.clone()), (None, CheckCounts::default()));

        let one = json!({ "data": { "viewer": { "login": "me" }, "repository": {
            "nameWithOwner": "o/r", "viewerDefaultMergeMethod": "MERGE", "pullRequest": pr_json(9, "c", "MERGEABLE", Value::Null),
        } } });
        let repo = parse_repo(&one).unwrap();
        assert_eq!((repo.method, repo.prs.len(), repo.prs[0].number), ("merge", 1, 9));
        assert!(parse_repo(&json!({ "data": { "repository": null } })).is_err());
    }

    #[test]
    fn branch_names_are_quoted_in_the_query() {
        let q = branches_query(&["fix-it".into(), "we\"ird\\name".into()]);
        assert!(q.contains(r#"b0: pullRequests(states: OPEN, headRefName: "fix-it", first: 3)"#), "{q}");
        assert!(q.contains(r#"b1: pullRequests(states: OPEN, headRefName: "we\"ird\\name", first: 3)"#), "{q}");
    }

    #[test]
    fn ready_is_mergeable_with_no_failing_or_running_checks() {
        assert!(blockers(&pr("OPEN", "MERGEABLE", Some("passing")), &[], None).is_empty());
        assert!(blockers(&pr("OPEN", "MERGEABLE", None), &[], None).is_empty(), "no checks at all is ready");
        assert_eq!(blockers(&pr("OPEN", "CONFLICTING", None), &[], None), ["It conflicts with main."]);
        assert_eq!(blockers(&pr("OPEN", "UNKNOWN", None), &[], None).len(), 1);
        assert_eq!(blockers(&pr("OPEN", "MERGEABLE", Some("failing")), &[], None), ["A check is failing."]);
        assert_eq!(blockers(&pr("OPEN", "MERGEABLE", Some("pending")), &[], None), ["Its checks are still running."]);
        assert_eq!(blockers(&pr("MERGED", "UNKNOWN", Some("failing")), &[], None), ["It's merged already."]);
        let mut draft = pr("OPEN", "MERGEABLE", None);
        draft.draft = true;
        assert_eq!(blockers(&draft, &[], None), ["It's a draft."]);
    }

    #[test]
    fn a_session_still_on_it_holds_it_back() {
        let ready = pr("OPEN", "MERGEABLE", None);
        let working = [session("1", AgentStatus::Running, 5), session("2", AgentStatus::Finished, 9)];
        assert_eq!(blockers(&ready, &working, None), ["agent-1 is still working on it."]);
        let asking = [session("1", AgentStatus::NeedsFeedback, 5)];
        assert_eq!(blockers(&ready, &asking, None), ["agent-1 is waiting on you."]);
        assert_eq!(owner(&working).map(|s| s.id.as_str()), Some("2"));
    }

    #[test]
    fn a_tune_holds_it_until_that_turn_ends() {
        let ready = pr("OPEN", "MERGEABLE", None);
        let tuned = Tuned { agent: "1".into(), at: 100 };
        // Sent, not started yet: held.
        let before = [session("1", AgentStatus::Finished, 50)];
        assert_eq!(blockers(&ready, &before, Some(&tuned)), ["You tuned it: it's back once agent-1's turn ends."]);
        // Working on it: held, said once.
        let working = [session("1", AgentStatus::Running, 110)];
        assert_eq!(blockers(&ready, &working, Some(&tuned)), ["agent-1 is still working on it."]);
        // Turn over: back.
        let after = [session("1", AgentStatus::Finished, 120)];
        assert!(blockers(&ready, &after, Some(&tuned)).is_empty());
        assert!(still_tuning(&tuned, &after).is_none());
        // The session went (archived): nothing to wait for.
        assert!(still_tuning(&tuned, &[]).is_none());
    }

    fn decision(number: u64, head: &str, base: &str, created: &str) -> Decision {
        Decision {
            project_id: "p".into(),
            project: "P".into(),
            worktree_id: format!("w{number}"),
            number,
            title: String::new(),
            url: String::new(),
            head: head.into(),
            head_sha: String::new(),
            base: base.into(),
            created_at: created.into(),
            updated_at: String::new(),
            additions: 0,
            deletions: 0,
            changed_files: 0,
            mergeable: "MERGEABLE".into(),
            merge_state: "CLEAN".into(),
            checks: None,
            check_counts: CheckCounts::default(),
            review: None,
            merge_method: "merge",
            blockers: Vec::new(),
            owner: None,
            summary: None,
            review_summary: None,
            evidence: Vec::new(),
        }
    }

    #[test]
    fn oldest_first_but_a_stack_bottom_up() {
        let list = vec![
            decision(1, "top", "middle", "2026-12-01T00:00:00Z"),
            decision(2, "lone", "main", "2026-12-02T00:00:00Z"),
            decision(3, "middle", "bottom", "2026-12-04T00:00:00Z"),
            decision(4, "bottom", "main", "2026-12-05T00:00:00Z"),
            decision(5, "newest", "main", "2026-12-06T00:00:00Z"),
        ];
        let order: Vec<u64> = order(list).into_iter().map(|d| d.number).collect();
        assert_eq!(order, [4, 3, 1, 2, 5]);
        // A loop (never on GitHub) still ends.
        let looped = vec![decision(1, "a", "b", "1"), decision(2, "b", "a", "2")];
        assert_eq!(super::order(looped).len(), 2);
    }

    fn check(changes: u32, ahead: u32) -> WorktreeCheck {
        WorktreeCheck { changes, ahead, base: Some("origin/main".into()), ..Default::default() }
    }

    #[test]
    fn deletes_only_when_nothing_is_lost() {
        assert!(safe_to_delete(&check(0, 0), None, "abc"));
        // The commits are the pull request's: GitHub has them.
        assert!(safe_to_delete(&check(0, 3), Some("abc"), "abc"));
        // Commits the pull request doesn't have.
        assert!(!safe_to_delete(&check(0, 3), Some("def"), "abc"));
        assert!(!safe_to_delete(&check(0, 3), None, "abc"));
        // Uncommitted edits, something running, a detached head, a failed look.
        assert!(!safe_to_delete(&check(1, 0), Some("abc"), "abc"));
        let running = WorktreeCheck {
            processes: vec![nebula_core::WorktreeProcess { pid: 1, name: "cargo".into() }],
            ..check(0, 0)
        };
        assert!(!safe_to_delete(&running, None, "abc"));
        assert!(!safe_to_delete(&WorktreeCheck { detached: true, ..check(0, 0) }, None, "abc"));
        assert!(!safe_to_delete(&WorktreeCheck { git_error: Some("x".into()), ..check(0, 0) }, None, "abc"));
        assert!(!safe_to_delete(&WorktreeCheck { process_error: Some("x".into()), ..check(0, 0) }, None, "abc"));
    }

    #[test]
    fn branch_paths_keep_their_slashes() {
        assert_eq!(ref_path("feat/new-thing_2"), "feat/new-thing_2");
        assert_eq!(ref_path("a b#c"), "a%20b%23c");
    }
}
