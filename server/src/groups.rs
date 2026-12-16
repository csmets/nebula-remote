//! GROUPS: separate projects (an API and its web app, a library and the
//! services that use it) treated as one, with an orchestrator session of
//! their own. You bring that orchestrator a feature; it plans it across the
//! repos, starts a worker in each project, and hears from nebula-remote
//! whenever a worker finishes a turn or needs you, so it can keep them in
//! step.
//!
//! - The groups live in `groups.json`, written only by the server.
//! - Each group's orchestrator runs in a folder of its own,
//!   `<data>/groups/<id>`, registered as a nebula project: `CLAUDE.md`
//!   (the guidance), `group.md` (the member projects, rewritten on every
//!   change) and `.claude/settings.json` (its commands, and read access to
//!   every member checkout).
//! - Its workers are files, `<data>/group-workers/<group>/<session>`, made
//!   by `nebula-remote group spawn`. A file each, so the orchestrator can
//!   start several at once without racing a shared file.

use crate::colors;
use crate::config::{data_dir, now_ms, write_private};
use crate::daemon;
use crate::launch::{self, created, WORKTREE_TIMEOUT};
use crate::orchestrator;
use crate::screen::Conflict;
use crate::transcript::clip;
use anyhow::{bail, Context, Result};
use nebula_core::{
    Agent, AgentId, AgentRole, ClientRequest, EntityId, Project, ProjectId, Worktree, WorktreeId,
};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;

/// Starts a message nebula-remote typed into a group's orchestrator.
pub const GROUP_TAG: &str = "[group]";
const CLAUDE_MD: &str = include_str!("../../orchestrator/GROUP.md");
const MAX_NAME: usize = 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
    /// nebula project ids, in the order they were added.
    pub projects: Vec<String>,
    /// Its orchestrator session, once started.
    #[serde(default)]
    pub orchestrator: Option<String>,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Default, Serialize, Deserialize)]
struct GroupsFile {
    #[serde(default)]
    groups: Vec<Group>,
}

fn groups_path() -> PathBuf {
    data_dir().join("groups.json")
}

/// Where the groups' orchestrator folders live.
pub fn root() -> PathBuf {
    data_dir().join("groups")
}

/// A group's orchestrator folder.
pub fn folder(id: &str) -> PathBuf {
    root().join(id)
}

fn workers_dir(group: &str) -> PathBuf {
    data_dir().join("group-workers").join(group)
}

/// Every group, as last saved. For the CLI, which only reads the file.
pub fn read_all() -> Vec<Group> {
    std::fs::read(groups_path())
        .ok()
        .and_then(|b| serde_json::from_slice::<GroupsFile>(&b).ok())
        .map(|f| f.groups)
        .unwrap_or_default()
}

/// The sessions that are some group's orchestrator.
pub fn orchestrator_ids() -> HashSet<String> {
    read_all().into_iter().filter_map(|g| g.orchestrator).collect()
}

/// The server's copy of the groups, and the only writer of the file.
pub struct GroupStore {
    groups: RwLock<Vec<Group>>,
}

impl GroupStore {
    pub fn load() -> Self {
        Self { groups: RwLock::new(read_all()) }
    }

    pub fn list(&self) -> Vec<Group> {
        self.groups.read().clone()
    }

    pub fn get(&self, id: &str) -> Option<Group> {
        self.groups.read().iter().find(|g| g.id == id).cloned()
    }

    /// The group a project belongs to.
    pub fn of_project(&self, project: &str) -> Option<Group> {
        self.groups.read().iter().find(|g| g.projects.iter().any(|p| p == project)).cloned()
    }

    pub fn create(&self, name: &str, projects: Vec<String>) -> Result<Group> {
        let mut groups = self.groups.write();
        let group = Group {
            id: new_id(),
            name: clean_name(name)?,
            projects: members(&groups, None, projects)?,
            orchestrator: None,
            created_at: now_ms(),
        };
        groups.push(group.clone());
        save(&groups)?;
        Ok(group)
    }

    /// Renames the group, or sets its projects.
    pub fn edit(&self, id: &str, name: Option<&str>, projects: Option<Vec<String>>) -> Result<Group> {
        let mut groups = self.groups.write();
        let name = name.map(clean_name).transpose()?;
        let projects = projects.map(|p| members(&groups, Some(id), p)).transpose()?;
        let group = groups.iter_mut().find(|g| g.id == id).context("no such group")?;
        if let Some(name) = name {
            group.name = name;
        }
        if let Some(projects) = projects {
            group.projects = projects;
        }
        let group = group.clone();
        save(&groups)?;
        Ok(group)
    }

    pub fn set_orchestrator(&self, id: &str, agent: &AgentId) -> Result<()> {
        let mut groups = self.groups.write();
        let group = groups.iter_mut().find(|g| g.id == id).context("no such group")?;
        group.orchestrator = Some(agent.to_string());
        save(&groups)
    }

    pub fn remove(&self, id: &str) -> Result<Option<Group>> {
        let mut groups = self.groups.write();
        let Some(at) = groups.iter().position(|g| g.id == id) else { return Ok(None) };
        let group = groups.remove(at);
        save(&groups)?;
        Ok(Some(group))
    }
}

fn save(groups: &[Group]) -> Result<()> {
    let file = GroupsFile { groups: groups.to_vec() };
    write_private(&groups_path(), &serde_json::to_vec_pretty(&file)?)
}

fn new_id() -> String {
    let mut bytes = [0u8; 5];
    rand::fill(&mut bytes);
    format!("g{}", hex::encode(bytes))
}

fn clean_name(name: &str) -> Result<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(Conflict("the group needs a name".into()).into());
    }
    if name.chars().count() > MAX_NAME {
        return Err(Conflict(format!("keep the name under {MAX_NAME} characters")).into());
    }
    Ok(name)
}

/// A group's projects: each once, and in no other group, since a project
/// sits inside one group's frame on the map.
fn members(groups: &[Group], this: Option<&str>, projects: Vec<String>) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for p in projects {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    if out.is_empty() {
        return Err(Conflict("pick at least one project".into()).into());
    }
    for g in groups.iter().filter(|g| Some(g.id.as_str()) != this) {
        if out.iter().any(|p| g.projects.contains(p)) {
            return Err(Conflict(format!("a project you picked is already in the group “{}”", g.name)).into());
        }
    }
    Ok(out)
}

/// What the orchestrator is told about one of its projects.
#[derive(Debug, Clone, Serialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    /// The root checkout's branch.
    pub branch: String,
}

/// The group's projects that nebula still has, in the group's order.
pub fn resolve_members(group: &Group, projects: &[Project], worktrees: &[Worktree]) -> Vec<Member> {
    group
        .projects
        .iter()
        .filter_map(|id| projects.iter().find(|p| p.id.as_str() == id))
        .map(|p| Member {
            id: p.id.to_string(),
            name: p.name.clone(),
            path: p.repo_path.clone(),
            branch: worktrees
                .iter()
                .find(|w| w.project_id == p.id && w.is_main)
                .map(|w| w.branch.clone())
                .unwrap_or_default(),
        })
        .collect()
}

/// The session name of a group's orchestrator.
pub fn orchestrator_name(group: &str) -> String {
    format!("{group} orchestrator")
}

/// The name its folder goes by in nebula.
pub fn project_name(group: &str) -> String {
    format!("{group} (group)")
}

/// Writes the orchestrator's folder: the guidance, the member list, and
/// its permissions. Every file here is ours and rewritten each time.
pub fn write_folder(group: &Group, members: &[Member]) -> Result<()> {
    let dir = folder(&group.id);
    std::fs::create_dir_all(dir.join(".claude"))?;
    let files = [
        (dir.join("CLAUDE.md"), CLAUDE_MD.to_string()),
        (dir.join("group.md"), group_md(group, members, own_exe().as_deref())),
        (dir.join(".claude/settings.json"), settings_json(members, own_exe().as_deref())?),
        // The folder is a git repo only because nebula's projects are;
        // nothing in it is worth committing.
        (dir.join(".gitignore"), "*\n".to_string()),
    ];
    for (path, text) in files {
        std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    }
    if !dir.join(".git").exists() {
        orchestrator::git(&dir, &["init", "-q"])?;
        orchestrator::git(&dir, &["commit", "-q", "--allow-empty", "-m", "Group orchestrator"])?;
    }
    Ok(())
}

/// This server's own binary, for when the `nebula-remote` first on the
/// orchestrator's PATH is another build (an older install while a newer
/// build serves): the orchestrator runs this path instead. None when the
/// path can't go in a Bash permission rule as is.
fn own_exe() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    // Linux names a binary replaced while it runs "<path> (deleted)".
    let exe = exe.to_str()?.trim_end_matches(" (deleted)");
    (!exe.chars().any(char::is_whitespace)).then(|| exe.to_string())
}

fn group_md(group: &Group, members: &[Member], exe: Option<&str>) -> String {
    let mut out = format!(
        "# {}\n\nGroup id `{}`. nebula-remote keeps this file current: it changes when the user edits the group.\n\n",
        group.name, group.id
    );
    if let Some(exe) = exe {
        out.push_str(&format!(
            "The nebula-remote that manages this group is `{exe}`. If `nebula-remote group` isn't a \
             command where you are (an older build comes first on PATH), run `{exe} group ...` instead \
             (and `{exe} overlaps ...`, `{exe} color ...`).\n\n"
        ));
    }
    if members.is_empty() {
        out.push_str("The group has no projects right now. Ask the user to add some.\n");
        return out;
    }
    out.push_str("| Project | Project id | Checkout | Root branch |\n|---|---|---|---|\n");
    for m in members {
        out.push_str(&format!("| {} | `{}` | `{}` | `{}` |\n", m.name, m.id, m.path.display(), m.branch));
    }
    out.push_str(
        "\nYou can read every checkout above. Workers make their changes in worktrees of their own, \
         on the branch you spawn them with.\n",
    );
    out
}

fn settings_json(members: &[Member], exe: Option<&str>) -> Result<String> {
    let mut allow: Vec<String> = [
        "Bash(nebula-remote group:*)",
        "Bash(nebula-remote overlaps:*)",
        "Bash(nebula-remote color:*)",
        "Bash(nebula orchestrator list:*)",
        "Bash(nebula orchestrator read:*)",
        "Bash(nebula orchestrator send:*)",
        "Bash(nebula orchestrator review:*)",
        "Bash(nebula sessions:*)",
        "Bash(nebula read:*)",
        "Bash(nebula ask:*)",
        "Bash(gh pr view:*)",
        "Bash(gh pr list:*)",
        "Bash(gh pr checks:*)",
        "Bash(gh issue view:*)",
        "Bash(gh issue list:*)",
    ]
    .map(String::from)
    .into();
    if let Some(exe) = exe {
        allow.insert(3, format!("Bash({exe} group:*)"));
        allow.insert(4, format!("Bash({exe} overlaps:*)"));
        allow.insert(5, format!("Bash({exe} color:*)"));
    }
    let dirs: Vec<String> = members.iter().map(|m| m.path.display().to_string()).collect();
    let settings = serde_json::json!({
        "permissions": { "allow": allow, "additionalDirectories": dirs },
    });
    Ok(serde_json::to_string_pretty(&settings)? + "\n")
}

/// Starts the group's orchestrator in its folder (making the folder first)
/// and names its project for the group.
pub async fn start_orchestrator(store: &GroupStore, id: &str, members: &[Member]) -> Result<AgentId> {
    let group = store.get(id).context("no such group")?;
    write_folder(&group, members)?;
    let (project, agent) = orchestrator::start_in(&folder(id), &orchestrator_name(&group.name)).await?;
    store.set_orchestrator(id, &agent)?;
    let rename = ClientRequest::RenameProject { req_id: 1, id: project, name: project_name(&group.name) };
    if let Err(e) = daemon::acked(rename, 1).await {
        tracing::warn!(group = %id, error = %e, "couldn't name the group's project");
    }
    Ok(agent)
}

/// The project that is a group's orchestrator folder.
pub fn folder_project<'a>(id: &str, projects: impl IntoIterator<Item = &'a Project>) -> Option<&'a Project> {
    let dir = folder(id);
    let canonical = dir.canonicalize().unwrap_or_else(|_| dir.clone());
    projects.into_iter().find(|p| p.repo_path == canonical || p.repo_path == dir)
}

/// The group's orchestrator: the session it started, or else any live
/// orchestrator in its folder.
pub fn find_orchestrator<'a>(
    group: &Group,
    projects: &[&Project],
    worktrees: &[&Worktree],
    agents: &'a [&'a Agent],
) -> Option<&'a Agent> {
    let usable = |a: &&&Agent| !a.archived && a.role == AgentRole::Orchestrator;
    if let Some(a) = agents.iter().filter(usable).find(|a| group.orchestrator.as_deref() == Some(a.id.as_str())) {
        return Some(a);
    }
    let project = folder_project(&group.id, projects.iter().copied())?;
    let in_folder: Vec<&WorktreeId> = worktrees.iter().filter(|w| w.project_id == project.id).map(|w| &w.id).collect();
    agents.iter().filter(usable).find(|a| in_folder.contains(&&a.worktree_id)).copied()
}

// -- workers --

/// Session and group ids name files: nothing but ULID-ish characters.
fn safe(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn track(group: &str, agent: &str) -> Result<()> {
    if !safe(group) || !safe(agent) {
        bail!("not a session id: {agent:?}");
    }
    let dir = workers_dir(group);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(agent), now_ms().to_string())?;
    Ok(())
}

/// Stops tracking a worker; false when it wasn't tracked.
pub fn release(group: &str, agent: &str) -> Result<bool> {
    if !safe(group) || !safe(agent) {
        return Ok(false);
    }
    match std::fs::remove_file(workers_dir(group).join(agent)) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// The group's tracked workers, oldest first.
pub fn workers(group: &str) -> Vec<String> {
    if !safe(group) {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(workers_dir(group)) else { return Vec::new() };
    let mut out: Vec<(i64, String)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok().filter(|n| safe(n))?;
            let at = std::fs::read_to_string(e.path()).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
            Some((at, name))
        })
        .collect();
    out.sort();
    out.into_iter().map(|(_, name)| name).collect()
}

/// Forgets every worker of a group that's gone.
pub fn forget(group: &str) {
    if safe(group) {
        let _ = std::fs::remove_dir_all(workers_dir(group));
    }
}

// -- telling the orchestrator --

/// A worker's news for its orchestrator.
#[derive(Debug, Clone)]
pub struct Note {
    pub agent: String,
    pub name: String,
    pub project: String,
    pub branch: Option<String>,
    pub waiting: bool,
    pub headline: Option<String>,
}

/// One message for several notes: the latest per worker, in order.
pub fn note_message(notes: &[Note]) -> String {
    let mut latest: Vec<&Note> = Vec::new();
    for n in notes {
        latest.retain(|old| old.agent != n.agent);
        latest.push(n);
    }
    let mut out = format!("{GROUP_TAG} Worker update — `nebula read` a worker before acting on it:");
    for n in latest {
        let place = match &n.branch {
            Some(b) => format!("{}, branch {b}", n.project),
            None => n.project.clone(),
        };
        let what = if n.waiting { "is waiting on the user" } else { "finished its turn" };
        out.push_str(&format!("\n- “{}” ({place}, session {}) {what}", n.name, n.agent));
        match n.headline.as_deref().map(|h| h.split_whitespace().collect::<Vec<_>>().join(" ")) {
            Some(h) if !h.is_empty() => out.push_str(&format!(": {}", clip(&h, 200))),
            _ => out.push('.'),
        }
    }
    out
}

// -- the CLI the orchestrator runs --

/// The group a CLI call acts for: `--group`, else the group whose
/// orchestrator is running it, else the group whose folder it runs in.
pub fn resolve(explicit: Option<&str>) -> Result<Group> {
    let groups = read_all();
    if let Some(id) = explicit {
        return groups
            .into_iter()
            .find(|g| g.id == id || g.name.eq_ignore_ascii_case(id))
            .with_context(|| format!("no group {id:?}"));
    }
    let caller = nebula_core::env::non_empty(nebula_core::env::AGENT_ID);
    if let Some(g) = groups.iter().find(|g| caller.is_some() && g.orchestrator == caller) {
        return Ok(g.clone());
    }
    if let Ok(cwd) = std::env::current_dir() {
        let root = root();
        if let Some(g) = groups.iter().find(|g| cwd.starts_with(root.join(&g.id))) {
            return Ok(g.clone());
        }
    }
    bail!("run this from a group's orchestrator session, or pass --group <id>")
}

struct Tree {
    projects: Vec<Project>,
    worktrees: Vec<Worktree>,
    agents: Vec<Agent>,
}

async fn tree() -> Result<Tree> {
    let (projects, worktrees, agents) = daemon::snapshot().await?;
    Ok(Tree { projects, worktrees, agents })
}

impl Tree {
    fn place(&self, agent: &Agent) -> (String, Option<String>) {
        let worktree = self.worktrees.iter().find(|w| w.id == agent.worktree_id);
        let project = worktree
            .and_then(|w| self.projects.iter().find(|p| p.id == w.project_id))
            .map_or_else(String::new, |p| p.name.clone());
        let branch = worktree.filter(|w| !w.is_main).map(|w| w.branch.clone());
        (project, branch)
    }

    fn project_of(&self, agent: &Agent) -> Option<&ProjectId> {
        self.worktrees.iter().find(|w| w.id == agent.worktree_id).map(|w| &w.project_id)
    }
}

#[derive(Serialize)]
struct WorkerView {
    id: String,
    name: String,
    project: String,
    branch: Option<String>,
    status: &'static str,
    unseen: bool,
}

/// `nebula-remote group show`.
pub async fn show(group: &Group, json: bool) -> Result<()> {
    let t = tree().await?;
    let members = resolve_members(group, &t.projects, &t.worktrees);
    let workers: Vec<WorkerView> = workers(&group.id)
        .iter()
        .filter_map(|id| t.agents.iter().find(|a| a.id.as_str() == id && !a.archived))
        .map(|a| {
            let (project, branch) = t.place(a);
            WorkerView {
                id: a.id.to_string(),
                name: a.name.clone(),
                project,
                branch,
                status: a.status.as_str(),
                unseen: a.unseen,
            }
        })
        .collect();
    if json {
        let out = serde_json::json!({
            "id": group.id, "name": group.name, "projects": members, "workers": workers,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    println!("Group “{}” ({})\n\nProjects:", group.name, group.id);
    if members.is_empty() {
        println!("  (none: ask the user to add some)");
    }
    for m in &members {
        println!("  {}  {}  {}  (root branch {})", m.name, m.id, m.path.display(), m.branch);
    }
    println!("\nWorkers:");
    if workers.is_empty() {
        println!("  (none yet: start them with `nebula-remote group spawn`)");
    }
    for w in &workers {
        let place = w.branch.as_ref().map_or_else(|| w.project.clone(), |b| format!("{} · {b}", w.project));
        let unseen = if w.unseen { ", unread" } else { "" };
        println!("  {}  {}{unseen}  “{}”  {place}", w.id, w.status, w.name);
    }
    Ok(())
}

/// The member a `--project` names: its id, or its name.
fn member<'a>(members: &'a [Member], raw: &str) -> Result<&'a Member> {
    if let Some(m) = members.iter().find(|m| m.id == raw) {
        return Ok(m);
    }
    let named: Vec<&Member> = members.iter().filter(|m| m.name.eq_ignore_ascii_case(raw.trim())).collect();
    match named.as_slice() {
        [one] => Ok(one),
        [] => {
            let names: Vec<&str> = members.iter().map(|m| m.name.as_str()).collect();
            bail!("{raw:?} isn't one of this group's projects ({})", names.join(", "))
        }
        _ => bail!("several of the group's projects are called {raw:?}: use its id"),
    }
}

/// Where a worker starts, and how it's named and colored.
pub struct Spawn<'a> {
    /// A member's name or id.
    pub project: &'a str,
    pub branch: Option<&'a str>,
    pub name: Option<&'a str>,
    /// Its worktree's color on the map, as given.
    pub color: Option<&'a str>,
}

/// `nebula-remote group spawn`: a worker in one of the group's projects,
/// on `branch` (found or cut) or in the root checkout, tracked so the
/// orchestrator hears when it finishes.
pub async fn spawn(group: &Group, how: Spawn<'_>, task: &str) -> Result<()> {
    let Spawn { project, branch, name, color } = how;
    let task = task.trim();
    if task.is_empty() {
        bail!("give the worker a task");
    }
    // Checked first: a color that won't parse shouldn't leave a worker
    // started and uncolored.
    let color = color.map(colors::parse).transpose()?;
    let t = tree().await?;
    let members = resolve_members(group, &t.projects, &t.worktrees);
    let m = member(&members, project)?;
    // The spawn runs as the group's orchestrator, whoever types it: the
    // daemon refuses any other caller, such as an ordinary session.
    let caller = group
        .orchestrator
        .clone()
        .or_else(|| nebula_core::env::non_empty(nebula_core::env::AGENT_ID))
        .context("the group has no orchestrator yet: start it from the map")?;
    let branch = branch.map(str::trim).filter(|b| !b.is_empty());
    let worktree = branch.and_then(|b| {
        t.worktrees.iter().find(|w| w.project_id.as_str() == m.id && w.id.as_str() == b).map(|w| w.id.clone())
    });
    let (kind, custom_harness, model, effort) = launch::default_harness();
    let req = ClientRequest::OrchestratorSpawn {
        req_id: 1,
        caller: AgentId::from(caller),
        project: ProjectId::from(m.id.clone()),
        branch: if worktree.is_some() { None } else { branch.map(str::to_string) },
        worktree,
        base: None,
        name: name.map(str::trim).unwrap_or_default().chars().take(MAX_NAME).collect(),
        kind,
        custom_harness,
        model,
        effort,
        starting_prompt: task.to_string(),
    };
    let agent = match created(req, WORKTREE_TIMEOUT).await? {
        EntityId::Agent(id) => id,
        other => bail!("nebula created {other:?}, not a session"),
    };
    track(&group.id, agent.as_str())?;
    let place = branch.map_or_else(|| "its root checkout".to_string(), |b| format!("branch {b}"));
    println!("started worker {agent} in {} on {place}", m.name);
    if let Some(color) = color {
        // The session is new: its worktree, cut for it or not, is in a fresh snapshot.
        let (_, _, agents) = daemon::snapshot().await?;
        match agents.iter().find(|a| a.id == agent) {
            Some(a) => {
                colors::set(a.worktree_id.as_str(), Some(&color))?;
                println!("colored its worktree {}", colors::describe(&color));
            }
            None => println!("couldn't color its worktree: run `nebula-remote color set {color} --session {agent}`"),
        }
    }
    println!("you'll get a {GROUP_TAG} message when it finishes a turn or needs the user");
    Ok(())
}

/// `nebula-remote group adopt`: coordinate a session started some other way.
pub async fn adopt(group: &Group, session: &str) -> Result<()> {
    let t = tree().await?;
    let agent = t
        .agents
        .iter()
        .find(|a| a.id.as_str() == session && !a.archived)
        .with_context(|| format!("no session {session:?}"))?;
    let in_group = t.project_of(agent).is_some_and(|p| group.projects.iter().any(|g| g == p.as_str()));
    if !in_group {
        bail!("“{}” isn't in one of this group's projects", agent.name);
    }
    if agent.role == AgentRole::Orchestrator {
        bail!("“{}” is an orchestrator, not a worker", agent.name);
    }
    track(&group.id, agent.id.as_str())?;
    println!("now coordinating “{}”", agent.name);
    Ok(())
}

/// `nebula-remote group release`.
pub fn release_cli(group: &Group, session: &str) -> Result<()> {
    if release(&group.id, session)? {
        println!("stopped tracking {session}");
    } else {
        println!("{session} wasn't one of this group's workers");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(id: &str, projects: &[&str]) -> Group {
        Group {
            id: id.into(),
            name: id.to_uppercase(),
            projects: projects.iter().map(|p| p.to_string()).collect(),
            orchestrator: None,
            created_at: 0,
        }
    }

    #[test]
    fn a_project_belongs_to_one_group() {
        let groups = [group("a", &["p1", "p2"])];
        assert_eq!(members(&groups, None, vec!["p3".into(), "p3".into(), "p4".into()]).unwrap(), ["p3", "p4"]);
        assert!(members(&groups, None, vec!["p2".into()]).is_err());
        // Editing a group keeps its own projects.
        assert_eq!(members(&groups, Some("a"), vec!["p2".into()]).unwrap(), ["p2"]);
        assert!(members(&groups, None, vec![]).is_err());
    }

    #[test]
    fn names_are_one_line_and_short() {
        assert_eq!(clean_name("  Checkout \n flow ").unwrap(), "Checkout flow");
        assert!(clean_name("   ").is_err());
        assert!(clean_name(&"x".repeat(61)).is_err());
    }

    #[test]
    fn notes_keep_the_latest_per_worker() {
        let note = |agent: &str, waiting: bool, headline: Option<&str>| Note {
            agent: agent.into(),
            name: format!("{agent} work"),
            project: "api".into(),
            branch: Some("orders".into()),
            waiting,
            headline: headline.map(str::to_string),
        };
        let text = note_message(&[
            note("A1", true, Some("Wants to run Bash: npm test")),
            note("B2", false, None),
            note("A1", false, Some("Added the\nendpoint")),
        ]);
        assert!(text.starts_with(GROUP_TAG), "{text}");
        let lines: Vec<&str> = text.lines().skip(1).collect();
        assert_eq!(
            lines,
            [
                "- “B2 work” (api, branch orders, session B2) finished its turn.",
                "- “A1 work” (api, branch orders, session A1) finished its turn: Added the endpoint",
            ]
        );
    }

    #[test]
    fn worker_ids_are_safe_file_names() {
        assert!(safe("01JABCDEF"));
        for bad in ["", "../x", "a/b", ".", "a b"] {
            assert!(!safe(bad), "{bad:?}");
        }
    }

    #[test]
    fn group_md_lists_the_checkouts() {
        let g = group("g1", &["p1"]);
        let m = Member { id: "p1".into(), name: "api".into(), path: "/home/u/api".into(), branch: "main".into() };
        let md = group_md(&g, &[m], Some("/opt/nr/nebula-remote"));
        assert!(md.contains("| api | `p1` | `/home/u/api` | `main` |"), "{md}");
        assert!(md.contains("run `/opt/nr/nebula-remote group ...` instead"), "{md}");
        let json = settings_json(&[], Some("/opt/nr/nebula-remote")).unwrap();
        let settings: serde_json::Value = serde_json::from_str(&json).unwrap();
        let allow = settings["permissions"]["allow"].as_array().unwrap();
        assert!(allow.iter().any(|a| a == "Bash(nebula-remote group:*)"));
        assert!(allow.iter().any(|a| a == "Bash(/opt/nr/nebula-remote group:*)"));
        assert!(allow.iter().any(|a| a == "Bash(/opt/nr/nebula-remote overlaps:*)"));
        assert!(allow.iter().any(|a| a == "Bash(/opt/nr/nebula-remote color:*)"));
    }
}
