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
//!
//! A TASK ORCHESTRATOR is the same machinery for one piece of work rather
//! than a set of repos: as many as you like, each with a name, a color its
//! workers' worktrees get, and either a few projects to keep to or none
//! (any project). Tasks may share projects, with each other and with a
//! group, since they draw no frame on the map. Each is a file of its own,
//! `<data>/tasks/<id>.json`, so the global orchestrator can start one from
//! the CLI (`nebula-remote task new`) while the server runs; the server
//! reads the folder again every couple of seconds.
//!
//! A task can be LED BY A SESSION instead ([`Group::lead`]; `task new
//! --lead`, or from the map): an ordinary session coordinates it from its
//! own project, with no folder and no orchestrator role. It's the user's
//! session, so nothing done to the task renames, stops or archives it.

use crate::colors;
use crate::config::{data_dir, now_ms, write_private};
use crate::daemon;
use crate::launch::{self, created, WORKTREE_TIMEOUT};
use crate::orchestrator;
use crate::peers::Peers;
use crate::remote;
use crate::screen::Conflict;
use crate::transcript::clip;
use anyhow::{bail, Context, Result};
use nebula_core::{
    Agent, AgentId, AgentRole, ClientRequest, EntityId, Project, ProjectId, Worktree, WorktreeId,
};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Starts a message nebula-remote typed into a group's orchestrator.
pub const GROUP_TAG: &str = "[group]";
const CLAUDE_MD: &str = include_str!("../../orchestrator/GROUP.md");
const TASK_MD: &str = include_str!("../../orchestrator/TASK.md");
const MAX_NAME: usize = 60;
/// The most of a task's brief kept, in characters.
const MAX_BRIEF: usize = 4000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Projects that make one product, framed together on the map.
    #[default]
    Group,
    /// One piece of work, in any project or a few.
    Task,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    #[serde(default)]
    pub kind: Kind,
    pub name: String,
    /// nebula project ids, in the order they were added. A task with none
    /// may work in any project.
    pub projects: Vec<String>,
    /// Its orchestrator session, once started.
    #[serde(default)]
    pub orchestrator: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    /// A task's color (`#rrggbb`): its workers' worktrees get it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// What a task was started for, as the user or the global orchestrator
    /// put it: its orchestrator's first prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    /// A task's projects on machines linked to this one, picked by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remote: Vec<Remote>,
    /// A task's `orchestrator` is an ordinary session that leads it: not
    /// ours to rename, stop or archive.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lead: bool,
}

/// A project on a linked machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remote {
    /// The link's id here.
    pub machine: String,
    pub project: String,
    /// The project's name when it was picked.
    pub name: String,
}

impl Group {
    pub fn is_task(&self) -> bool {
        self.kind == Kind::Task
    }

    /// A task that was kept to no projects: any on this machine. Another
    /// machine's are only ever ones that were picked.
    pub fn any_project(&self) -> bool {
        self.is_task() && self.projects.is_empty() && self.remote.is_empty()
    }

    /// This machine's projects it keeps to, or None for any.
    pub fn scope(&self) -> Option<HashSet<&str>> {
        (!self.projects.is_empty() || !self.remote.is_empty()).then(|| self.projects.iter().map(String::as_str).collect())
    }

    /// "group" or "task", for messages.
    pub fn noun(&self) -> &'static str {
        match self.kind {
            Kind::Group => "group",
            Kind::Task => "task",
        }
    }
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

fn tasks_dir() -> PathBuf {
    data_dir().join("tasks")
}

fn task_path(id: &str) -> PathBuf {
    tasks_dir().join(format!("{id}.json"))
}

/// Every group, as last saved.
fn read_groups() -> Vec<Group> {
    std::fs::read(groups_path())
        .ok()
        .and_then(|b| serde_json::from_slice::<GroupsFile>(&b).ok())
        .map(|f| f.groups.into_iter().filter(|g| !g.is_task()).collect())
        .unwrap_or_default()
}

/// Every task orchestrator, oldest first.
fn read_tasks() -> Vec<Group> {
    let Ok(entries) = std::fs::read_dir(tasks_dir()) else { return Vec::new() };
    let mut tasks: Vec<Group> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice::<Group>(&std::fs::read(e.path()).ok()?).ok())
        .filter(|t| safe(&t.id) && is_task_id(&t.id))
        .map(|mut t| {
            t.kind = Kind::Task;
            t
        })
        .collect();
    tasks.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
    tasks
}

/// Task ids start with `t`, so a task's folder never takes a group's name.
fn is_task_id(id: &str) -> bool {
    id.starts_with('t')
}

fn save_task(task: &Group) -> Result<()> {
    write_private(&task_path(&task.id), &serde_json::to_vec_pretty(task)?)
}

/// Every group and task orchestrator, as last saved. For the CLI, which
/// only reads the files.
pub fn read_all() -> Vec<Group> {
    let mut all = read_groups();
    all.extend(read_tasks());
    all
}

/// The sessions that are some group's orchestrator.
pub fn orchestrator_ids() -> HashSet<String> {
    read_all().into_iter().filter_map(|g| g.orchestrator).collect()
}

/// The task an ordinary session leads.
pub fn led_from<'a>(groups: &'a [Group], session: &str) -> Option<&'a Group> {
    groups.iter().find(|g| g.lead && g.orchestrator.as_deref() == Some(session))
}

/// The ordinary sessions that lead a task.
pub fn leaders() -> HashSet<String> {
    read_tasks().into_iter().filter(|t| t.lead).filter_map(|t| t.orchestrator).collect()
}

/// Refuses a session that can't lead a new task. `checkout` is its
/// project's.
pub fn may_lead(groups: &[Group], agent: &Agent, checkout: &Path) -> Result<()> {
    let name = &agent.name;
    let why = if agent.archived {
        format!("“{name}” is archived")
    } else if agent.role == AgentRole::Orchestrator {
        format!("“{name}” is an orchestrator already: start a task orchestrator instead")
    } else if checkout.starts_with(root()) {
        // Ending that group or task takes its folder, and this with it.
        format!("“{name}” is in an orchestrator's folder: lead from a session in a project")
    } else if let Some(t) = led_from(groups, agent.id.as_str()) {
        format!("“{name}” leads the task “{}” already: end that one first", t.name)
    } else if crate::workers::is_led(agent.id.as_str()) {
        format!("“{name}” works for a linked machine's orchestrator: take it back first")
    } else {
        return Ok(());
    };
    Err(Conflict(why).into())
}

/// The server's copy of the groups, and the only writer of the file.
pub struct GroupStore {
    groups: RwLock<Vec<Group>>,
}

impl GroupStore {
    pub fn load() -> Self {
        Self { groups: RwLock::new(read_all()) }
    }

    /// Reads the task files again, for tasks the CLI started or changed.
    /// True when something changed.
    pub fn reload_tasks(&self) -> bool {
        let fresh = read_tasks();
        let mut all = self.groups.write();
        let same = {
            let now: Vec<&Group> = all.iter().filter(|g| g.is_task()).collect();
            now.len() == fresh.len()
                && now.iter().zip(&fresh).all(|(a, b)| {
                    serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
                })
        };
        if !same {
            all.retain(|g| !g.is_task());
            all.extend(fresh);
        }
        !same
    }

    pub fn list(&self) -> Vec<Group> {
        self.groups.read().clone()
    }

    pub fn get(&self, id: &str) -> Option<Group> {
        self.groups.read().iter().find(|g| g.id == id).cloned()
    }

    /// The group a project belongs to (tasks aside: they share projects).
    pub fn of_project(&self, project: &str) -> Option<Group> {
        self.groups.read().iter().find(|g| !g.is_task() && g.projects.iter().any(|p| p == project)).cloned()
    }

    pub fn create(&self, name: &str, projects: Vec<String>) -> Result<Group> {
        let mut groups = self.groups.write();
        let group = Group {
            id: new_id('g'),
            kind: Kind::Group,
            name: clean_name(name)?,
            projects: members(&groups, None, projects)?,
            orchestrator: None,
            created_at: now_ms(),
            color: None,
            brief: None,
            remote: Vec::new(),
            lead: false,
        };
        groups.push(group.clone());
        save(&groups)?;
        Ok(group)
    }

    /// A task (its orchestrator not yet started, unless it's the session
    /// `lead`): see [`new_task`].
    pub fn create_task(&self, name: &str, projects: Vec<String>, remote: Vec<Remote>, color: Option<&str>, brief: Option<&str>, lead: Option<&str>) -> Result<Group> {
        let mut groups = self.groups.write();
        let taken: HashSet<String> = groups.iter().filter_map(|g| g.color.clone()).collect();
        let task = new_task(name, projects, remote, color, brief, &taken, lead)?;
        groups.push(task.clone());
        Ok(task)
    }

    /// Renames the group, or sets its projects (a task's on other machines
    /// apart).
    pub fn edit(&self, id: &str, name: Option<&str>, projects: Option<Vec<String>>, remote: Option<Vec<Remote>>) -> Result<Group> {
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
        if let Some(remote) = remote.filter(|_| group.is_task()) {
            group.remote = each_once(remote);
        }
        let group = group.clone();
        if group.is_task() {
            save_task(&group)?;
        } else {
            save(&groups)?;
        }
        Ok(group)
    }

    pub fn set_orchestrator(&self, id: &str, agent: &AgentId) -> Result<()> {
        let mut groups = self.groups.write();
        let group = groups.iter_mut().find(|g| g.id == id).context("no such group")?;
        group.orchestrator = Some(agent.to_string());
        // One in the task's own folder, taking over from a session that's gone.
        group.lead = false;
        if group.is_task() {
            let task = group.clone();
            save_task(&task)
        } else {
            save(&groups)
        }
    }

    pub fn remove(&self, id: &str) -> Result<Option<Group>> {
        let mut groups = self.groups.write();
        let Some(at) = groups.iter().position(|g| g.id == id) else { return Ok(None) };
        let group = groups.remove(at);
        if group.is_task() {
            match std::fs::remove_file(task_path(&group.id)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        } else {
            save(&groups)?;
        }
        Ok(Some(group))
    }
}

/// Writes groups.json: the groups, never the tasks (a file each).
fn save(groups: &[Group]) -> Result<()> {
    let file = GroupsFile { groups: groups.iter().filter(|g| !g.is_task()).cloned().collect() };
    write_private(&groups_path(), &serde_json::to_vec_pretty(&file)?)
}

fn new_id(prefix: char) -> String {
    let mut bytes = [0u8; 5];
    rand::fill(&mut bytes);
    format!("{prefix}{}", hex::encode(bytes))
}

/// Makes a task orchestrator's file: its name, the projects it keeps to
/// (none: any), its color (given, else one no task or worktree has yet)
/// and its brief. `taken` is the other tasks' colors; `lead`, the ordinary
/// session that leads it, checked with [`may_lead`].
pub fn new_task(name: &str, projects: Vec<String>, remote: Vec<Remote>, color: Option<&str>, brief: Option<&str>, taken: &HashSet<String>, lead: Option<&str>) -> Result<Group> {
    let mut scope: Vec<String> = Vec::new();
    for p in projects {
        if !scope.contains(&p) {
            scope.push(p);
        }
    }
    let color = match color {
        Some(c) => colors::parse(c)?,
        None => colors::unused(taken),
    };
    let brief = brief.map(str::trim).filter(|b| !b.is_empty()).map(|b| b.chars().take(MAX_BRIEF).collect());
    let task = Group {
        id: new_id('t'),
        kind: Kind::Task,
        name: clean_name(name)?,
        projects: scope,
        orchestrator: lead.map(str::to_string),
        created_at: now_ms(),
        color: Some(color),
        brief,
        remote: each_once(remote),
        lead: lead.is_some(),
    };
    save_task(&task)?;
    Ok(task)
}

fn each_once(remote: Vec<Remote>) -> Vec<Remote> {
    let mut out: Vec<Remote> = Vec::new();
    for r in remote {
        if !out.iter().any(|o| o.machine == r.machine && o.project == r.project) {
            out.push(r);
        }
    }
    out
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
/// sits inside one group's frame on the map. A task's: each once, and
/// none at all means any project.
fn members(groups: &[Group], this: Option<&str>, projects: Vec<String>) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for p in projects {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    if this.is_some_and(|id| groups.iter().any(|g| g.id == id && g.is_task())) {
        return Ok(out);
    }
    if out.is_empty() {
        return Err(Conflict("pick at least one project".into()).into());
    }
    for g in groups.iter().filter(|g| Some(g.id.as_str()) != this && !g.is_task()) {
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

/// The group's projects that nebula still has, in the group's order. For a
/// task that keeps to no projects, every project but an orchestrator's own
/// folder, by name.
pub fn resolve_members(group: &Group, projects: &[Project], worktrees: &[Worktree], agents: &[Agent]) -> Vec<Member> {
    let picked: Vec<&Project> = if group.any_project() {
        work_projects(projects, worktrees, agents)
    } else {
        group.projects.iter().filter_map(|id| projects.iter().find(|p| p.id.as_str() == id)).collect()
    };
    picked
        .into_iter()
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

/// Every project but the orchestrators' own folders, by name.
pub fn work_projects<'a>(projects: &'a [Project], worktrees: &[Worktree], agents: &[Agent]) -> Vec<&'a Project> {
    let mut all: Vec<&Project> = projects.iter().filter(|p| !orchestrator_folder(p, worktrees, agents)).collect();
    all.sort_by_key(|p| p.name.to_lowercase());
    all
}

/// A project that is an orchestrator's folder: a group's or task's, or
/// one an orchestrator session runs in (the global one's).
pub fn orchestrator_folder(project: &Project, worktrees: &[Worktree], agents: &[Agent]) -> bool {
    project.repo_path.starts_with(root())
        || agents.iter().any(|a| {
            a.role == AgentRole::Orchestrator
                && worktrees.iter().any(|w| w.id == a.worktree_id && w.project_id == project.id)
        })
}

/// The session name of a group's or task's orchestrator.
pub fn orchestrator_name(group: &Group) -> String {
    format!("{} orchestrator", group.name)
}

/// The name its folder goes by in nebula.
pub fn project_name(group: &Group) -> String {
    format!("{} ({})", group.name, group.noun())
}

/// Writes the orchestrator's folder: the guidance, the member list, and
/// its permissions. Every file here is ours and rewritten each time.
pub fn write_folder(group: &Group, members: &[Member]) -> Result<()> {
    let dir = folder(&group.id);
    std::fs::create_dir_all(dir.join(".claude"))?;
    let exe = own_exe();
    let (guidance, about) = match group.kind {
        Kind::Group => (CLAUDE_MD.to_string(), ("group.md", group_md(group, members, exe.as_deref()))),
        Kind::Task => {
            let machines = if group.remote.is_empty() { Vec::new() } else { Peers::load().names() };
            (guidance(TASK_MD, false), ("task.md", task_md(group, members, &machines, exe.as_deref())))
        }
    };
    let files = [
        (dir.join("CLAUDE.md"), guidance),
        (dir.join(about.0), about.1),
        (dir.join(".claude/settings.json"), settings_json(members, exe.as_deref())?),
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

/// TASK.md as one kind of reader gets it: a task orchestrator, or an
/// ordinary session that leads a task. Lines between `<!-- orchestrator -->`
/// and `<!-- /orchestrator -->` are for the first alone, `leader` ones for
/// the second, and the marks go.
fn guidance(text: &str, leader: bool) -> String {
    let mut out = String::new();
    let mut keep = true;
    for line in text.lines() {
        match line.trim() {
            "<!-- orchestrator -->" => keep = !leader,
            "<!-- leader -->" => keep = leader,
            "<!-- /orchestrator -->" | "<!-- /leader -->" => keep = true,
            _ if keep => {
                out.push_str(line);
                out.push('\n');
            }
            _ => {}
        }
    }
    out
}

/// `nebula-remote task rules`: how to run the task, for whoever does.
pub fn rules(task: &Group) -> String {
    let mut out = guidance(TASK_MD, task.lead);
    if !task.lead {
        return out;
    }
    if let Some(exe) = own_exe() {
        out.push_str(&format!(
            "\nThe nebula-remote that manages this task is `{exe}`: if `nebula-remote task` isn't a command \
             where you are, or doesn't know the task, run `{exe} task ...` instead.\n"
        ));
    }
    out.push_str(&format!("\n## The task: {}\n\n", task.name));
    match &task.brief {
        Some(brief) => brief.lines().for_each(|l| out.push_str(&format!("> {l}\n"))),
        None => out.push_str("What you and the user are working on in this session. Ask them if that isn't clear.\n"),
    }
    out
}

/// What the server types into a session made a task's leader from the map.
/// The rules are long, so it's told how to read them.
pub fn lead_message(task: &Group) -> String {
    let exe = own_exe().unwrap_or_else(|| "nebula-remote".into());
    let about = match &task.brief {
        Some(brief) => format!("What it's for:\n\n{brief}"),
        None => "It's for what we're working on in this session: ask me if that isn't clear.".into(),
    };
    format!(
        "[task] You lead the task “{}” now: this session coordinates it, and starts workers for its parts. \
         Run `{exe} task rules` first to read how.\n\n{about}",
        task.name
    )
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

fn task_md(task: &Group, members: &[Member], machines: &[(String, String)], exe: Option<&str>) -> String {
    let mut out = format!(
        "# {}\n\nTask id `{}`. nebula-remote keeps this file current: it changes when the user edits the task.\n\n",
        task.name, task.id
    );
    if let Some(color) = &task.color {
        out.push_str(&format!(
            "Your color on the map is {}: `nebula-remote task spawn` gives every worker's worktree this color, so the user sees which are yours.\n\n",
            colors::describe(color)
        ));
    }
    if let Some(exe) = exe {
        out.push_str(&format!(
            "The nebula-remote that manages this task is `{exe}`. If `nebula-remote task` isn't a \
             command where you are (an older build comes first on PATH), run `{exe} task ...` instead \
             (and `{exe} overlaps ...`, `{exe} color ...`).\n\n"
        ));
    }
    if let Some(brief) = &task.brief {
        out.push_str("## What you were started for\n\n");
        for line in brief.lines() {
            out.push_str(&format!("> {line}\n"));
        }
        out.push('\n');
    }
    out.push_str("## Projects\n\n");
    if task.any_project() {
        out.push_str(
            "This task may work in any project. Today nebula has these (`nebula orchestrator list --json` \
             has the current list):\n\n",
        );
    } else {
        out.push_str("Keep to these projects: `task spawn` refuses any other.\n\n");
    }
    if !task.remote.is_empty() {
        out.push_str("On other machines (see “Work on another machine” in your instructions):\n\n| Project | Machine | `--project` |\n|---|---|---|\n");
        for r in &task.remote {
            let cell = |s: &str| s.replace(['|', '`'], " ");
            out.push_str(&format!(
                "| {} | {} | `{}` |\n",
                cell(&r.name),
                cell(&remote::machine_name(machines, &r.machine)),
                cell(&remote::project_handle(r, machines))
            ));
        }
        out.push_str("\nOn this machine:\n\n");
    }
    if members.is_empty() {
        out.push_str("(none right now)\n");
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
        "Bash(nebula-remote task:*)",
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
        for (at, command) in ["group", "task", "overlaps", "color"].into_iter().enumerate() {
            allow.insert(4 + at, format!("Bash({exe} {command}:*)"));
        }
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
    let agent = start(&group, members).await?;
    store.set_orchestrator(id, &agent)?;
    Ok(agent)
}

/// Writes the folder, starts the orchestrator in it (a task's with its
/// brief as the first prompt, the first time) and names the project.
async fn start(group: &Group, members: &[Member]) -> Result<AgentId> {
    write_folder(group, members)?;
    let first = group.brief.clone().filter(|_| group.is_task() && (group.orchestrator.is_none() || group.lead));
    let (project, agent) = orchestrator::start_in(&folder(&group.id), &orchestrator_name(group), first).await?;
    let rename = ClientRequest::RenameProject { req_id: 1, id: project, name: project_name(group) };
    if let Err(e) = daemon::acked(rename, 1).await {
        tracing::warn!(group = %group.id, error = %e, "couldn't name the orchestrator's project");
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
/// orchestrator in its folder. A task led by a session has that one or none.
pub fn find_orchestrator<'a>(
    group: &Group,
    projects: &[&Project],
    worktrees: &[&Worktree],
    agents: &'a [&'a Agent],
) -> Option<&'a Agent> {
    if group.lead {
        return agents.iter().find(|a| !a.archived && group.orchestrator.as_deref() == Some(a.id.as_str())).copied();
    }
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
pub(crate) fn safe(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Makes `agent` one of `group`'s workers, and no other group's or task's:
/// a worker answers to one orchestrator, the one that hears its news.
pub fn track(group: &str, agent: &str) -> Result<()> {
    // One on a linked machine lets go of it too.
    crate::workers::let_go(agent)?;
    track_on(group, agent, None)
}

/// [`track`], for a worker on a linked machine: the link's id is the second
/// line of its file.
pub fn track_on(group: &str, agent: &str, machine: Option<&str>) -> Result<()> {
    if !safe(group) || !safe(agent) || !machine.is_none_or(safe) {
        bail!("not a session id: {agent:?}");
    }
    if let Ok(entries) = std::fs::read_dir(data_dir().join("group-workers")) {
        for e in entries.flatten().filter(|e| e.file_name() != group) {
            let _ = std::fs::remove_file(e.path().join(agent));
        }
    }
    let dir = workers_dir(group);
    std::fs::create_dir_all(&dir)?;
    let since = now_ms().to_string();
    std::fs::write(dir.join(agent), machine.map_or(since.clone(), |m| format!("{since}\n{m}")))?;
    Ok(())
}

/// A task's worker on a linked machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteWorker {
    pub session: String,
    /// The link's id here.
    pub machine: String,
    /// Since when it's been one, by this machine's clock.
    pub at: i64,
    /// The last of its news its orchestrator was told, by the other's.
    pub heard: Option<i64>,
}

/// The group's workers on linked machines, by session.
pub fn remote_workers(group: &str) -> Vec<RemoteWorker> {
    let mut out: Vec<RemoteWorker> = workers(group)
        .into_iter()
        .filter_map(|session| {
            let text = std::fs::read_to_string(workers_dir(group).join(&session)).ok()?;
            let mut lines = text.lines();
            let at = lines.next()?.trim().parse().ok()?;
            let machine = lines.next()?.trim().to_string();
            Some(RemoteWorker { session, machine, at, heard: lines.next().and_then(|l| l.trim().parse().ok()) })
        })
        .collect();
    out.sort_by(|a, b| a.session.cmp(&b.session));
    out
}

/// Notes the last news of a worker on a linked machine: its file's third
/// line. Nothing when it was let go meanwhile.
pub fn heard(group: &str, session: &str, news: i64) -> Result<()> {
    if let Some(w) = remote_workers(group).into_iter().find(|w| w.session == session) {
        write_private(&workers_dir(group).join(session), format!("{}\n{}\n{news}", w.at, w.machine).as_bytes())?;
    }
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
            let at = std::fs::read_to_string(e.path()).ok().and_then(|t| t.lines().next()?.trim().parse().ok()).unwrap_or(0);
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
    /// The linked machine it's on, by name; None: this one.
    pub machine: Option<String>,
}

/// One message for several notes: the latest per worker, in order.
pub fn note_message(notes: &[Note]) -> String {
    let mut latest: Vec<&Note> = Vec::new();
    for n in notes {
        latest.retain(|old| old.agent != n.agent);
        latest.push(n);
    }
    let mut out = format!("{GROUP_TAG} Worker update — `nebula read` a worker before acting on it");
    if latest.iter().any(|n| n.machine.is_some()) {
        out.push_str(" (`nebula-remote task read` for one on another machine)");
    }
    out.push(':');
    for n in latest {
        let on = n.machine.as_ref().map_or_else(String::new, |m| format!(" on {m}"));
        let place = match &n.branch {
            Some(b) => format!("{}{on}, branch {b}", n.project),
            None => format!("{}{on}", n.project),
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
    bail!("run this from a group's or task's orchestrator session, or pass --group <id> (--task <id>)")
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
    fn members(&self, group: &Group) -> Vec<Member> {
        resolve_members(group, &self.projects, &self.worktrees, &self.agents)
    }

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

    /// A group's or task's tracked workers that nebula still has.
    fn worker_views(&self, group: &str) -> Vec<WorkerView> {
        workers(group)
            .iter()
            .filter_map(|id| self.agents.iter().find(|a| a.id.as_str() == id && !a.archived))
            .map(|a| {
                let (project, branch) = self.place(a);
                WorkerView {
                    id: a.id.to_string(),
                    name: a.name.clone(),
                    project,
                    branch,
                    status: a.status.as_str().to_string(),
                    unseen: a.unseen,
                    machine: None,
                }
            })
            .collect()
    }
}

#[derive(Serialize)]
struct WorkerView {
    id: String,
    name: String,
    project: String,
    branch: Option<String>,
    status: String,
    unseen: bool,
    /// The linked machine it's on, by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    machine: Option<String>,
}

/// `nebula-remote group show`.
pub async fn show(group: &Group, json: bool) -> Result<()> {
    let t = tree().await?;
    let members = t.members(group);
    let mut workers = t.worker_views(&group.id);
    let mut away = Vec::new();
    for (machine, list) in remote::workers_there(group).await {
        match list {
            Err(e) => away.push(e),
            Ok(list) => workers.extend(list.into_iter().map(|w| WorkerView {
                id: w.id,
                name: w.name,
                project: w.project,
                branch: Some(w.branch),
                status: w.status,
                unseen: w.unseen,
                machine: Some(machine.clone()),
            })),
        }
    }
    let machines = if group.remote.is_empty() { Vec::new() } else { Peers::load().names() };
    if json {
        let out = serde_json::json!({
            "id": group.id, "kind": group.kind, "name": group.name, "color": group.color,
            "any_project": group.any_project(), "led_by_session": group.orchestrator.as_ref().filter(|_| group.lead),
            "projects": members, "workers": workers,
            "remote_projects": group.remote.iter().map(|r| serde_json::json!({
                "id": r.project, "name": r.name, "machine": remote::machine_name(&machines, &r.machine), "project": remote::project_handle(r, &machines),
            })).collect::<Vec<_>>(),
            "unreachable": away,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    let any = group.any_project();
    match group.kind {
        Kind::Group => println!("Group “{}” ({})", group.name, group.id),
        Kind::Task => println!("Task “{}” ({})", group.name, group.id),
    }
    if let Some(color) = &group.color {
        println!("Color: {}", colors::describe(color));
    }
    if let Some(leader) = group.orchestrator.as_ref().filter(|_| group.lead) {
        let name = t.agents.iter().find(|a| a.id.as_str() == leader && !a.archived).map_or("gone", |a| a.name.as_str());
        println!("Led by the session “{name}” ({leader})");
    }
    println!("\nProjects{}:", if any { " (any: this task isn't limited to some)" } else { "" });
    if members.is_empty() && group.remote.is_empty() {
        println!("  (none: ask the user to add some)");
    }
    for m in &members {
        println!("  {}  {}  {}  (root branch {})", m.name, m.id, m.path.display(), m.branch);
    }
    for r in &group.remote {
        println!("  {}  on {}: --project {:?}", r.name, remote::machine_name(&machines, &r.machine), remote::project_handle(r, &machines));
    }
    println!("\nWorkers:");
    for e in &away {
        println!("  (its workers on another machine can't be listed: {e})");
    }
    if workers.is_empty() && away.is_empty() {
        println!("  (none yet: start them with `nebula-remote {} spawn`)", group.noun());
    }
    for w in &workers {
        let place = w.branch.as_ref().map_or_else(|| w.project.clone(), |b| format!("{} · {b}", w.project));
        let unseen = if w.unseen { ", unread" } else { "" };
        let on = w.machine.as_ref().map_or_else(String::new, |m| format!(" on {m}"));
        println!("  {}  {}{unseen}  “{}”  {place}{on}", w.id, w.status, w.name);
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
            bail!("{raw:?} isn't one of the projects you may work in ({})", names.join(", "))
        }
        _ => bail!("several projects are called {raw:?}: use its id"),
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
    let Spawn { project, branch, color, .. } = &how;
    let task = task.trim();
    if task.is_empty() {
        bail!("give the worker a task");
    }
    // Checked first: a color that won't parse shouldn't leave a worker
    // started and uncolored. A task's workers get its color unless told.
    let color = color.map(colors::parse).transpose()?.or_else(|| group.color.clone());
    let t = tree().await?;
    let members = t.members(group);
    // A plain name is this machine's project first; `name@machine` says which.
    let here = members.iter().any(|m| m.id.as_str() == *project || m.name.eq_ignore_ascii_case(project.trim()));
    if !here && !group.remote.is_empty() {
        let machines = Peers::load().names();
        match remote::named(&group.remote, &machines, project).as_slice() {
            [one] => {
                let ours: Vec<&str> = t.agents.iter().map(|a| a.id.as_str()).collect();
                return remote::spawn(group, one, &how, color.as_deref(), task, &ours).await;
            }
            [] => {
                let there = group.remote.iter().map(|r| remote::project_handle(r, &machines));
                let names: Vec<String> = members.iter().map(|m| m.name.clone()).chain(there).collect();
                bail!("{project:?} isn't one of the projects you may work in ({})", names.join(", "));
            }
            _ => bail!("{project:?} is on several machines: say which, as name@machine (see `nebula-remote task show`)"),
        }
    }
    let m = member(&members, project)?;
    let agent = if group.lead { spawn_as_user(m, &how, task, &t).await? } else { spawn_as_orchestrator(group, m, &how, task, &t).await? };
    track(&group.id, agent.as_str())?;
    let branch = branch.map(str::trim).filter(|b| !b.is_empty());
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

/// A worker for a task an ordinary session leads. The daemon lets only an
/// orchestrator ask for a spawn, so it's started as the map starts one: the
/// project's worktree on the branch, or a new one, and a session in it.
async fn spawn_as_user(m: &Member, how: &Spawn<'_>, task: &str, t: &Tree) -> Result<AgentId> {
    let mut places = t.worktrees.iter().filter(|w| w.project_id.as_str() == m.id);
    // Joined as `create_worktree` joins it, so a second worker finds the first's.
    let branch = how.branch.map(|b| b.split_whitespace().collect::<Vec<_>>().join("-")).filter(|b| !b.is_empty());
    let worktree = match &branch {
        None => places.find(|w| w.is_main).map(|w| w.id.clone()).context("the project has no root checkout")?,
        Some(b) => match places.find(|w| w.branch == *b || w.id.as_str() == b) {
            Some(w) => w.id.clone(),
            None => launch::create_worktree(&ProjectId::from(m.id.clone()), b, None).await?,
        },
    };
    let (kind, custom, model, effort) = launch::default_harness();
    let session = launch::NewSession {
        project_id: m.id.clone(),
        place: launch::Place::Worktree { id: worktree.to_string() },
        harness: custom.unwrap_or_else(|| kind.as_str().to_string()),
        model,
        effort,
        prompt: task.to_string(),
        name: how.name.unwrap_or_default().to_string(),
        preset: None,
    };
    let taken = |w: &WorktreeId| t.agents.iter().filter(|a| a.worktree_id == *w).map(|a| a.name.clone()).collect();
    Ok(AgentId::from(launch::start(session, None, taken).await?.agent_id))
}

async fn spawn_as_orchestrator(group: &Group, m: &Member, how: &Spawn<'_>, task: &str, t: &Tree) -> Result<AgentId> {
    // The spawn runs as the group's orchestrator, whoever types it: the
    // daemon refuses any other caller, such as an ordinary session.
    let caller = group
        .orchestrator
        .clone()
        .or_else(|| nebula_core::env::non_empty(nebula_core::env::AGENT_ID))
        .with_context(|| format!("the {} has no orchestrator yet: start it from the map", group.noun()))?;
    let branch = how.branch.map(str::trim).filter(|b| !b.is_empty());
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
        name: how.name.map(str::trim).unwrap_or_default().chars().take(MAX_NAME).collect(),
        kind,
        custom_harness,
        model,
        effort,
        starting_prompt: task.to_string(),
    };
    match created(req, WORKTREE_TIMEOUT).await? {
        EntityId::Agent(id) => Ok(id),
        other => bail!("nebula created {other:?}, not a session"),
    }
}

/// `nebula-remote group adopt`: coordinate a session started some other way.
pub async fn adopt(group: &Group, session: &str) -> Result<()> {
    let t = tree().await?;
    let agent = t
        .agents
        .iter()
        .find(|a| a.id.as_str() == session && !a.archived)
        .with_context(|| format!("no session {session:?}"))?;
    let members = t.members(group);
    let in_scope = t.project_of(agent).is_some_and(|p| members.iter().any(|m| m.id == p.as_str()));
    if !in_scope {
        bail!("“{}” isn't in one of this {}'s projects", agent.name, group.noun());
    }
    if agent.role == AgentRole::Orchestrator {
        bail!("“{}” is an orchestrator, not a worker", agent.name);
    }
    let all = read_all();
    if let Some(led) = led_from(&all, agent.id.as_str()) {
        bail!("“{}” leads the task “{}”: it isn't a worker", agent.name, led.name);
    }
    let before = all
        .into_iter()
        .find(|g| g.id != group.id && workers(&g.id).iter().any(|w| w == agent.id.as_str()));
    track(&group.id, agent.id.as_str())?;
    match before {
        Some(g) => println!("now coordinating “{}”, which the {} “{}” coordinated until now", agent.name, g.noun(), g.name),
        None => println!("now coordinating “{}”", agent.name),
    }
    Ok(())
}

/// `nebula-remote group release`.
pub async fn release_cli(group: &Group, session: &str) -> Result<()> {
    if let Some(w) = remote_workers(&group.id).into_iter().find(|w| w.session == session) {
        remote::release(&Peers::load(), &group.id, &w).await?;
        println!("stopped tracking {session}, and its machine keeps it as an ordinary session");
        return Ok(());
    }
    if release(&group.id, session)? {
        println!("stopped tracking {session}");
    } else {
        println!("{session} wasn't one of this {}'s workers", group.noun());
    }
    Ok(())
}

// -- task orchestrators, from the CLI --

/// What `nebula-remote task new` starts.
pub struct NewTask<'a> {
    pub name: &'a str,
    /// Names or ids; none for any project.
    pub projects: &'a [String],
    pub color: Option<&'a str>,
    pub brief: &'a str,
    /// The session running this leads it: no orchestrator is started.
    pub lead: bool,
}

/// The session running this, if it may lead a task.
fn calling_leader(t: &Tree, groups: &[Group]) -> Result<AgentId> {
    let id = nebula_core::env::non_empty(nebula_core::env::AGENT_ID)
        .context("--lead makes the session that runs this the leader: run it from a nebula session")?;
    let agent = t.agents.iter().find(|a| a.id.as_str() == id).with_context(|| format!("nebula has no session {id:?}"))?;
    let project = t.project_of(agent).and_then(|p| t.projects.iter().find(|x| x.id == *p)).context("this session is in no project")?;
    may_lead(groups, agent, &project.repo_path)?;
    Ok(agent.id.clone())
}

/// `nebula-remote task new`: a task orchestrator, started on its brief, or
/// (`--lead`) the calling session as the task's leader, told how to lead.
/// The server picks its file up on its own.
pub async fn new_task_cli(how: NewTask<'_>) -> Result<()> {
    let t = tree().await?;
    let mut scope = Vec::new();
    let mut elsewhere = Vec::new();
    for raw in how.projects {
        let here = t
            .projects
            .iter()
            .find(|p| p.id.as_str() == raw)
            .or_else(|| t.projects.iter().find(|p| p.name.eq_ignore_ascii_case(raw.trim())));
        if here.is_none() && raw.contains('@') {
            elsewhere.push(remote::find(&Peers::load(), raw).await?);
            continue;
        }
        let p = here.with_context(|| format!("no project {raw:?} (see `nebula orchestrator list`)"))?;
        if orchestrator_folder(p, &t.worktrees, &t.agents) {
            bail!("“{}” is an orchestrator's folder, not a project to work in", p.name);
        }
        scope.push(p.id.to_string());
    }
    let all = read_all();
    let leader = if how.lead { Some(calling_leader(&t, &all)?) } else { None };
    let taken: HashSet<String> = all.into_iter().filter_map(|g| g.color).collect();
    let brief = how.brief.trim();
    if brief.is_empty() && leader.is_none() {
        bail!("say what the task is: it's the new orchestrator's first prompt");
    }
    let mut task = new_task(how.name, scope, elsewhere, how.color, Some(brief), &taken, leader.as_ref().map(AgentId::as_str))?;
    let members = t.members(&task);
    if leader.is_some() {
        println!("this session leads the task “{}” ({}) now, color {}", task.name, task.id, task.color.as_deref().map(colors::describe).unwrap_or_default());
        print_scope(&task, &members);
        println!("news of its workers is typed here between your turns, as {GROUP_TAG} messages\n");
        print!("{}", rules(&task));
        return Ok(());
    }
    let agent = match start(&task, &members).await {
        Ok(agent) => agent,
        Err(e) => {
            // Its file stays: the map offers to start it again.
            return Err(e.context(format!("made the task {} but couldn't start its orchestrator", task.id)));
        }
    };
    task.orchestrator = Some(agent.to_string());
    save_task(&task)?;
    let color = task.color.as_deref().map(colors::describe).unwrap_or_default();
    println!("started the task orchestrator “{}” ({}), session {agent}, color {color}", task.name, task.id);
    print_scope(&task, &members);
    println!("talk to it with `nebula orchestrator send {agent} \"...\"`; if Claude asks it to trust its folder, the user answers that in nebula");
    Ok(())
}

fn print_scope(task: &Group, members: &[Member]) {
    match task.scope() {
        None => println!("it may work in any project"),
        Some(_) => {
            let machines = Peers::load().names();
            let there = task.remote.iter().map(|r| remote::project_handle(r, &machines));
            println!("it keeps to {}", members.iter().map(|m| m.name.clone()).chain(there).collect::<Vec<_>>().join(", "));
        }
    }
}

#[derive(Serialize)]
struct TaskView {
    id: String,
    name: String,
    color: Option<String>,
    /// Its projects' names, another machine's as `name@machine`; empty for any.
    projects: Vec<String>,
    /// Its workers on linked machines, by session (`task show` asks how they are).
    remote_workers: Vec<String>,
    orchestrator: Option<String>,
    status: Option<&'static str>,
    /// `orchestrator` is an ordinary session that leads it.
    lead: bool,
    workers: Vec<WorkerView>,
}

/// `nebula-remote task list`: every task orchestrator, with its workers.
pub async fn list_tasks_cli(json: bool) -> Result<()> {
    let t = tree().await?;
    let machines = Peers::load().names();
    let views: Vec<TaskView> = read_tasks()
        .into_iter()
        .map(|task| {
            let orchestrator = task
                .orchestrator
                .as_deref()
                .and_then(|id| t.agents.iter().find(|a| a.id.as_str() == id && !a.archived));
            TaskView {
                projects: task
                    .projects
                    .iter()
                    .filter_map(|id| t.projects.iter().find(|p| p.id.as_str() == id))
                    .map(|p| p.name.clone())
                    .chain(task.remote.iter().map(|r| remote::project_handle(r, &machines)))
                    .collect(),
                remote_workers: remote_workers(&task.id).into_iter().map(|w| w.session).collect(),
                orchestrator: orchestrator.map(|a| a.id.to_string()),
                status: orchestrator.map(|a| a.status.as_str()),
                lead: task.lead,
                workers: t.worker_views(&task.id),
                id: task.id,
                name: task.name,
                color: task.color,
            }
        })
        .collect();
    if json {
        println!("{}", serde_json::to_string_pretty(&views)?);
        return Ok(());
    }
    if views.is_empty() {
        println!("no task orchestrators: start one with `nebula-remote task new --name <name> <task>`");
    }
    for v in &views {
        let scope = if v.projects.is_empty() { "any project".to_string() } else { v.projects.join(", ") };
        let color = v.color.as_deref().map(colors::describe).unwrap_or_default();
        let who = match (&v.orchestrator, v.status) {
            (Some(id), Some(status)) if v.lead => format!("led by session {id} {status}"),
            (Some(id), Some(status)) => format!("orchestrator {id} {status}"),
            _ => "no orchestrator running".to_string(),
        };
        println!("{}  “{}”  {color}  {scope}  {who}", v.id, v.name);
        for w in &v.workers {
            let place = w.branch.as_ref().map_or_else(|| w.project.clone(), |b| format!("{} · {b}", w.project));
            println!("    {}  {}  “{}”  {place}", w.id, w.status, w.name);
        }
        for w in &v.remote_workers {
            println!("    {w}  on another machine (`nebula-remote task show --task {}`)", v.id);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(id: &str, projects: &[&str]) -> Group {
        Group {
            id: id.into(),
            kind: Kind::Group,
            name: id.to_uppercase(),
            projects: projects.iter().map(|p| p.to_string()).collect(),
            orchestrator: None,
            created_at: 0,
            color: None,
            brief: None,
            remote: Vec::new(),
            lead: false,
        }
    }

    fn task(id: &str, projects: &[&str]) -> Group {
        Group { kind: Kind::Task, color: Some("#12a594".into()), brief: Some("Fix the\nlogin".into()), ..group(id, projects) }
    }

    #[test]
    fn tasks_share_projects_and_may_have_none() {
        let groups = [group("a", &["p1", "p2"]), task("t1", &["p1"])];
        // A group can't take a task's project... any more than another group's.
        assert!(members(&groups, None, vec!["p2".into()]).is_err());
        assert_eq!(members(&groups, None, vec!["p1x".into()]).unwrap(), ["p1x"]);
        // A task takes a group's project, or none at all.
        assert_eq!(members(&groups, Some("t1"), vec!["p2".into(), "p2".into()]).unwrap(), ["p2"]);
        assert!(members(&groups, Some("t1"), vec![]).unwrap().is_empty());
        assert!(task("t1", &[]).scope().is_none());
        assert_eq!(task("t1", &["p1"]).scope().unwrap().len(), 1);
    }

    #[test]
    fn task_md_says_where_it_may_work() {
        let m = Member { id: "p1".into(), name: "api".into(), path: "/home/u/api".into(), branch: "main".into() };
        let any = task_md(&task("t1", &[]), std::slice::from_ref(&m), &[], None);
        assert!(any.contains("may work in any project"), "{any}");
        assert!(any.contains("teal (#12a594)"), "{any}");
        assert!(any.contains("> Fix the\n> login"), "{any}");
        let kept = task_md(&task("t1", &["p1"]), std::slice::from_ref(&m), &[], None);
        assert!(kept.contains("Keep to these projects"), "{kept}");
        // Picked on another machine alone: not any project here.
        let there = Group { remote: vec![Remote { machine: "m1".into(), project: "p9".into(), name: "a`p|i".into() }], ..task("t1", &[]) };
        assert!(there.scope().is_some_and(|s| s.is_empty()) && !there.any_project());
        let md = task_md(&there, &[], &[("m1".into(), "Mac Mini".into())], None);
        assert!(md.contains("Keep to these projects") && md.contains("| a p i | Mac Mini | `a p i@mac-mini` |"), "{md}");
        assert!(kept.contains("| api | `p1` | `/home/u/api` | `main` |"), "{kept}");
        assert_eq!(project_name(&task("t1", &[])), "T1 (task)");
    }

    fn agent(id: &str, role: &str, archived: bool) -> Agent {
        serde_json::from_value(serde_json::json!({
            "id": id, "worktree_id": "w1", "name": id, "status": "finished", "archived": archived,
            "status_changed_at": 1, "session_id": null, "role": role, "sort_order": 0, "alive": false,
        }))
        .unwrap()
    }

    fn led(id: &str, by: &str) -> Group {
        Group { orchestrator: Some(by.into()), lead: true, ..task(id, &[]) }
    }

    #[test]
    fn a_leader_gets_the_rules_without_the_orchestrators_own() {
        let orchestrator = guidance(TASK_MD, false);
        let leader = guidance(TASK_MD, true);
        for text in [&orchestrator, &leader] {
            assert!(!text.contains("<!--"), "{text}");
            for shared in ["nebula-remote task spawn --project", "## How to run the task", "## Work on another machine", "## Rules"] {
                assert!(text.contains(shared), "{shared}");
            }
            assert_eq!(text.matches("```").count(), 2);
        }
        assert!(orchestrator.starts_with("# Task orchestrator\n") && orchestrator.contains("\n@task.md\n"));
        assert!(orchestrator.contains("You don't write code") && orchestrator.contains("nebula orchestrator review") && orchestrator.contains("## Voice"));
        assert!(leader.starts_with("# Leading a task\n"));
        // Nothing it can't do, and no file it doesn't have.
        for not in ["write code", "nebula orchestrator send", "nebula orchestrator list", "`review`", "task.md", "[voice]"] {
            assert!(!leader.contains(not), "{not}");
        }
        let rules = rules(&led("t1", "A1"));
        assert!(rules.contains("## The task: T1\n\n> Fix the\n> login\n"), "{rules}");
    }

    #[test]
    fn a_led_task_has_its_session_or_nobody() {
        let (boss, other, gone) = (agent("A1", "worker", false), agent("O1", "orchestrator", false), agent("A1", "worker", true));
        let find = |g: &Group, agents: &[&Agent]| find_orchestrator(g, &[], &[], agents).map(|a| a.id.to_string());
        assert_eq!(find(&led("t1", "A1"), &[&other, &boss]).as_deref(), Some("A1"));
        assert_eq!(find(&led("t1", "A1"), &[&other, &gone]), None);
        // Only a task marked so: any other needs a real orchestrator.
        assert_eq!(find(&Group { lead: false, ..led("t1", "A1") }, &[&boss]), None);
        // Kept in its file, and left out of every other task's.
        let json = serde_json::to_string(&led("t1", "A1")).unwrap();
        assert!(serde_json::from_str::<Group>(&json).unwrap().lead);
        assert!(!serde_json::to_string(&task("t1", &[])).unwrap().contains("lead"));
    }

    #[test]
    fn only_a_free_ordinary_session_may_lead() {
        let app = Path::new("/home/u/app");
        let tasks = [led("t1", "A1")];
        assert!(may_lead(&tasks, &agent("A2", "worker", false), app).is_ok());
        assert!(may_lead(&tasks, &agent("A1", "worker", false), app).is_err());
        assert!(may_lead(&[], &agent("A2", "worker", true), app).is_err());
        assert!(may_lead(&[], &agent("O1", "orchestrator", false), app).is_err());
        assert!(may_lead(&[], &agent("A2", "worker", false), &folder("t9")).is_err());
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
            machine: None,
        };
        let there = note_message(&[Note { machine: Some("Mac".into()), ..note("C3", true, None) }]);
        assert!(there.contains("`nebula-remote task read` for one") && there.ends_with("(api on Mac, branch orders, session C3) is waiting on the user."), "{there}");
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
