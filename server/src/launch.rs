//! Starting work: which harnesses a new session can run (nebula's own
//! registry and settings), the agent presets, repos that could become
//! projects, and the requests that create projects, worktrees and sessions.

use crate::daemon::rpc_for;
use crate::screen::Conflict;
use anyhow::{bail, Context, Result};
use nebula_core::harness::{self, CustomHarness, HarnessOverride};
use nebula_core::{
    paths, settings, AgentKind, AgentRole, ClientRequest, EntityId, ProjectId, ServerEvent,
    WorktreeCheck, WorktreeId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A worktree is cut after fetching origin and running the project's
/// worktree hook, each bounded by nebula at 30 s.
pub(crate) const WORKTREE_TIMEOUT: Duration = Duration::from_secs(90);
pub(crate) const SPAWN_TIMEOUT: Duration = Duration::from_secs(30);
/// A composed first prompt crosses argv twice; nebula caps it here too.
pub(crate) const MAX_PROMPT_BYTES: usize = 16 * 1024;

/// The parts of nebula's settings a launch needs.
#[derive(Default, Deserialize)]
struct Settings {
    #[serde(default)]
    harnesses: BTreeMap<String, HarnessOverride>,
    #[serde(default)]
    custom_harnesses: Vec<CustomHarness>,
    #[serde(default)]
    quick_prompt_kind: Option<String>,
    #[serde(default)]
    worktree_base_branch: String,
    /// `<harness>_model`, `<harness>_effort`, `<harness>_enabled`.
    #[serde(flatten)]
    rest: BTreeMap<String, Value>,
}

impl Settings {
    fn load() -> Self {
        settings::load(&paths::config_path(), &paths::config_local_path()).value
    }

    /// A per-harness choice, None when it is nebula's "default".
    fn choice(&self, harness: &str, key: &str) -> Option<String> {
        self.rest
            .get(&format!("{harness}_{key}"))
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty() && *v != harness::DEFAULT_CHOICE)
            .map(str::to_string)
    }
}

#[derive(Serialize)]
pub struct Options {
    harnesses: Vec<HarnessView>,
    default_harness: String,
    presets: Vec<PresetView>,
    /// The `worktree_base_branch` setting new worktrees start from, if set.
    base_branch: Option<String>,
}

#[derive(Serialize)]
struct HarnessView {
    id: String,
    label: String,
    models: Vec<String>,
    default_model: Option<String>,
    efforts: Vec<String>,
    default_effort: Option<String>,
}

/// An agent preset from nebula's `agent_presets.json`.
#[derive(Deserialize)]
struct Preset {
    name: String,
    #[serde(default)]
    kind: AgentKind,
    #[serde(default)]
    custom_harness: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    prefix: String,
    #[serde(default)]
    postfix: String,
    #[serde(default)]
    skip_task: bool,
}

impl Preset {
    fn harness(&self) -> String {
        match self.kind {
            AgentKind::Custom => self.custom_harness.clone().unwrap_or_default(),
            kind => kind.as_str().to_string(),
        }
    }
}

#[derive(Serialize)]
struct PresetView {
    name: String,
    harness: String,
    model: Option<String>,
    effort: Option<String>,
    /// The preset carries its own task; the prompt may stay empty.
    skip_task: bool,
}

fn presets() -> Vec<Preset> {
    settings::read_list(&paths::data_dir().join("agent_presets.json")).0
}

pub fn options() -> Options {
    let settings = Settings::load();
    let registry = harness::registry(&settings.harnesses, &settings.custom_harnesses);
    let harnesses: Vec<HarnessView> = harness::usable(&registry)
        .into_iter()
        .filter(|h| settings.rest.get(&format!("{}_enabled", h.id)) != Some(&Value::Bool(false)))
        .map(|h| HarnessView {
            id: h.id.clone(),
            label: h.display_label().to_string(),
            models: h.model.models.iter().map(|m| m.id.clone()).collect(),
            default_model: settings.choice(&h.id, "model"),
            efforts: if h.effort.offered { h.effort.efforts.clone() } else { Vec::new() },
            default_effort: settings.choice(&h.id, "effort"),
        })
        .collect();
    let default_harness = settings
        .quick_prompt_kind
        .clone()
        .filter(|k| harnesses.iter().any(|h| &h.id == k))
        .or_else(|| harnesses.first().map(|h| h.id.clone()))
        .unwrap_or_else(|| "claude".into());
    let presets = presets()
        .into_iter()
        .map(|p| PresetView {
            harness: p.harness(),
            name: p.name,
            model: p.model,
            effort: p.effort,
            skip_task: p.skip_task,
        })
        .collect();
    let base = settings.worktree_base_branch.trim();
    Options {
        harnesses,
        default_harness,
        presets,
        base_branch: (!base.is_empty()).then(|| base.to_string()),
    }
}

/// The harness, model and effort a session gets when nothing is picked:
/// the quick-prompt harness and its settings, as the TUI's own default.
pub fn default_harness() -> (AgentKind, Option<String>, Option<String>, Option<String>) {
    let settings = Settings::load();
    let id = options().default_harness;
    let (kind, custom) = match AgentKind::parse(&id) {
        Some(kind) => (kind, None),
        None => (AgentKind::Custom, Some(id.clone())),
    };
    (kind, custom, settings.choice(&id, "model"), settings.choice(&id, "effort"))
}

/// The effort levels nebula offers for a harness; none when it takes none.
pub fn efforts(harness: &str) -> Vec<String> {
    let settings = Settings::load();
    harness::registry(&settings.harnesses, &settings.custom_harnesses)
        .into_iter()
        .find(|h| h.id == harness && h.effort.offered)
        .map(|h| h.effort.efforts)
        .unwrap_or_default()
}

/// nebula's worktree base branch setting, if set.
pub fn base_branch() -> Option<String> {
    let base = Settings::load().worktree_base_branch;
    let base = base.trim();
    (!base.is_empty()).then(|| base.to_string())
}

/// Where a new session runs.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Place {
    Worktree { id: String },
    NewWorktree { branch: String, base: Option<String> },
}

#[derive(Deserialize)]
pub struct NewSession {
    pub project_id: String,
    pub place: Place,
    pub harness: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub name: String,
    pub preset: Option<String>,
}

#[derive(Serialize)]
pub struct Started {
    pub agent_id: String,
    pub worktree_id: String,
}

/// The harness a launch runs (`custom_harness` set for a custom one), and
/// its first prompt with the preset's prefix and postfix around the task.
fn prepare(harness_id: &str, task: &str, preset: Option<&str>) -> Result<(AgentKind, Option<String>, Option<String>)> {
    let settings = Settings::load();
    let registry = harness::registry(&settings.harnesses, &settings.custom_harnesses);
    let (kind, custom_harness) = match AgentKind::parse(harness_id) {
        Some(kind) => (kind, None),
        None => (AgentKind::Custom, Some(harness_id.to_string())),
    };
    harness::resolve(&registry, kind, custom_harness.as_deref()).map_err(|e| Conflict(e))?;

    let mut prompt = task.trim().to_string();
    if let Some(name) = preset {
        let preset = presets()
            .into_iter()
            .find(|p| p.name == name)
            .ok_or_else(|| Conflict(format!("no preset named {name:?}")))?;
        if prompt.is_empty() && !preset.skip_task {
            return Err(Conflict(format!("the {name:?} preset needs a task")).into());
        }
        prompt = [preset.prefix.trim(), prompt.as_str(), preset.postfix.trim()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
    }
    if prompt.len() > MAX_PROMPT_BYTES {
        return Err(Conflict("the prompt is over 16 KB".into()).into());
    }
    Ok((kind, custom_harness, (!prompt.is_empty()).then_some(prompt)))
}

/// The name asked for, or else the first free `agent-N` and leave to the
/// agent to title itself (`auto_title`).
fn session_name(asked: &str, taken: &[String]) -> (String, bool) {
    let asked = asked.trim();
    if asked.is_empty() {
        let free = (1..).map(|n| format!("agent-{n}")).find(|n| !taken.contains(n)).unwrap();
        (free, true)
    } else {
        (asked.chars().take(60).collect(), false)
    }
}

fn chosen(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.trim().is_empty())
}

/// Starts a session, cutting its worktree first when asked to. `taken` are
/// the session names already in use, for the default `agent-N` name that
/// lets the agent title itself. With `issue_url` it is nebula's ISSUE
/// SESSION for that GitHub issue.
pub async fn start(request: NewSession, issue_url: Option<String>, taken: impl Fn(&WorktreeId) -> Vec<String>) -> Result<Started> {
    let (kind, custom_harness, starting_prompt) = prepare(&request.harness, &request.prompt, request.preset.as_deref())?;
    let worktree = match request.place {
        Place::Worktree { id } => WorktreeId::from(id),
        Place::NewWorktree { branch, base } => {
            create_worktree(&ProjectId::from(request.project_id), &branch, base.as_deref()).await?
        }
    };
    let (name, auto_title) = session_name(&request.name, &taken(&worktree));
    let req = ClientRequest::CreateAgent {
        req_id: 1,
        worktree: worktree.clone(),
        name,
        kind,
        custom_harness,
        model: chosen(request.model),
        effort: chosen(request.effort),
        auto_title,
        cloud_prompt: None,
        starting_prompt,
        issue_url,
        role: AgentRole::Worker,
    };
    let agent = match created(req, SPAWN_TIMEOUT).await? {
        EntityId::Agent(id) => id,
        other => bail!("nebula created {other:?}, not a session"),
    };
    Ok(Started { agent_id: agent.to_string(), worktree_id: worktree.to_string() })
}

/// Starts a session in a worktree that's already there, on nebula's
/// default harness, with `prompt` as its first message; it titles itself.
/// Answers its id.
pub async fn start_in(worktree: WorktreeId, prompt: &str, taken: &[String]) -> Result<String> {
    if prompt.len() > MAX_PROMPT_BYTES {
        return Err(Conflict("the prompt is over 16 KB".into()).into());
    }
    let (kind, custom_harness, model, effort) = default_harness();
    let (name, auto_title) = session_name("", taken);
    let req = ClientRequest::CreateAgent {
        req_id: 1,
        worktree,
        name,
        kind,
        custom_harness,
        model,
        effort,
        auto_title,
        cloud_prompt: None,
        starting_prompt: Some(prompt.to_string()),
        issue_url: None,
        role: AgentRole::Worker,
    };
    match created(req, SPAWN_TIMEOUT).await? {
        EntityId::Agent(id) => Ok(id.to_string()),
        other => bail!("nebula created {other:?}, not a session"),
    }
}

/// A session on a pull request: how to run it, and its first prompt.
#[derive(Deserialize)]
pub struct PrSession {
    pub harness: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub name: String,
    pub preset: Option<String>,
    /// The pull request's address as the page found it, when the session
    /// is sent to another machine's checkout of the repo: its `#number`
    /// must be the same pull request there.
    #[serde(default)]
    pub expect_url: Option<String>,
}

/// Starts a PR SESSION, as nebula's OPEN PRS group does: nebula finds the
/// project's worktree on `head`, or cuts one (fetching the branch from
/// origin, or a fork's from the pull request's ref), and keeps the agent
/// to that pull request on every spawn. `taken` are the session names in
/// that worktree, if it exists yet. Answers the new session's id.
pub async fn start_pr(project: ProjectId, url: String, head: String, request: PrSession, taken: &[String]) -> Result<String> {
    let (kind, custom_harness, starting_prompt) = prepare(&request.harness, &request.prompt, request.preset.as_deref())?;
    let (name, auto_title) = session_name(&request.name, taken);
    let req = ClientRequest::CreatePrAgent {
        req_id: 1,
        project,
        name,
        kind,
        custom_harness,
        model: chosen(request.model),
        effort: chosen(request.effort),
        auto_title,
        pr_url: url,
        head,
        starting_prompt,
    };
    // A new worktree is fetched and its hook run before the Ack.
    match created(req, WORKTREE_TIMEOUT).await? {
        EntityId::Agent(id) => Ok(id.to_string()),
        other => bail!("nebula created {other:?}, not a session"),
    }
}

pub async fn create_worktree(project: &ProjectId, branch: &str, base: Option<&str>) -> Result<WorktreeId> {
    // `nebula worktree` joins words with hyphens; do the same for a branch
    // typed on a phone keyboard.
    let branch = branch.split_whitespace().collect::<Vec<_>>().join("-");
    if branch.is_empty() {
        return Err(Conflict("name the new branch".into()).into());
    }
    let req = ClientRequest::CreateWorktree {
        req_id: 1,
        project: project.clone(),
        branch,
        base: base.map(str::trim).filter(|b| !b.is_empty()).map(str::to_string),
    };
    match created(req, WORKTREE_TIMEOUT).await? {
        EntityId::Worktree(id) => Ok(id),
        other => bail!("nebula created {other:?}, not a worktree"),
    }
}

/// An entity request, answered by an `Ack` naming what it created. nebula's
/// refusals (a branch that exists, a repo already added) come back as
/// conflicts the phone can show.
pub(crate) async fn created(req: ClientRequest, timeout: Duration) -> Result<EntityId> {
    let ack = rpc_for(req, Some(1), timeout, |event| match event {
        ServerEvent::Ack { req_id: 1, created } => Some(created),
        _ => None,
    })
    .await;
    match ack {
        Ok(Some(entity)) => Ok(entity),
        Ok(None) => bail!("nebula did not say what it created"),
        Err(e) if e.to_string().starts_with("nebula: ") => Err(Conflict(e.to_string()["nebula: ".len()..].into()).into()),
        Err(e) => Err(e),
    }
}

/// Git checkouts in `dir` that aren't projects yet. A worktree checkout
/// (`.git` is a file) belongs to its repo's project and is left out.
pub fn candidates(dir: &Path, known: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<(String, PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join(".git").is_dir() && !known.contains(p))
        .map(|p| (p.file_name().unwrap_or_default().to_string_lossy().into_owned(), p))
        .collect();
    out.sort_by_key(|(name, _)| name.to_lowercase());
    out
}

/// Registers a checkout as a project, or — with `create` — makes a new
/// empty one (nebula creates the folder and `git init`s it).
pub async fn add_project(path: PathBuf, create: bool) -> Result<ProjectId> {
    let req = ClientRequest::AddProject { req_id: 1, path, name: None, create_missing: create };
    match created(req, SPAWN_TIMEOUT).await? {
        EntityId::Project(id) => Ok(id),
        other => bail!("nebula created {other:?}, not a project"),
    }
}

/// A folder name for a new project: no paths, no dotfiles.
pub fn project_dir(base: &Path, name: &str) -> Result<PathBuf> {
    let name = name.trim();
    let ok = !name.is_empty()
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !ok {
        return Err(Conflict("use letters, numbers, - _ or . for the folder name".into()).into());
    }
    let path = base.join(name);
    if path.exists() {
        return Err(Conflict(format!("{} already exists", path.display())).into());
    }
    Ok(path)
}

pub async fn check_worktree(id: &WorktreeId) -> Result<WorktreeCheck> {
    let req = ClientRequest::CheckWorktree { req_id: 1, id: id.clone() };
    rpc_for(req, Some(1), Duration::from_secs(30), |event| match event {
        ServerEvent::WorktreeChecked { req_id: 1, check, .. } => Some(check),
        _ => None,
    })
    .await
    .context("checking the worktree")
}

pub async fn delete_worktree(id: &WorktreeId, force: bool) -> Result<()> {
    let req = ClientRequest::DeleteWorktree { req_id: 1, id: id.clone(), force };
    rpc_for(req, Some(1), WORKTREE_TIMEOUT, |event| match event {
        ServerEvent::Ack { req_id: 1, .. } => Some(()),
        _ => None,
    })
    .await
    .map_err(|e| match e.to_string().strip_prefix("nebula: ") {
        Some(message) => Conflict(message.to_string()).into(),
        None => e,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nebula-remote-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn candidates_are_unregistered_repo_roots() {
        let dir = scratch("candidates");
        for repo in ["beta", "Alpha", "known"] {
            std::fs::create_dir_all(dir.join(repo).join(".git")).unwrap();
        }
        // A worktree checkout's `.git` is a file; a plain folder has none.
        std::fs::create_dir_all(dir.join("feature")).unwrap();
        std::fs::write(dir.join("feature/.git"), "gitdir: ../known/.git/worktrees/feature").unwrap();
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        let found: Vec<String> = candidates(&dir, &[dir.join("known")]).into_iter().map(|(n, _)| n).collect();
        assert_eq!(found, ["Alpha", "beta"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn new_project_names_stay_inside_the_folder() {
        let dir = scratch("names");
        assert_eq!(project_dir(&dir, " my-game_2 ").unwrap(), dir.join("my-game_2"));
        for bad in ["", "../escape", "a/b", ".hidden", "with space"] {
            assert!(project_dir(&dir, bad).is_err(), "{bad:?} was accepted");
        }
        std::fs::create_dir_all(dir.join("taken")).unwrap();
        assert!(project_dir(&dir, "taken").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unnamed_sessions_take_the_first_free_number() {
        let taken = ["agent-1".to_string(), "agent-3".to_string()];
        assert_eq!(session_name("  ", &taken), ("agent-2".to_string(), true));
        assert_eq!(session_name("", &[]), ("agent-1".to_string(), true));
        assert_eq!(session_name(" review ", &taken), ("review".to_string(), false));
    }

    #[test]
    fn settings_choices_skip_nebulas_default() {
        let settings: Settings = serde_json::from_str(
            r#"{ "claude_model": "opus", "claude_effort": "default", "codex_model": "", "worktree_base_branch": "" }"#,
        )
        .unwrap();
        assert_eq!(settings.choice("claude", "model").as_deref(), Some("opus"));
        assert_eq!(settings.choice("claude", "effort"), None);
        assert_eq!(settings.choice("codex", "model"), None);
    }
}
