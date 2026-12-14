//! The live tree: one subscription to the daemon, kept current from its
//! snapshot and deltas, published to the web app, and watched for the
//! status changes that become phone notifications.

use crate::auth::Auth;
use crate::daemon::Connection;
use crate::notify::{worth_notifying, Notifier, Payload};
use crate::prefs::{Prefs, PrefsStore};
use crate::presence::{Desk, Presence};
use crate::screen::{self, Dialog};
use crate::transcript::Transcripts;
use crate::voice::Speaker;
use nebula_core::{
    Agent, AgentId, AgentRole, AgentStatus, ClientRequest, Entity, EntityId, Project, ProjectId,
    ServerEvent, Worktree, WorktreeId,
};
use parking_lot::{Mutex, RwLock};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

/// How long a status must hold before it is worth a buzz: a permission
/// dialog answered at the desk within this long never reaches the phone.
const SETTLE: Duration = Duration::from_secs(3);
/// How long a launch dialog nebula can't see must stay up before it's news.
const LAUNCH_DIALOG_SETTLE: Duration = Duration::from_secs(8);
/// How long a launch is watched for one, if the prompt box never shows.
const LAUNCH_WATCH: Duration = Duration::from_secs(120);
/// How often held notifications are checked against your being at the PC.
const HELD_CHECK: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Tree {
    connected: bool,
    projects: HashMap<ProjectId, Project>,
    worktrees: HashMap<WorktreeId, Worktree>,
    agents: HashMap<AgentId, Agent>,
    /// Status as last announced by `StatusChanged` — the only source the
    /// notifier trusts, since an agent upsert can carry a status first.
    announced: HashMap<AgentId, AgentStatus>,
    /// Sessions stopped at a dialog nebula doesn't report (no hook fires
    /// for it), such as Claude asking to trust a new folder.
    blocked: HashSet<AgentId>,
}

impl Tree {
    /// Drops a worktree and the sessions that lived in it.
    fn remove_worktree(&mut self, id: &WorktreeId) {
        self.worktrees.remove(id);
        let gone: Vec<AgentId> =
            self.agents.values().filter(|a| &a.worktree_id == id).map(|a| a.id.clone()).collect();
        for agent in gone {
            self.agents.remove(&agent);
            self.announced.remove(&agent);
            self.blocked.remove(&agent);
        }
    }
}

/// A notification held while you were at the PC.
struct Held {
    waiting: bool,
    headline: Option<String>,
}

enum Gate {
    Send,
    Hold,
    Muted,
}

pub struct Hub {
    tree: RwLock<Tree>,
    version: watch::Sender<u64>,
    notifier: Arc<Notifier>,
    auth: Arc<Auth>,
    pub transcripts: Arc<Transcripts>,
    prefs: PrefsStore,
    presence: Arc<Presence>,
    held: Mutex<HashMap<AgentId, Held>>,
    speaker: Arc<Speaker>,
    /// The orchestrator answer read aloud last, so it's never read twice.
    last_reply: Mutex<Option<String>>,
}

impl Hub {
    pub fn new(
        notifier: Arc<Notifier>,
        auth: Arc<Auth>,
        transcripts: Arc<Transcripts>,
        presence: Arc<Presence>,
        speaker: Arc<Speaker>,
    ) -> Arc<Self> {
        Arc::new(Self {
            tree: RwLock::new(Tree::default()),
            version: watch::channel(0).0,
            notifier,
            auth,
            transcripts,
            prefs: PrefsStore::load(),
            presence,
            held: Mutex::new(HashMap::new()),
            speaker,
            last_reply: Mutex::new(None),
        })
    }

    pub fn prefs(&self) -> Prefs {
        self.prefs.get()
    }

    pub fn set_prefs(&self, prefs: Prefs) -> anyhow::Result<()> {
        self.prefs.set(prefs)?;
        self.bump();
        Ok(())
    }

    /// Whether you're at the PC, as the notifier sees it.
    pub async fn desk(&self) -> Desk {
        self.presence.desk(self.prefs.get().away_after()).await
    }

    /// Ticks whenever the tree changes.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.version.subscribe()
    }

    fn bump(&self) {
        self.version.send_modify(|v| *v += 1);
    }

    /// Stays subscribed for the life of the process, reconnecting after a
    /// daemon restart (`nebula reload` and `upgrade` drop every client).
    pub async fn run(self: Arc<Self>) {
        let mut backoff = Duration::from_millis(500);
        loop {
            match self.subscribe(&mut backoff).await {
                Ok(()) => {}
                Err(e) => tracing::warn!(error = %e, "nebula daemon connection lost"),
            }
            self.tree.write().connected = false;
            self.bump();
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(10));
        }
    }

    async fn subscribe(self: &Arc<Self>, backoff: &mut Duration) -> anyhow::Result<()> {
        let mut conn = Connection::connect().await?;
        conn.send(&ClientRequest::Subscribe).await?;
        tracing::info!(pid = conn.daemon_pid, protocol = conn.daemon_protocol, "subscribed to nebula daemon");
        *backoff = Duration::from_millis(500);
        loop {
            let event = conn.recv().await?;
            self.apply(event);
        }
    }

    fn apply(self: &Arc<Self>, event: ServerEvent) {
        let mut tree = self.tree.write();
        match event {
            ServerEvent::Snapshot {
                projects,
                worktrees,
                agents,
                ..
            } => {
                tree.connected = true;
                tree.projects = projects.into_iter().map(|p| (p.id.clone(), p)).collect();
                tree.worktrees = worktrees.into_iter().map(|w| (w.id.clone(), w)).collect();
                tree.announced = agents.iter().map(|a| (a.id.clone(), a.status)).collect();
                tree.agents = agents.into_iter().map(|a| (a.id.clone(), a)).collect();
                tree.blocked.clear();
            }
            ServerEvent::EntityUpserted { entity } => match entity {
                Entity::Project(p) => {
                    tree.projects.insert(p.id.clone(), p);
                }
                Entity::Worktree(w) => {
                    tree.worktrees.insert(w.id.clone(), w);
                }
                Entity::Agent(a) => {
                    // A PTY just started: Claude may stop at a dialog of its
                    // own before any hook runs.
                    let launched = a.alive && !tree.agents.get(&a.id).is_some_and(|old| old.alive);
                    if !a.alive {
                        tree.blocked.remove(&a.id);
                    }
                    tree.announced.entry(a.id.clone()).or_insert(a.status);
                    if launched {
                        let hub = Arc::clone(self);
                        let id = a.id.clone();
                        tokio::spawn(async move { hub.watch_launch(id).await });
                    }
                    tree.agents.insert(a.id.clone(), a);
                }
                _ => return,
            },
            // The store deletes a removed row's children along with it, but
            // only the row itself is announced.
            ServerEvent::EntityRemoved { id } => match id {
                EntityId::Project(id) => {
                    tree.projects.remove(&id);
                    let gone: Vec<WorktreeId> =
                        tree.worktrees.values().filter(|w| w.project_id == id).map(|w| w.id.clone()).collect();
                    for worktree in gone {
                        tree.remove_worktree(&worktree);
                    }
                }
                EntityId::Worktree(id) => tree.remove_worktree(&id),
                EntityId::Agent(id) => {
                    tree.agents.remove(&id);
                    tree.announced.remove(&id);
                    tree.blocked.remove(&id);
                }
                _ => return,
            },
            ServerEvent::StatusChanged {
                agent,
                status,
                changed_at,
                unseen,
            } => {
                let from = tree.announced.insert(agent.clone(), status);
                tree.blocked.remove(&agent);
                if let Some(a) = tree.agents.get_mut(&agent) {
                    a.status = status;
                    a.status_changed_at = changed_at;
                    a.unseen = unseen;
                }
                if worth_notifying(from, status) {
                    let hub = Arc::clone(self);
                    tokio::spawn(async move { hub.notify_if_settled(agent, status).await });
                }
            }
            _ => return,
        }
        drop(tree);
        self.bump();
    }

    /// Watches a session that just started for a dialog Claude raises before
    /// any hook runs — trusting a new folder — which nebula still shows as
    /// running. One that stays up marks the session blocked and notifies;
    /// the watch ends at the prompt box, or when nebula sees the session
    /// waiting (it notifies that itself), stopped, or gone.
    async fn watch_launch(self: Arc<Self>, id: AgentId) {
        let started = tokio::time::Instant::now();
        let mut shown: Option<(Dialog, tokio::time::Instant)> = None;
        let mut notified = false;
        loop {
            let pause = if notified { Duration::from_secs(10) } else { Duration::from_secs(3) };
            tokio::time::sleep(pause).await;
            let watching = self.agent(&id).is_some_and(|a| a.alive && a.status != AgentStatus::NeedsFeedback);
            let read = if watching { screen::read(&id).await.ok().flatten() } else { None };
            let Some((lines, dialog)) = read else {
                self.set_blocked(&id, false);
                return;
            };
            match dialog {
                Some(dialog) => {
                    let since = match &shown {
                        Some((old, since)) if old.same_as(&dialog) => *since,
                        _ => tokio::time::Instant::now(),
                    };
                    if !notified && since.elapsed() >= LAUNCH_DIALOG_SETTLE {
                        notified = true;
                        self.set_blocked(&id, true);
                        self.notify(&id, true, Some(dialog.headline())).await;
                    }
                    shown = Some((dialog, since));
                }
                None => {
                    shown = None;
                    if notified {
                        notified = false;
                        self.set_blocked(&id, false);
                    }
                    if screen::prompt_box(&lines) || started.elapsed() > LAUNCH_WATCH {
                        return;
                    }
                }
            }
        }
    }

    fn set_blocked(&self, id: &AgentId, blocked: bool) {
        let changed = {
            let mut tree = self.tree.write();
            if blocked {
                tree.blocked.insert(id.clone())
            } else {
                tree.blocked.remove(id)
            }
        };
        if changed {
            self.bump();
        }
    }

    async fn notify_if_settled(self: Arc<Self>, id: AgentId, status: AgentStatus) {
        tokio::time::sleep(SETTLE).await;
        if self.tree.read().announced.get(&id) != Some(&status) {
            return;
        }
        let waiting = status == AgentStatus::NeedsFeedback;
        self.notify(&id, waiting, None).await;
    }

    /// Notifies about a session now, or holds it while you're at the PC (the
    /// desk shows it already), or drops it for a muted project.
    async fn notify(&self, id: &AgentId, waiting: bool, headline: Option<String>) {
        let gate = self.gate(id).await;
        if !matches!(gate, Gate::Muted) {
            self.speak(id, waiting).await;
        }
        match gate {
            Gate::Send => self.deliver(id, waiting, headline).await,
            Gate::Hold => {
                tracing::info!(agent = %id, waiting, "you're at the PC; holding the notification");
                self.held.lock().insert(id.clone(), Held { waiting, headline });
            }
            Gate::Muted => tracing::info!(agent = %id, "project is muted; not notifying"),
        }
    }

    /// Says it out loud as well, if you're at the PC to hear it: who needs
    /// you, or finished a turn you weren't watching. The orchestrator's
    /// finish is its answer to what you said, read out wherever you are.
    async fn speak(&self, id: &AgentId, waiting: bool) {
        let prefs = self.prefs.get();
        let Some(agent) = self.agent(id).filter(|a| !a.archived) else { return };
        let orchestrator = agent.role == AgentRole::Orchestrator;
        if orchestrator && !waiting {
            if prefs.speak_replies {
                self.speak_reply(&agent.id).await;
            }
            return;
        }
        // A finish on screen in nebula has been seen already: not news.
        if !prefs.speak_at_desk || (!waiting && !agent.unseen) {
            return;
        }
        if self.presence.desk(prefs.away_after()).await != Desk::Here {
            return;
        }
        let name = if orchestrator { "The orchestrator" } else { agent.name.as_str() };
        self.speaker.alert(name, waiting);
    }

    /// Reads out the orchestrator's answer, when what it answered was
    /// spoken, then marks it seen: you've heard it, so it's no news for the
    /// phone later.
    async fn speak_reply(&self, id: &AgentId) {
        // Fresh: a `/clear` moves the orchestrator to a new transcript.
        let Some(session_id) = self.fresh_session_id(id).await else { return };
        let transcripts = self.transcripts.clone();
        let reply = tokio::task::spawn_blocking(move || {
            transcripts.read(&session_id).and_then(|c| crate::orchestrator::spoken_reply(&c.items))
        })
        .await
        .ok()
        .flatten();
        let Some(reply) = reply else { return };
        {
            let mut last = self.last_reply.lock();
            if last.as_deref() == Some(reply.as_str()) {
                return;
            }
            *last = Some(reply.clone());
        }
        tracing::info!(agent = %id, "reading the orchestrator's answer aloud");
        self.speaker.reply(reply);
        let _ = crate::daemon::send_only(ClientRequest::MarkAgentSeen { id: id.clone() }).await;
    }

    async fn gate(&self, id: &AgentId) -> Gate {
        let prefs = self.prefs.get();
        let project = {
            let tree = self.tree.read();
            tree.agents
                .get(id)
                .and_then(|a| tree.worktrees.get(&a.worktree_id))
                .map(|w| w.project_id.to_string())
        };
        if project.is_some_and(|p| prefs.muted_projects.contains(&p)) {
            return Gate::Muted;
        }
        if prefs.quiet_at_desk && self.presence.desk(prefs.away_after()).await == Desk::Here {
            return Gate::Hold;
        }
        Gate::Send
    }

    /// Sends what was held while you were at the PC once you aren't, if it
    /// still stands: the session is still waiting, or its finish still
    /// unread. Whatever you dealt with at the desk is never sent.
    pub async fn release_held(self: Arc<Self>) {
        loop {
            tokio::time::sleep(HELD_CHECK).await;
            if self.held.lock().is_empty() {
                continue;
            }
            let prefs = self.prefs.get();
            if prefs.quiet_at_desk && self.presence.desk(prefs.away_after()).await == Desk::Here {
                continue;
            }
            let held: Vec<(AgentId, Held)> = self.held.lock().drain().collect();
            for (id, held) in held {
                if self.still_news(&id, held.waiting) {
                    self.notify(&id, held.waiting, held.headline).await;
                }
            }
        }
    }

    fn still_news(&self, id: &AgentId, waiting: bool) -> bool {
        let tree = self.tree.read();
        let Some(agent) = tree.agents.get(id).filter(|a| !a.archived) else {
            return false;
        };
        if waiting {
            agent.status == AgentStatus::NeedsFeedback || tree.blocked.contains(id)
        } else {
            agent.status == AgentStatus::Finished && agent.unseen
        }
    }

    /// Pushes "Needs you" (`waiting`) or "Done" for a session, with
    /// `headline` or else a line from its transcript.
    async fn deliver(&self, id: &AgentId, waiting: bool, headline: Option<String>) {
        let (title, session_id, archived) = {
            let tree = self.tree.read();
            let Some(agent) = tree.agents.get(id) else { return };
            let project = tree
                .worktrees
                .get(&agent.worktree_id)
                .and_then(|w| tree.projects.get(&w.project_id))
                .map_or("", |p| p.name.as_str());
            (format!("{} · {project}", agent.name), agent.session_id.clone(), agent.archived)
        };
        if archived {
            return;
        }
        let headline = match headline {
            Some(line) => Some(line),
            None => {
                let session_id = match session_id {
                    Some(sid) => Some(sid),
                    None => self.fresh_session_id(id).await,
                };
                match session_id {
                    Some(sid) => {
                        let transcripts = self.transcripts.clone();
                        tokio::task::spawn_blocking(move || transcripts.headline(&sid, waiting))
                            .await
                            .ok()
                            .flatten()
                    }
                    None => None,
                }
            }
        };
        let lead = if waiting { "Needs you" } else { "Done" };
        let payload = Payload {
            title,
            body: match headline {
                Some(line) => format!("{lead} — {line}"),
                None => lead.to_string(),
            },
            url: format!("/s/{id}"),
            tag: id.to_string(),
            urgent: waiting,
        };
        tracing::info!(agent = %id, waiting, "notifying");
        let paired: Vec<String> = self.auth.devices().into_iter().map(|d| d.id).collect();
        self.notifier.send(&payload, &paired, None).await;
    }

    /// The agent's current Claude session id, read fresh from the daemon:
    /// the deltas never carry it, and `/clear` changes it.
    pub async fn fresh_session_id(&self, id: &AgentId) -> Option<String> {
        let agents = crate::daemon::agents().await.ok()?;
        let fresh = agents.into_iter().find(|a| &a.id == id)?;
        let sid = fresh.session_id.clone();
        if let Some(a) = self.tree.write().agents.get_mut(id) {
            a.session_id = sid.clone();
        }
        sid
    }

    pub fn agent(&self, id: &AgentId) -> Option<Agent> {
        self.tree.read().agents.get(id).cloned()
    }

    pub fn has_project(&self, id: &ProjectId) -> bool {
        self.tree.read().projects.contains_key(id)
    }

    pub fn worktree(&self, id: &WorktreeId) -> Option<Worktree> {
        self.tree.read().worktrees.get(id).cloned()
    }

    pub fn project_path(&self, id: &ProjectId) -> Option<std::path::PathBuf> {
        self.tree.read().projects.get(id).map(|p| p.repo_path.clone())
    }

    /// Every project's checkout.
    pub fn project_paths(&self) -> Vec<std::path::PathBuf> {
        self.tree.read().projects.values().map(|p| p.repo_path.clone()).collect()
    }

    /// The project's worktree checked out on `branch`, if any.
    pub fn worktree_on(&self, project: &ProjectId, branch: &str) -> Option<WorktreeId> {
        let tree = self.tree.read();
        tree.worktrees.values().find(|w| &w.project_id == project && w.branch == branch).map(|w| w.id.clone())
    }

    /// Session names in use in a worktree, archived ones included.
    pub fn names_in(&self, worktree: &WorktreeId) -> Vec<String> {
        let tree = self.tree.read();
        tree.agents.values().filter(|a| &a.worktree_id == worktree).map(|a| a.name.clone()).collect()
    }

    pub fn view(&self) -> View {
        let muted = self.prefs.get().muted_projects;
        let tree = self.tree.read();
        let mut projects: Vec<ProjectView> = tree
            .projects
            .values()
            .map(|p| ProjectView {
                id: p.id.to_string(),
                name: p.name.clone(),
                path: p.repo_path.display().to_string(),
                muted: muted.contains(p.id.as_str()),
                sort_order: p.sort_order,
            })
            .collect();
        projects.sort_by_key(|p| p.sort_order);
        let worktrees = tree
            .worktrees
            .values()
            .map(|w| WorktreeView {
                id: w.id.to_string(),
                project_id: w.project_id.to_string(),
                branch: w.branch.clone(),
                is_main: w.is_main,
            })
            .collect();
        let agents = tree
            .agents
            .values()
            .filter(|a| !a.archived)
            .map(|a| AgentView {
                id: a.id.to_string(),
                worktree_id: a.worktree_id.to_string(),
                name: a.name.clone(),
                // Stopped at a dialog nebula can't see: to the phone, that's
                // a session waiting on you like any other.
                status: if tree.blocked.contains(&a.id) {
                    AgentStatus::NeedsFeedback.as_str()
                } else {
                    a.status.as_str()
                },
                unseen: a.unseen,
                status_changed_at: a.status_changed_at,
                kind: format!("{:?}", a.kind).to_lowercase(),
                model: a.model.clone(),
                alive: a.alive,
                last_prompt: a.recent_prompts.last().map(|p| p.text.clone()),
            })
            .collect();
        View { connected: tree.connected, projects, worktrees, agents }
    }
}

#[derive(Serialize)]
pub struct View {
    connected: bool,
    projects: Vec<ProjectView>,
    worktrees: Vec<WorktreeView>,
    agents: Vec<AgentView>,
}

#[derive(Serialize)]
struct ProjectView {
    id: String,
    name: String,
    path: String,
    muted: bool,
    #[serde(skip)]
    sort_order: i64,
}

#[derive(Serialize)]
struct WorktreeView {
    id: String,
    project_id: String,
    branch: String,
    is_main: bool,
}

#[derive(Serialize)]
struct AgentView {
    id: String,
    worktree_id: String,
    name: String,
    status: &'static str,
    unseen: bool,
    status_changed_at: i64,
    kind: String,
    model: Option<String>,
    alive: bool,
    last_prompt: Option<String>,
}
