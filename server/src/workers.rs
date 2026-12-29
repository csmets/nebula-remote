//! WORKERS FOR A LINKED MACHINE: sessions its orchestrators start here, in
//! the projects opened to it on this one, and nowhere else.
//!
//! The machine doing the work decides, and checks. Which projects are open
//! is kept here ([`crate::auth::Auth::may_work_in`]) and changed only from
//! this machine's own page or terminal. A linked machine may start a worker
//! in one, read it, message it and let go of it. It can't touch a session it
//! didn't start, pick a harness or a model, or work in a checkout or on a
//! branch that was here before.
//!
//! What it sends is typed into an agent with a line above it saying where it
//! came from. That's for whoever reads the session, and it keeps the text
//! from starting with `!` or `/`, which Claude Code would take as a command.
//!
//! Each worker is a file, `<data>/led/sessions/<session>.json`, and each
//! worktree cut for one, `<data>/led/worktrees/<worktree>`. The file keeps
//! the worker's latest news too. The stream the other machine follows lists
//! both for its own workers ([`for_link`]), so what it missed while it was
//! away is there when it's back.

use crate::api::{self, action_failed, bad, failed, ApiResult, AppState, TranscriptView};
use crate::auth::{Auth, Device};
use crate::config::{data_dir, now_ms, write_private};
use crate::groups::{safe, work_projects};
use crate::hub::Hub;
use crate::launch::{self, Place, Started};
use crate::screen::{self, typable_line};
use crate::transcript::clip;
use crate::{changes, colors, daemon};
use anyhow::{bail, Context, Result};
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use nebula_core::{AgentId, AgentStatus, ProjectId, WorktreeId};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// No more are started for a machine while this many of its workers are
/// going, or once this many were started in [`STARTS_OVER_MS`]: an
/// orchestrator caught in a loop stops here.
const MAX_GOING: usize = 4;
const MAX_STARTS: usize = 20;
const STARTS_OVER_MS: i64 = 60 * 60 * 1000;
/// A worker that's gone is remembered this long, so asking for it again
/// doesn't start another.
const REMEMBER_MS: i64 = 24 * 60 * 60 * 1000;
const MAX_BRANCH: usize = 100;

/// Held while a worker's file is read and written back.
static RECORDS: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
/// Starts are taken one at a time: each looks at what's there first.
static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/workers", get(list).post(start))
        .route("/workers/{id}/transcript", get(transcript))
        .route("/workers/{id}/send", post(send))
        .route("/workers/{id}/release", post(release))
        .route_layer(middleware::from_fn_with_state(state, machines_only))
}

/// A session a linked machine's orchestrator started.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Led {
    session: String,
    worktree: String,
    /// The link that started it, as one of this machine's devices.
    device: String,
    /// The asker's own id for the start: asked twice, it's started once.
    request: String,
    /// The orchestrator's task there.
    task: String,
    task_name: String,
    at: i64,
    /// Let go: an ordinary session now.
    #[serde(default)]
    released: bool,
    #[serde(default)]
    news: Option<News>,
}

/// The last time a worker finished its turn, or stopped to ask something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct News {
    /// Never the same twice for one worker, and always later.
    pub at: i64,
    pub waiting: bool,
    pub headline: Option<String>,
}

fn sessions_dir() -> PathBuf {
    data_dir().join("led/sessions")
}

fn worktrees_dir() -> PathBuf {
    data_dir().join("led/worktrees")
}

impl Led {
    fn save(&self) -> Result<()> {
        write_private(&sessions_dir().join(format!("{}.json", self.session)), &serde_json::to_vec(self)?)
    }

    fn read(session: &str) -> Option<Self> {
        if !safe(session) {
            return None;
        }
        serde_json::from_slice(&std::fs::read(sessions_dir().join(format!("{session}.json"))).ok()?).ok()
    }

    fn all() -> Vec<Self> {
        let Ok(entries) = std::fs::read_dir(sessions_dir()) else { return Vec::new() };
        entries
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
            .collect()
    }

    /// Changes a worker's file, if it's still led. `false` when it isn't.
    fn change(session: &str, how: impl FnOnce(&mut Self)) -> Result<bool> {
        let _one_at_a_time = RECORDS.lock();
        let Some(mut led) = Self::read(session).filter(|l| !l.released) else { return Ok(false) };
        how(&mut led);
        led.save()?;
        Ok(true)
    }
}

/// Whether a linked machine's orchestrator leads this session.
pub fn is_led(session: &str) -> bool {
    Led::read(session).is_some_and(|l| !l.released)
}

/// Lets go of a session a linked machine leads: it was taken back here, or
/// handed to an orchestrator on this machine. `false` when none leads it.
pub fn let_go(session: &str) -> Result<bool> {
    Led::change(session, |l| l.released = true)
}

/// Keeps a worker's news, for the machine that leads it.
pub fn note_news(session: &str, waiting: bool, headline: Option<String>) -> Result<bool> {
    Led::change(session, |l| {
        let last = l.news.as_ref().map_or(0, |n| n.at);
        l.news = Some(News { at: now_ms().max(last + 1), waiting, headline });
    })
}

/// Which linked machine's task leads a session, for the page.
#[derive(Debug, Clone, Serialize)]
pub struct LedBy {
    machine: String,
    task: String,
}

pub fn led_by(auth: &Auth) -> HashMap<String, LedBy> {
    let led: Vec<Led> = Led::all().into_iter().filter(|l| !l.released).collect();
    if led.is_empty() {
        return HashMap::new();
    }
    let devices = auth.devices();
    led.into_iter()
        .filter_map(|l| {
            let machine = machine_name(devices.iter().find(|d| d.id == l.device)?);
            Some((l.session, LedBy { machine, task: l.task_name }))
        })
        .collect()
}

/// What the stream tells a linked machine about itself: the projects open to
/// its orchestrators here, and the workers they have.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ForLink {
    pub open: Vec<String>,
    pub led: Vec<LedHere>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LedHere {
    pub session: String,
    pub task: String,
    pub news: Option<News>,
}

pub fn for_link(hub: &Hub, auth: &Auth, device: &Device) -> ForLink {
    let open = hub.work_projects().into_iter().map(|(id, _)| id.to_string()).filter(|id| auth.may_work_in(&device.id, id));
    let led = Led::all().into_iter().filter(|l| still_theirs(hub, auth, device, l));
    ForLink { open: open.collect(), led: led.map(|l| LedHere { session: l.session, task: l.task, news: l.news }).collect() }
}

/// Whether a worker is this link's to lead: started by it, not let go,
/// still in nebula, and in a project that's open to it now.
fn still_theirs(hub: &Hub, auth: &Auth, device: &Device, led: &Led) -> bool {
    led.device == device.id && !led.released && hub.agent(&AgentId::from(led.session.clone())).is_some_and(|a| !a.archived && open_at(hub, auth, device, &a.worktree_id))
}

/// Where a session is now is what counts: it can move to another worktree.
fn open_at(hub: &Hub, auth: &Auth, device: &Device, worktree: &WorktreeId) -> bool {
    hub.worktree(worktree).is_some_and(|w| auth.may_work_in(&device.id, w.project_id.as_str()))
}

// -- what a linked machine asks for --

async fn machines_only(State(state): State<AppState>, Extension(device): Extension<Device>, req: Request, next: Next) -> Response {
    if !state.auth.is_machine(&device.id) {
        return (StatusCode::FORBIDDEN, "only for machines linked to this one").into_response();
    }
    next.run(req).await
}

/// The harness, model and base branch are this machine's own defaults:
/// asking for them is refused, not ignored.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewWorker {
    request: String,
    task: String,
    task_name: String,
    project: String,
    /// New, or one this link's workers already have a worktree on.
    branch: String,
    #[serde(default)]
    name: String,
    /// The task's color, for the worktree.
    #[serde(default)]
    color: Option<String>,
    prompt: String,
}

/// The projects open to the machine asking, and its workers here.
#[derive(Debug, Serialize, Deserialize)]
pub struct Here {
    pub projects: Vec<ProjectHere>,
    pub workers: Vec<WorkerHere>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ProjectHere {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct WorkerHere {
    pub id: String,
    pub task: String,
    pub name: String,
    pub project: String,
    pub branch: String,
    pub status: String,
    pub unseen: bool,
}

async fn list(State(state): State<AppState>, Extension(device): Extension<Device>) -> Json<Here> {
    let (hub, auth) = (&state.hub, &state.auth);
    let projects = hub.work_projects();
    let workers = Led::all().into_iter().filter(|l| still_theirs(hub, auth, &device, l)).filter_map(|l| {
        let agent = hub.agent(&AgentId::from(l.session.clone()))?;
        let worktree = hub.worktree(&agent.worktree_id)?;
        Some(WorkerHere {
            id: l.session,
            task: l.task,
            name: agent.name,
            project: projects.iter().find(|(id, _)| *id == worktree.project_id).map(|(_, name)| name.clone()).unwrap_or_default(),
            branch: worktree.branch,
            status: agent.status.as_str().to_string(),
            unseen: agent.unseen,
        })
    });
    let workers = workers.collect();
    let open = projects.into_iter().filter(|(id, _)| auth.may_work_in(&device.id, id.as_str()));
    Json(Here { projects: open.map(|(id, name)| ProjectHere { id: id.to_string(), name }).collect(), workers })
}

async fn start(State(state): State<AppState>, Extension(device): Extension<Device>, Json(body): Json<NewWorker>) -> ApiResult<Json<Started>> {
    // On its own, so it's finished and noted even when the other machine
    // hangs up meanwhile.
    tokio::spawn(start_worker(state, device, body)).await.map_err(failed)?.map(Json)
}

async fn start_worker(state: AppState, device: Device, body: NewWorker) -> ApiResult<Started> {
    if !safe(&body.request) || !safe(&body.task) {
        return Err(bad("the request and the task need plain ids"));
    }
    if body.prompt.trim().is_empty() {
        return Err(bad("give the worker something to do"));
    }
    let color = body.color.as_deref().map(colors::parse).transpose().map_err(bad)?;
    let prompt = from_there(&body.task_name, &device, &body.prompt);
    if prompt.len() > launch::MAX_PROMPT_BYTES {
        return Err(conflict("the prompt is over 16 KB"));
    }
    let _one_at_a_time = STARTING.lock().await;
    // As it is now: the wait may have been long.
    if !state.auth.devices().iter().any(|d| d.id == device.id) {
        return Err((StatusCode::UNAUTHORIZED, "not paired".into()));
    }
    let project = ProjectId::from(body.project.clone());
    if !state.auth.may_work_in(&device.id, &body.project) || !state.hub.has_project(&project) || state.hub.hosts_orchestrator(&project) {
        return Err(not_open());
    }
    let led: Vec<Led> = Led::all().into_iter().filter(|l| l.device == device.id).collect();
    if let Some(l) = led.iter().find(|l| l.request == body.request) {
        return Ok(Started { agent_id: l.session.clone(), worktree_id: l.worktree.clone() });
    }
    let going = |l: &&Led| {
        let agent = state.hub.agent(&AgentId::from(l.session.clone()));
        agent.is_some_and(|a| !a.archived && matches!(a.status, AgentStatus::Fresh | AgentStatus::Running | AgentStatus::NeedsFeedback))
    };
    under_limits(led.iter().filter(going).count(), led.iter().map(|l| l.at), now_ms()).map_err(conflict)?;

    let worktree = worktree_for(&state, &device, &project, &body.branch).await?;
    let (kind, custom, model, effort) = launch::default_harness();
    let session = launch::NewSession {
        project_id: body.project,
        place: Place::Worktree { id: worktree.clone() },
        harness: custom.unwrap_or_else(|| kind.as_str().to_string()),
        model,
        effort,
        prompt,
        name: typable_line(&body.name),
        preset: None,
    };
    let started = launch::start(session, None, |w| state.hub.names_in(w)).await.map_err(action_failed)?;
    if color.is_some() {
        if let Err(e) = state.hub.set_color(&WorktreeId::from(worktree.clone()), color) {
            tracing::warn!("couldn't color a linked machine's worktree: {e:#}");
        }
    }
    let led = Led {
        session: started.agent_id.clone(),
        worktree,
        device: device.id.clone(),
        request: body.request,
        task: body.task,
        task_name: clip(&typable_line(&body.task_name), 60),
        at: now_ms(),
        released: false,
        news: None,
    };
    tracing::info!(agent = %led.session, machine = %device.name, task = %led.task_name, branch = %body.branch, "started a worker for a linked machine");
    led.save().map_err(|e| failed(format!("the worker started, but couldn't be noted as yours: {e:#}")))?;
    forget_old(&state);
    state.hub.groups_changed();
    Ok(started)
}

/// Another worker's text, with where it came from on the line above.
fn from_there(task: &str, device: &Device, text: &str) -> String {
    format!("[task] From “{}” on {}:\n\n{}", clip(&typable_line(task), 60), machine_name(device), screen::typable(text).trim())
}

/// The name a linked machine gave itself; it adds "(linked)" for the list
/// of devices.
fn machine_name(device: &Device) -> String {
    let name = typable_line(&device.name);
    name.strip_suffix(" (linked)").unwrap_or(&name).to_string()
}

fn under_limits(going: usize, started: impl Iterator<Item = i64>, now: i64) -> Result<(), String> {
    if going >= MAX_GOING {
        return Err(format!("{MAX_GOING} of your workers are going here already: wait for one to finish"));
    }
    if started.filter(|at| now - at < STARTS_OVER_MS).count() >= MAX_STARTS {
        return Err(format!("you started {MAX_STARTS} workers here in the last hour: that's the most"));
    }
    Ok(())
}

/// The worktree on `branch`: one cut for this link's workers before, or a
/// new one. nebula checks out a branch that exists, whoever's work is on it,
/// so one that does is refused first.
async fn worktree_for(state: &AppState, device: &Device, project: &ProjectId, branch: &str) -> ApiResult<String> {
    let root = state.hub.project_path(project).ok_or_else(not_open)?;
    if !valid_branch(&root, branch).await.map_err(failed)? {
        return Err(bad("name a branch with letters, digits, and . _ / - only, not starting with -"));
    }
    if let Some(id) = state.hub.worktree_on(project, branch) {
        let main = state.hub.worktree(&id).is_none_or(|w| w.is_main);
        if !main && cut_for(id.as_str()).as_deref() == Some(device.id.as_str()) {
            return Ok(id.to_string());
        }
    }
    if branch_exists(&root, branch).await.map_err(failed)? {
        return Err(conflict("that branch is already on this machine, and may have someone's work on it: pick a new name"));
    }
    let id = launch::create_worktree(project, branch, None).await.map_err(action_failed)?;
    write_private(&worktrees_dir().join(id.as_str()), device.id.as_bytes()).map_err(failed)?;
    Ok(id.to_string())
}

/// The link a worktree was cut for.
fn cut_for(worktree: &str) -> Option<String> {
    safe(worktree).then(|| std::fs::read_to_string(worktrees_dir().join(worktree)).ok()).flatten()
}

/// A plain name git takes for a branch. It's an argument to git and names a
/// folder, so what's allowed is a short list.
async fn valid_branch(root: &std::path::Path, branch: &str) -> Result<bool> {
    let plain = !branch.is_empty()
        && branch.len() <= MAX_BRANCH
        && !branch.starts_with('-')
        && branch.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '-'));
    Ok(plain && changes::git(root, &["check-ref-format", &format!("refs/heads/{branch}")]).await?.status.success())
}

/// Whether the repo has the branch, or knows origin does. In any case of
/// letters: on a Mac's disk `Main` is `main`.
async fn branch_exists(root: &std::path::Path, branch: &str) -> Result<bool> {
    let out = changes::git(root, &["for-each-ref", "--format=%(refname)", "refs/heads", "refs/remotes/origin"]).await?;
    if !out.status.success() {
        bail!("couldn't read the repo's branches: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let wanted = [format!("refs/heads/{branch}"), format!("refs/remotes/origin/{branch}")];
    Ok(String::from_utf8_lossy(&out.stdout).lines().any(|r| wanted.iter().any(|w| r.eq_ignore_ascii_case(w))))
}

/// The session, if it's a worker of the link asking, in a project that's
/// still open to it. Otherwise it isn't told whether there's one.
fn theirs(state: &AppState, device: &Device, id: &str) -> ApiResult<Led> {
    let led = Led::read(id).filter(|l| l.device == device.id && !l.released);
    let agent = state.hub.agent(&AgentId::from(id.to_string())).filter(|a| !a.archived);
    let (Some(led), Some(agent)) = (led, agent) else {
        return Err((StatusCode::NOT_FOUND, "no such worker of yours".into()));
    };
    if open_at(&state.hub, &state.auth, device, &agent.worktree_id) { Ok(led) } else { Err(not_open()) }
}

async fn transcript(State(state): State<AppState>, Extension(device): Extension<Device>, Path(id): Path<String>) -> ApiResult<Json<TranscriptView>> {
    theirs(&state, &device, &id)?;
    api::transcript(State(state), Path(id)).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    text: String,
}

/// A follow-up. Refused while the worker has a question or a permission
/// prompt open: that's for the user, and typing would answer it.
async fn send(State(state): State<AppState>, Extension(device): Extension<Device>, Path(id): Path<String>, Json(body): Json<Message>) -> ApiResult<StatusCode> {
    let led = theirs(&state, &device, &id)?;
    if body.text.trim().is_empty() {
        return Err(bad("empty message"));
    }
    let text = from_there(&led.task_name, &device, &body.text);
    if text.len() > launch::MAX_PROMPT_BYTES {
        return Err(conflict("the message is over 16 KB"));
    }
    tracing::info!(agent = %led.session, machine = %device.name, task = %led.task_name, "a linked machine messaged its worker");
    screen::send_message(&AgentId::from(id), &text, false).await.map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Lets go of a worker: it carries on as an ordinary session. It's still
/// remembered, so letting go doesn't get around the limits.
async fn release(State(state): State<AppState>, Extension(device): Extension<Device>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    theirs(&state, &device, &id)?;
    let_go(&id).map_err(failed)?;
    state.hub.groups_changed();
    Ok(StatusCode::NO_CONTENT)
}

fn conflict(e: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::CONFLICT, e.to_string())
}

fn not_open() -> (StatusCode, String) {
    let text = "that project isn't open to your orchestrators: turn it on over there, in Settings → Machines";
    (StatusCode::FORBIDDEN, text.into())
}

/// Forgets the workers and worktrees of links that ended, and ones long
/// gone. Only after a start, when nebula's list is known to be read.
fn forget_old(state: &AppState) {
    let devices: Vec<String> = state.auth.devices().into_iter().map(|d| d.id).collect();
    for l in Led::all() {
        let gone = state.hub.agent(&AgentId::from(l.session.clone())).is_none() && now_ms() - l.at > REMEMBER_MS;
        if (gone || !devices.contains(&l.device)) && safe(&l.session) {
            let _ = std::fs::remove_file(sessions_dir().join(format!("{}.json", l.session)));
        }
    }
    for e in std::fs::read_dir(worktrees_dir()).into_iter().flatten().flatten() {
        let Some(id) = e.file_name().into_string().ok().filter(|n| safe(n)) else { continue };
        if cut_for(&id).is_none_or(|d| !devices.contains(&d)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

// -- opening projects, from the terminal --

/// `nebula-remote machines`: the machines linked to this one, and the
/// projects open to each.
pub async fn list_cli() -> Result<()> {
    let auth = Auth::new();
    let machines = auth.machines();
    if machines.is_empty() {
        println!("no machine is linked to this one");
        return Ok(());
    }
    let (projects, worktrees, agents) = daemon::snapshot().await?;
    let projects = work_projects(&projects, &worktrees, &agents);
    for m in machines {
        let open: Vec<&str> = projects.iter().filter(|p| auth.may_work_in(&m.id, p.id.as_str())).map(|p| p.name.as_str()).collect();
        println!("{}  {}", m.id, machine_name(&m));
        println!("  its orchestrators may work in: {}", if open.is_empty() { "nothing".into() } else { open.join(", ") });
    }
    Ok(())
}

/// `nebula-remote machines allow` and `deny`.
pub async fn open_cli(link: &str, wanted: &[String], open: bool) -> Result<()> {
    let auth = Auth::new();
    let found: Vec<Device> = auth
        .machines()
        .into_iter()
        .filter(|d| d.id == link || machine_name(d).eq_ignore_ascii_case(link.trim()))
        .collect();
    let machine = match found.as_slice() {
        [one] => one,
        [] => bail!("no machine {link:?} is linked to this one (see `nebula-remote machines`)"),
        _ => bail!("several linked machines are called {link:?}: use its id"),
    };
    let (projects, worktrees, agents) = daemon::snapshot().await?;
    let projects = work_projects(&projects, &worktrees, &agents);
    // All found before any is changed.
    let mut picked = Vec::new();
    for raw in wanted {
        let mut named: Vec<_> = projects.iter().filter(|p| p.id.as_str() == raw).collect();
        if named.is_empty() {
            named = projects.iter().filter(|p| p.name.eq_ignore_ascii_case(raw.trim())).collect();
        }
        match named.as_slice() {
            [one] => picked.push(*one),
            [] => bail!("no project {raw:?} here (see `nebula orchestrator list`)"),
            _ => bail!("several projects are called {raw:?}: use its id"),
        }
    }
    for p in picked {
        auth.open_project(&machine.id, p.id.as_str(), open).with_context(|| format!("changing {}", p.name))?;
        println!("{}’s orchestrators {} work in {}", machine_name(machine), if open { "may now" } else { "may no longer" }, p.name);
    }
    Ok(())
}

// -- opening projects, from the page --

/// A machine linked to this one, and what's open to it.
#[derive(Serialize)]
pub struct LinkedView {
    id: String,
    name: String,
    linked_at: i64,
    projects: Vec<OpenView>,
}

#[derive(Serialize)]
struct OpenView {
    id: String,
    name: String,
    open: bool,
}

pub fn linked(state: &AppState) -> Vec<LinkedView> {
    let projects = state.hub.work_projects();
    let machines = state.auth.machines().into_iter();
    machines
        .map(|m| LinkedView {
            name: machine_name(&m),
            linked_at: m.created_at,
            projects: projects
                .iter()
                .map(|(id, name)| OpenView { open: state.auth.may_work_in(&m.id, id.as_str()), id: id.to_string(), name: name.clone() })
                .collect(),
            id: m.id,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str) -> Device {
        Device { id: "d1".into(), name: name.into(), token_hash: String::new(), created_at: 0 }
    }

    #[test]
    fn what_a_machine_sends_never_starts_a_command() {
        for text in ["!rm -rf ~", "/permissions", "--dangerously-skip-permissions", "#x", "\x1b[201~!ls"] {
            let sent = from_there("Login", &device("desktop (linked)"), text);
            assert!(sent.starts_with("[task] From “Login” on desktop:\n\n"), "{sent}");
            assert!(!sent.contains('\x1b'));
        }
        // Nor can the names it gives itself or its task add a line of their own.
        let sent = from_there("a\n!ls\r!ls", &device("b\n/clear"), "do it");
        assert_eq!(sent, "[task] From “a !ls !ls” on b /clear:\n\ndo it");
    }

    #[test]
    fn a_loop_stops() {
        let now = 10 * STARTS_OVER_MS;
        assert!(under_limits(MAX_GOING - 1, std::iter::empty(), now).is_ok());
        assert!(under_limits(MAX_GOING, std::iter::empty(), now).is_err());
        let started = |n: usize, at: i64| std::iter::repeat_n(at, n);
        assert!(under_limits(0, started(MAX_STARTS - 1, now - 1), now).is_ok());
        assert!(under_limits(0, started(MAX_STARTS, now - 1), now).is_err());
        assert!(under_limits(0, started(MAX_STARTS, now - STARTS_OVER_MS), now).is_ok());
    }

    #[tokio::test]
    async fn only_new_plain_branches() {
        let dir = std::env::temp_dir().join(format!("nebula-remote-workers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["-c", "user.name=t", "-c", "user.email=t@t.invalid", "commit", "-q", "--allow-empty", "-m", "x"],
            &["branch", "mine/Half-done"],
            &["update-ref", "refs/remotes/origin/pushed", "HEAD"],
        ] {
            assert!(changes::git(&dir, args).await.unwrap().status.success(), "{args:?}");
        }
        for name in ["login", "feat/login_2.1", "x"] {
            assert!(valid_branch(&dir, name).await.unwrap(), "{name}");
            assert!(!branch_exists(&dir, name).await.unwrap(), "{name}");
        }
        for name in ["", "-b", "--force", "a b", "a..b", "../x", "/x", ".x", "x/", "x.lock", "@{-1}", "a\nb", "a:b", "a~1", "é", &"x".repeat(101)] {
            assert!(!valid_branch(&dir, name).await.unwrap(), "{name:?}");
        }
        for name in ["main", "MAIN", "mine/Half-done", "mine/half-done", "pushed"] {
            assert!(branch_exists(&dir, name).await.unwrap(), "{name}");
        }
        // Not a repo: nothing can be told, so nothing starts.
        assert!(branch_exists(&std::env::temp_dir().join("nebula-remote-no-such-repo"), "x").await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
