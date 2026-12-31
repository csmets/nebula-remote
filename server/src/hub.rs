//! The live tree: one subscription to the daemon, kept current from its
//! snapshot and deltas, published to the web app, and watched for the
//! status changes that become phone notifications.

use crate::auth::Auth;
use crate::background::{self, Work};
use crate::colors;
use crate::daemon::Connection;
use crate::estimate::{Ask, Estimator, Size};
use crate::groups::{self, Group, GroupStore, Note};
use crate::notify::{worth_notifying, Notifier, Payload};
use crate::overlaps::{self, BaseMoved, Overlap, Scan};
use crate::prefs::{Prefs, PrefsStore};
use crate::presence::{Desk, Presence};
use crate::relay::Notice;
use crate::screen::{self, Dialog};
use crate::transcript::{Item, Transcripts};
use crate::voice::Speaker;
use crate::workers;
use nebula_core::{
    Agent, AgentId, AgentKind, AgentRole, AgentStatus, ClientRequest, Entity, EntityId, Project, ProjectId,
    ServerEvent, TerminalId, TerminalTab, Worktree, WorktreeId,
};
use parking_lot::{Mutex, RwLock};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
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
/// How often worker news is checked for an orchestrator free to read it.
const NOTE_CHECK: Duration = Duration::from_secs(3);
/// After telling an orchestrator, how long before telling it again: its
/// status trails what was typed by a moment.
const NOTE_GAP: Duration = Duration::from_secs(10);
/// Tries at telling an orchestrator before its news is dropped.
const NOTE_TRIES: u32 = 5;
/// How long after a status change checkouts are scanned for overlaps:
/// changes that land together are read once.
const OVERLAP_SETTLE: Duration = Duration::from_secs(2);
/// How often worktree colors are read again, for ones the CLI set.
const COLOR_CHECK: Duration = Duration::from_secs(2);
/// How often sessions are checked for work left running in the background:
/// nebula's status only follows their turns.
const BACKGROUND_CHECK: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Tree {
    connected: bool,
    projects: HashMap<ProjectId, Project>,
    worktrees: HashMap<WorktreeId, Worktree>,
    agents: HashMap<AgentId, Agent>,
    /// The shells nebula keeps open in each checkout, as its TUI lists them.
    terminals: HashMap<TerminalId, TerminalTab>,
    /// Status as last announced by `StatusChanged` — the only source the
    /// notifier trusts, since an agent upsert can carry a status first.
    announced: HashMap<AgentId, AgentStatus>,
    /// Sessions stopped at a dialog nebula doesn't report (no hook fires
    /// for it), such as Claude asking to trust a new folder.
    blocked: HashSet<AgentId>,
}

impl Tree {
    fn refs(&self) -> (Vec<&Project>, Vec<&Worktree>, Vec<&Agent>) {
        (self.projects.values().collect(), self.worktrees.values().collect(), self.agents.values().collect())
    }

    /// Whether what a session notified about still stands: it's still
    /// waiting, or its finish is still unread.
    fn still_news(&self, id: &AgentId, waiting: bool) -> bool {
        let Some(agent) = self.agents.get(id).filter(|a| !a.archived) else {
            return false;
        };
        if waiting {
            agent.status == AgentStatus::NeedsFeedback || self.blocked.contains(id)
        } else {
            agent.status == AgentStatus::Finished && agent.unseen
        }
    }

    /// Drops a worktree and the sessions and shells that lived in it.
    fn remove_worktree(&mut self, id: &WorktreeId) {
        self.worktrees.remove(id);
        self.terminals.retain(|_, t| &t.worktree_id != id);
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
    /// Each session's last notification, for machines linked to this one to
    /// send on while it still stands.
    notices: Mutex<HashMap<AgentId, Notice>>,
    speaker: Arc<Speaker>,
    /// The orchestrator answer read aloud last, so it's never read twice.
    last_reply: Mutex<Option<String>>,
    pub groups: Arc<GroupStore>,
    /// Tasks' workers on linked machines, and whether each is going.
    remote_workers: RwLock<HashMap<String, bool>>,
    /// Worker news waiting for its group's orchestrator, by group id.
    notes: Mutex<HashMap<String, Pending>>,
    /// How long each session's current turn is likely to take.
    estimates: Estimator,
    /// What each live checkout has changed, as last scanned.
    scans: Mutex<HashMap<WorktreeId, Scan>>,
    /// Checkouts to scan again, and the wake-up for the scanner.
    to_scan: Mutex<HashSet<WorktreeId>>,
    scan_wake: tokio::sync::Notify,
    /// What each session has running in the background, for those with any.
    background: RwLock<HashMap<AgentId, Vec<Work>>>,
    /// Each worktree's color on the map, by worktree id.
    colors: RwLock<HashMap<String, String>>,
    /// Each project checkout's GitHub repo ([`crate::prs::repo_of`]), and
    /// when it was read: a remote rarely changes, and the tree is built often.
    repos: Mutex<HashMap<PathBuf, (std::time::Instant, Option<String>)>>,
}

/// News for one group's orchestrator.
#[derive(Default)]
struct Pending {
    notes: Vec<Note>,
    sent_at: Option<tokio::time::Instant>,
    failures: u32,
}

impl Hub {
    pub fn new(
        notifier: Arc<Notifier>,
        auth: Arc<Auth>,
        transcripts: Arc<Transcripts>,
        presence: Arc<Presence>,
        speaker: Arc<Speaker>,
        groups: Arc<GroupStore>,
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
            notices: Mutex::new(HashMap::new()),
            speaker,
            last_reply: Mutex::new(None),
            groups,
            remote_workers: RwLock::new(HashMap::new()),
            notes: Mutex::new(HashMap::new()),
            estimates: Estimator::default(),
            scans: Mutex::new(HashMap::new()),
            to_scan: Mutex::new(HashSet::new()),
            scan_wake: tokio::sync::Notify::new(),
            background: RwLock::new(HashMap::new()),
            colors: RwLock::new(colors::all()),
            repos: Mutex::new(HashMap::new()),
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
        // Checkouts whose changes may have moved: read again for overlaps.
        let mut rescan: Vec<WorktreeId> = Vec::new();
        // Worktrees gone for good: their colors go with them.
        let mut gone: Vec<WorktreeId> = Vec::new();
        match event {
            ServerEvent::Snapshot {
                projects,
                worktrees,
                agents,
                terminals,
                ..
            } => {
                tree.connected = true;
                tree.terminals = terminals.into_iter().map(|t| (t.id.clone(), t)).collect();
                tree.projects = projects.into_iter().map(|p| (p.id.clone(), p)).collect();
                tree.worktrees = worktrees.into_iter().map(|w| (w.id.clone(), w)).collect();
                tree.announced = agents.iter().map(|a| (a.id.clone(), a.status)).collect();
                tree.agents = agents.into_iter().map(|a| (a.id.clone(), a)).collect();
                tree.blocked.clear();
                rescan.extend(tree.worktrees.keys().cloned());
            }
            ServerEvent::EntityUpserted { entity } => match entity {
                Entity::Project(p) => {
                    tree.projects.insert(p.id.clone(), p);
                }
                Entity::Worktree(w) => {
                    rescan.push(w.id.clone());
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
                    // A checkout comes alive with its first session, or one
                    // back from the archive, and may die with an archiving.
                    if tree.agents.get(&a.id).is_none_or(|old| old.archived != a.archived) {
                        rescan.push(a.worktree_id.clone());
                    }
                    if launched {
                        let hub = Arc::clone(self);
                        let id = a.id.clone();
                        tokio::spawn(async move { hub.watch_launch(id).await });
                    }
                    tree.agents.insert(a.id.clone(), a);
                }
                Entity::Terminal(t) => {
                    tree.terminals.insert(t.id.clone(), t);
                }
                _ => return,
            },
            // The store deletes a removed row's children along with it, but
            // only the row itself is announced.
            ServerEvent::EntityRemoved { id } => match id {
                EntityId::Project(id) => {
                    tree.projects.remove(&id);
                    let removed: Vec<WorktreeId> =
                        tree.worktrees.values().filter(|w| w.project_id == id).map(|w| w.id.clone()).collect();
                    for worktree in removed {
                        tree.remove_worktree(&worktree);
                        rescan.push(worktree.clone());
                        gone.push(worktree);
                    }
                }
                EntityId::Worktree(id) => {
                    tree.remove_worktree(&id);
                    rescan.push(id.clone());
                    gone.push(id);
                }
                EntityId::Agent(id) => {
                    self.estimates.forget(id.as_str());
                    tree.agents.remove(&id);
                    tree.announced.remove(&id);
                    tree.blocked.remove(&id);
                }
                EntityId::Terminal(id) => {
                    tree.terminals.remove(&id);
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
                    rescan.push(a.worktree_id.clone());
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
        let sizing = self.turns_to_size(&tree);
        drop(tree);
        self.forget_colors(&gone);
        self.queue_scans(rescan);
        self.bump();
        for job in sizing {
            let hub = Arc::clone(self);
            tokio::spawn(async move { hub.size_turn(job).await });
        }
    }

    // -- worktree colors --

    /// Colors a worktree on the map, or with None takes its color off.
    pub fn set_color(&self, worktree: &WorktreeId, color: Option<String>) -> anyhow::Result<()> {
        colors::set(worktree.as_str(), color.as_deref())?;
        let mut all = self.colors.write();
        match color {
            Some(c) => all.insert(worktree.to_string(), c),
            None => all.remove(worktree.as_str()),
        };
        drop(all);
        self.bump();
        Ok(())
    }

    fn forget_colors(&self, worktrees: &[WorktreeId]) {
        let mut all = self.colors.write();
        for id in worktrees {
            if all.remove(id.as_str()).is_some() {
                if let Err(e) = colors::set(id.as_str(), None) {
                    tracing::warn!(worktree = %id, error = %e, "couldn't forget a removed worktree's color");
                }
            }
        }
    }

    /// Picks up colors set from the CLI (an orchestrator's), which writes
    /// the files without telling the server, and task orchestrators the
    /// global orchestrator started the same way.
    pub async fn watch_colors(self: Arc<Self>) {
        let mut opened = self.auth.opened();
        loop {
            tokio::time::sleep(COLOR_CHECK).await;
            let fresh = colors::all();
            let mut tasks = self.groups.reload_tasks();
            // Where linked machines' orchestrators may work, the same way.
            let now_open = self.auth.opened();
            if now_open != opened {
                opened = now_open;
                tasks = true;
            }
            if *self.colors.read() != fresh {
                *self.colors.write() = fresh;
                self.bump();
            } else if tasks {
                self.bump();
            }
        }
    }

    /// Keeps [`Self::background`] current: a Claude session whose turn ended
    /// may have left agents or shells working, which nebula shows as idle.
    pub async fn watch_background(self: Arc<Self>) {
        loop {
            tokio::time::sleep(BACKGROUND_CHECK).await;
            let watched = |a: &Agent| a.alive && !a.archived && a.kind == AgentKind::Claude;
            let mut found = HashMap::new();
            if self.tree.read().agents.values().any(watched) {
                // Fresh: the deltas carry no session ids.
                let Ok(agents) = crate::daemon::agents().await else { continue };
                let sessions: Vec<(AgentId, String)> =
                    agents.into_iter().filter(watched).filter_map(|a| Some((a.id, a.session_id?))).collect();
                {
                    let mut tree = self.tree.write();
                    for (id, sid) in &sessions {
                        if let Some(a) = tree.agents.get_mut(id) {
                            a.session_id = Some(sid.clone());
                        }
                    }
                }
                let transcripts = self.transcripts.clone();
                let looked = tokio::task::spawn_blocking(move || background::running(&transcripts, sessions)).await;
                let Ok(running) = looked else { continue };
                found = running;
            }
            if *self.background.read() != found {
                *self.background.write() = found;
                self.bump();
            }
        }
    }

    fn queue_scans(&self, worktrees: Vec<WorktreeId>) {
        if worktrees.is_empty() {
            return;
        }
        self.to_scan.lock().extend(worktrees);
        self.scan_wake.notify_one();
    }

    /// Keeps [`Self::scans`] current: scans each queued checkout once its
    /// changes settle. Driven by status changes (a turn ending), never a
    /// timer. A checkout gone or no longer live is dropped instead.
    pub async fn scan_overlaps(self: Arc<Self>) {
        loop {
            self.scan_wake.notified().await;
            tokio::time::sleep(OVERLAP_SETTLE).await;
            let queued: Vec<WorktreeId> = self.to_scan.lock().drain().collect();
            let mut changed = false;
            for id in queued {
                let target = {
                    let tree = self.tree.read();
                    let agents: Vec<&Agent> = tree.agents.values().collect();
                    tree.worktrees
                        .get(&id)
                        .filter(|w| overlaps::live(w, &agents))
                        .and_then(|w| Some((w.clone(), tree.projects.get(&w.project_id)?.repo_path.clone())))
                };
                let Some((worktree, repo)) = target else {
                    changed |= self.scans.lock().remove(&id).is_some();
                    continue;
                };
                let base = crate::launch::base_branch();
                let scan = match overlaps::scan(&worktree.path, &repo, worktree.is_main, base.as_deref()).await {
                    Ok(scan) => scan,
                    Err(e) => {
                        tracing::debug!(worktree = %id, error = %e, "couldn't scan a checkout for overlaps");
                        changed |= self.scans.lock().remove(&id).is_some();
                        continue;
                    }
                };
                let siblings = self.base_moved_under(&worktree, &scan);
                let mut scans = self.scans.lock();
                if scans.get(&id) != Some(&scan) {
                    scans.insert(id, scan);
                    changed = true;
                }
                drop(scans);
                self.queue_scans(siblings);
            }
            if changed {
                self.bump();
            }
        }
    }

    /// The project's other branches measured against the same base, as
    /// they last read it, when it has since moved: their base's changes
    /// are out of date.
    fn base_moved_under(&self, worktree: &Worktree, scan: &Scan) -> Vec<WorktreeId> {
        if worktree.is_main || scan.base_sha.is_empty() {
            return Vec::new();
        }
        let tree = self.tree.read();
        let scans = self.scans.lock();
        tree.worktrees
            .values()
            .filter(|w| w.project_id == worktree.project_id && w.id != worktree.id && !w.is_main)
            .filter(|w| scans.get(&w.id).is_some_and(|s| s.base == scan.base && s.base_sha != scan.base_sha))
            .map(|w| w.id.clone())
            .collect()
    }

    /// Overlaps between the live checkouts, and branches whose base moved
    /// under them, from the last scans.
    fn overlap_view(&self, tree: &Tree) -> (Vec<Overlap>, Vec<BaseMoved>) {
        let scans = self.scans.lock();
        let agents: Vec<&Agent> = tree.agents.values().collect();
        let entries: Vec<overlaps::Entry> = tree
            .worktrees
            .values()
            .filter(|w| overlaps::live(w, &agents))
            .filter_map(|w| {
                Some(overlaps::Entry {
                    project_id: w.project_id.as_str(),
                    worktree_id: w.id.as_str(),
                    branch: &w.branch,
                    is_main: w.is_main,
                    scan: scans.get(&w.id)?,
                })
            })
            .collect();
        (
            overlaps::overlaps(&entries).into_iter().map(|o| o.cap(overlaps::VIEW_FILES)).collect(),
            overlaps::base_moved(&entries).into_iter().map(|m| m.cap(overlaps::VIEW_FILES)).collect(),
        )
    }

    /// Running sessions whose latest prompt hasn't been sized yet, claimed
    /// so each prompt is sized once.
    fn turns_to_size(&self, tree: &Tree) -> Vec<Sizing> {
        let now = now_ms();
        tree.agents
            .values()
            .filter(|a| !a.archived && a.status == AgentStatus::Running)
            .filter_map(|a| {
                let prompt = a.recent_prompts.last()?;
                let worktree = tree.worktrees.get(&a.worktree_id)?;
                let project = tree.projects.get(&worktree.project_id)?;
                if !self.estimates.claim(a.id.as_str(), prompt.submitted_at, now) {
                    return None;
                }
                let n = a.recent_prompts.len();
                Some(Sizing {
                    agent: a.id.clone(),
                    session_id: a.session_id.clone(),
                    prompt_at: prompt.submitted_at,
                    repo: project.repo_path.clone(),
                    worktrees: tree
                        .worktrees
                        .values()
                        .filter(|w| w.project_id == project.id)
                        .map(|w| w.path.clone())
                        .collect(),
                    ask: Ask {
                        project: project.name.clone(),
                        branch: worktree.branch.clone(),
                        prompt: prompt.text.clone(),
                        before: None,
                        earlier: a.recent_prompts[..n - 1].iter().map(|p| p.text.clone()).collect(),
                    },
                })
            })
            .collect()
    }

    /// Sizes a session's turn: the prompt as typed and the reply it answers
    /// come from the transcript, where nebula keeps only a clipped line.
    async fn size_turn(self: Arc<Self>, mut job: Sizing) {
        if let Some(conversation) = job.session_id.as_deref().and_then(|s| self.transcripts.read(s)) {
            let (prompt, before) = crate::estimate::prompt_in(&conversation.items, &job.ask.prompt);
            if let Some(prompt) = prompt {
                job.ask.prompt = prompt;
            }
            job.ask.before = before;
        }
        let id = job.agent.to_string();
        if self.estimates.run(&id, job.prompt_at, &job.repo, job.worktrees, job.ask).await {
            self.bump();
        }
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
        self.queue_note(&id, waiting).await;
        self.notify(&id, waiting, None).await;
    }

    /// Notifies about a session now, or holds it while you're at the PC (the
    /// desk shows it already), or drops it for a muted project.
    async fn notify(&self, id: &AgentId, waiting: bool, headline: Option<String>) {
        if !waiting && self.mid_coordination(id).await {
            tracing::info!(agent = %id, "a group orchestrator handled worker news; not notifying");
            return;
        }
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
        let name = if orchestrator && self.group_led_by(id).is_none() { "The orchestrator" } else { agent.name.as_str() };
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
        self.tree.read().still_news(id, waiting)
    }

    /// Keeps a session's notification for the machines linked to this one.
    fn keep_notice(&self, id: &AgentId, waiting: bool, payload: &Payload) {
        let mut notices = self.notices.lock();
        // Never the same time twice, or the second would pass for the first.
        let last = notices.values().map(|n| n.at).max().unwrap_or(0);
        let notice = Notice {
            agent: id.to_string(),
            at: now_ms().max(last + 1),
            waiting,
            title: payload.title.clone(),
            body: payload.body.clone(),
        };
        notices.insert(id.clone(), notice);
        drop(notices);
        self.bump();
    }

    /// The notifications sent that still stand; the rest are forgotten.
    fn standing_notices(&self, tree: &Tree) -> Vec<Notice> {
        let mut notices = self.notices.lock();
        notices.retain(|id, n| tree.still_news(id, n.waiting));
        notices.values().cloned().collect()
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
            None => self.headline(id, session_id, waiting).await,
        };
        let lead = if waiting { "Needs you" } else { "Done" };
        // A finish carries its outcome card: PR, changes, checks, or the
        // question it ends on.
        let outcome = if waiting { None } else { crate::outcome::finish_body(self, id).await };
        let payload = Payload {
            title,
            body: match (outcome, headline) {
                (Some(body), _) => body,
                (None, Some(line)) => format!("{lead} — {line}"),
                (None, None) => lead.to_string(),
            },
            url: format!("/s/{id}"),
            tag: id.to_string(),
            urgent: waiting,
        };
        self.keep_notice(id, waiting, &payload);
        tracing::info!(agent = %id, waiting, "notifying");
        let paired: Vec<String> = self.auth.devices().into_iter().map(|d| d.id).collect();
        self.notifier.send(&payload, &paired, None).await;
    }

    /// A line from the session's transcript: what it's waiting on, or what
    /// it said last.
    async fn headline(&self, id: &AgentId, session_id: Option<String>, waiting: bool) -> Option<String> {
        let sid = match session_id {
            Some(sid) => sid,
            None => self.fresh_session_id(id).await?,
        };
        let transcripts = self.transcripts.clone();
        tokio::task::spawn_blocking(move || transcripts.headline(&sid, waiting)).await.ok().flatten()
    }

    // -- groups --

    /// The group whose orchestrator this session is.
    fn group_led_by(&self, id: &AgentId) -> Option<Group> {
        let tree = self.tree.read();
        let (projects, worktrees, agents) = tree.refs();
        self.groups
            .list()
            .into_iter()
            .find(|g| groups::find_orchestrator(g, &projects, &worktrees, &agents).is_some_and(|a| &a.id == id))
    }

    /// Tells the web app the groups changed.
    pub fn groups_changed(&self) {
        self.bump();
    }

    /// A group's projects as its orchestrator is told about them.
    pub fn members(&self, group: &Group) -> Vec<groups::Member> {
        let tree = self.tree.read();
        let projects: Vec<Project> = tree.projects.values().cloned().collect();
        let worktrees: Vec<Worktree> = tree.worktrees.values().cloned().collect();
        let agents: Vec<Agent> = tree.agents.values().cloned().collect();
        groups::resolve_members(group, &projects, &worktrees, &agents)
    }

    /// Every project but the orchestrators' own folders, by name.
    pub fn work_projects(&self) -> Vec<(ProjectId, String)> {
        let tree = self.tree.read();
        let projects: Vec<Project> = tree.projects.values().cloned().collect();
        let worktrees: Vec<Worktree> = tree.worktrees.values().cloned().collect();
        let agents: Vec<Agent> = tree.agents.values().cloned().collect();
        groups::work_projects(&projects, &worktrees, &agents).into_iter().map(|p| (p.id.clone(), p.name.clone())).collect()
    }

    /// The project that is a group's orchestrator folder.
    pub fn group_project(&self, group: &str) -> Option<ProjectId> {
        let tree = self.tree.read();
        groups::folder_project(group, tree.projects.values()).map(|p| p.id.clone())
    }

    /// Whether an orchestrator lives in this project: one can't be a member
    /// of a group.
    pub fn hosts_orchestrator(&self, project: &ProjectId) -> bool {
        let tree = self.tree.read();
        tree.agents.values().any(|a| {
            a.role == AgentRole::Orchestrator
                && tree.worktrees.get(&a.worktree_id).is_some_and(|w| &w.project_id == project)
        }) || tree.projects.get(project).is_some_and(|p| p.repo_path.starts_with(groups::root()))
    }

    /// A group's orchestrator, as the tree has it now.
    pub fn orchestrator_of(&self, group: &Group) -> Option<Agent> {
        let tree = self.tree.read();
        let (projects, worktrees, agents) = tree.refs();
        groups::find_orchestrator(group, &projects, &worktrees, &agents).cloned()
    }

    /// Queues a worker's news for its group's orchestrator.
    async fn queue_note(&self, id: &AgentId, waiting: bool) {
        let Some(group) = self.groups.list().into_iter().find(|g| groups::workers(&g.id).iter().any(|w| w == id.as_str()))
        else {
            // A linked machine's orchestrator hears it on the stream it follows.
            if workers::is_led(id.as_str()) {
                let headline = self.headline(id, self.agent(id).and_then(|a| a.session_id), waiting).await;
                match workers::note_news(id.as_str(), waiting, headline) {
                    Ok(_) => self.bump(),
                    Err(e) => tracing::warn!(agent = %id, "couldn't keep a worker's news for the machine that leads it: {e:#}"),
                }
            }
            return;
        };
        let place = {
            let tree = self.tree.read();
            tree.agents.get(id).filter(|a| !a.archived).map(|a| {
                let worktree = tree.worktrees.get(&a.worktree_id);
                let project = worktree.and_then(|w| tree.projects.get(&w.project_id)).map_or("", |p| p.name.as_str());
                let branch = worktree.filter(|w| !w.is_main).map(|w| w.branch.clone());
                (a.name.clone(), project.to_string(), branch, a.session_id.clone())
            })
        };
        let Some((name, project, branch, session_id)) = place else { return };
        let headline = self.headline(id, session_id, waiting).await;
        self.push_note(&group.id, Note { agent: id.to_string(), name, project, branch, waiting, headline, machine: None });
    }

    fn push_note(&self, group: &str, note: Note) {
        tracing::info!(agent = %note.agent, %group, waiting = note.waiting, "queued worker news for the group's orchestrator");
        let mut notes = self.notes.lock();
        let pending = notes.entry(group.to_string()).or_default();
        pending.notes.push(note);
        if pending.notes.len() > 50 {
            pending.notes.remove(0);
        }
    }

    /// Queues the news of a task's worker on a linked machine.
    pub fn queue_remote_note(&self, task: &str, note: Note) {
        self.push_note(task, note);
    }

    /// The tasks' workers on linked machines, and whether each is going, as
    /// those machines last said.
    pub fn set_remote_workers(&self, workers: HashMap<String, bool>) {
        if *self.remote_workers.read() != workers {
            *self.remote_workers.write() = workers;
            self.bump();
        }
    }

    /// Types queued worker news into each group's orchestrator, once it's
    /// between turns: never over a turn in progress or a dialog.
    pub async fn deliver_notes(self: Arc<Self>) {
        loop {
            tokio::time::sleep(NOTE_CHECK).await;
            let ids: Vec<String> = self.notes.lock().keys().cloned().collect();
            for group_id in ids {
                let Some(group) = self.groups.get(&group_id) else {
                    self.notes.lock().remove(&group_id);
                    continue;
                };
                // No orchestrator now: the news waits for one to start.
                let Some(orchestrator) = self.orchestrator_of(&group) else { continue };
                let busy = matches!(orchestrator.status, AgentStatus::Running | AgentStatus::NeedsFeedback)
                    || self.tree.read().blocked.contains(&orchestrator.id);
                let notes = {
                    let mut all = self.notes.lock();
                    let Some(pending) = all.get_mut(&group_id) else { continue };
                    let recent = pending.sent_at.is_some_and(|at| at.elapsed() < NOTE_GAP);
                    if busy || recent || pending.notes.is_empty() {
                        continue;
                    }
                    std::mem::take(&mut pending.notes)
                };
                let text = groups::note_message(&notes);
                match screen::send_message(&orchestrator.id, &text, false).await {
                    Ok(()) => {
                        tracing::info!(group = %group_id, notes = notes.len(), "told the group's orchestrator");
                        let mut all = self.notes.lock();
                        if let Some(pending) = all.get_mut(&group_id) {
                            pending.sent_at = Some(tokio::time::Instant::now());
                            pending.failures = 0;
                            if pending.notes.is_empty() {
                                all.remove(&group_id);
                            }
                        }
                    }
                    Err(e) => {
                        let mut all = self.notes.lock();
                        let pending = all.entry(group_id.clone()).or_default();
                        pending.failures += 1;
                        if pending.failures >= NOTE_TRIES {
                            tracing::warn!(group = %group_id, error = %e, "couldn't tell the group's orchestrator; dropping its news");
                            all.remove(&group_id);
                        } else {
                            tracing::info!(group = %group_id, error = %e, "couldn't tell the group's orchestrator yet");
                            let newer = std::mem::take(&mut pending.notes);
                            pending.notes = notes.into_iter().chain(newer).collect();
                        }
                    }
                }
            }
        }
    }

    /// A group orchestrator's turn that only answered worker news, while
    /// its workers are still at it: no news for the phone. Its turn once
    /// they've all stopped is the wrap-up, and does notify.
    async fn mid_coordination(&self, id: &AgentId) -> bool {
        let Some(group) = self.group_led_by(id) else { return false };
        let workers = groups::workers(&group.id);
        let active = {
            let tree = self.tree.read();
            workers.iter().any(|w| {
                tree.agents.get(&AgentId::from(w.clone())).is_some_and(|a| {
                    !a.archived && matches!(a.status, AgentStatus::Running | AgentStatus::NeedsFeedback)
                })
            }) || {
                let there = self.remote_workers.read();
                workers.iter().any(|w| there.get(w) == Some(&true))
            }
        };
        let queued = self.notes.lock().get(&group.id).is_some_and(|p| !p.notes.is_empty());
        if !active && !queued {
            return false;
        }
        let Some(sid) = self.fresh_session_id(id).await else { return false };
        let transcripts = self.transcripts.clone();
        let asked = tokio::task::spawn_blocking(move || {
            let conversation = transcripts.read(&sid)?;
            conversation.items.iter().rev().find_map(|i| match i {
                Item::User { text, .. } => Some(text.clone()),
                _ => None,
            })
        })
        .await
        .ok()
        .flatten();
        asked.is_some_and(|text| text.trim_start().starts_with(groups::GROUP_TAG))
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

    pub fn terminal(&self, id: &TerminalId) -> Option<TerminalTab> {
        self.tree.read().terminals.get(id).cloned()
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

    /// Every session, archived ones included.
    pub fn agents(&self) -> Vec<Agent> {
        self.tree.read().agents.values().cloned().collect()
    }

    /// A worktree's sessions, archived ones included.
    pub fn agents_in(&self, worktree: &WorktreeId) -> Vec<Agent> {
        let tree = self.tree.read();
        tree.agents.values().filter(|a| &a.worktree_id == worktree).cloned().collect()
    }

    /// Session names in use in a worktree, archived ones included.
    pub fn names_in(&self, worktree: &WorktreeId) -> Vec<String> {
        let tree = self.tree.read();
        tree.agents.values().filter(|a| &a.worktree_id == worktree).map(|a| a.name.clone()).collect()
    }

    /// Whether an id is one of this machine's own: a project, checkout,
    /// session, shell or group.
    pub fn owns(&self, id: &str) -> bool {
        let tree = self.tree.read();
        tree.projects.keys().any(|k| k.as_str() == id)
            || tree.worktrees.keys().any(|k| k.as_str() == id)
            || tree.agents.keys().any(|k| k.as_str() == id)
            || tree.terminals.keys().any(|k| k.as_str() == id)
            || self.groups.get(id).is_some()
    }

    /// A checkout's GitHub repo, read again once it's a few minutes old.
    fn repo_of(&self, path: &std::path::Path) -> Option<String> {
        const FRESH: Duration = Duration::from_secs(300);
        let mut repos = self.repos.lock();
        if let Some((at, repo)) = repos.get(path) {
            if at.elapsed() < FRESH {
                return repo.clone();
            }
        }
        let repo = crate::prs::repo_of(path);
        repos.insert(path.to_path_buf(), (std::time::Instant::now(), repo.clone()));
        repo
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
                repo: self.repo_of(&p.repo_path),
                sort_order: p.sort_order,
            })
            .collect();
        projects.sort_by_key(|p| p.sort_order);
        let colors = self.colors.read();
        let worktrees = tree
            .worktrees
            .values()
            .map(|w| WorktreeView {
                id: w.id.to_string(),
                project_id: w.project_id.to_string(),
                branch: w.branch.clone(),
                is_main: w.is_main,
                color: colors.get(w.id.as_str()).cloned(),
            })
            .collect();
        drop(colors);
        let mut led_by = workers::led_by(&self.auth);
        let background = self.background.read();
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
                background: background.get(&a.id).cloned().unwrap_or_default(),
                last_prompt: a.recent_prompts.last().map(|p| p.text.clone()),
                prompt_at: a.recent_prompts.last().map(|p| p.submitted_at),
                estimate: a
                    .recent_prompts
                    .last()
                    .and_then(|p| self.estimates.get(a.id.as_str(), p.submitted_at)),
                role: a.role.as_str(),
                issue_url: a.issue_url.clone(),
                led_by: led_by.remove(a.id.as_str()),
            })
            .collect();
        drop(background);
        let mut archived: Vec<ArchivedView> = tree
            .agents
            .values()
            .filter(|a| a.archived)
            .map(|a| ArchivedView {
                id: a.id.to_string(),
                worktree_id: a.worktree_id.to_string(),
                name: a.name.clone(),
                archived_at: a.archived_at,
                kind: format!("{:?}", a.kind).to_lowercase(),
                last_prompt: a.recent_prompts.last().map(|p| p.text.clone()),
            })
            .collect();
        archived.sort_by(|a, b| b.archived_at.cmp(&a.archived_at).then_with(|| a.id.cmp(&b.id)));
        let (all_projects, all_worktrees, all_agents) = tree.refs();
        let there = self.remote_workers.read().clone();
        let groups = self
            .groups
            .list()
            .into_iter()
            .map(|g| {
                let orchestrator = groups::find_orchestrator(&g, &all_projects, &all_worktrees, &all_agents);
                let folder = groups::folder_project(&g.id, all_projects.iter().copied());
                GroupView {
                    kind: g.kind,
                    color: g.color,
                    brief: g.brief,
                    projects: g.projects.iter().filter(|p| tree.projects.contains_key(&ProjectId::from((*p).clone()))).cloned().collect(),
                    orchestrator: orchestrator.map(|a| a.id.to_string()),
                    orchestrator_project: folder.map(|p| p.id.to_string()),
                    workers: groups::workers(&g.id)
                        .into_iter()
                        .filter(|w| tree.agents.get(&AgentId::from(w.clone())).is_some_and(|a| !a.archived) || there.contains_key(w))
                        .collect(),
                    remote: g.remote,
                    lead: g.lead,
                    id: g.id,
                    name: g.name,
                }
            })
            .collect();
        let mut terminals: Vec<&TerminalTab> = tree.terminals.values().collect();
        // As nebula lists them: by its order, then oldest first.
        terminals.sort_by(|a, b| a.sort_order.cmp(&b.sort_order).then_with(|| a.id.cmp(&b.id)));
        let terminals = terminals
            .into_iter()
            .map(|t| TerminalView {
                id: t.id.to_string(),
                worktree_id: t.worktree_id.to_string(),
                name: t.name.clone(),
                alive: t.alive,
                run_command: t.run_command.clone(),
            })
            .collect();
        let (overlaps, base_moved) = self.overlap_view(&tree);
        let notices = self.standing_notices(&tree);
        View { connected: tree.connected, projects, worktrees, agents, terminals, archived, groups, overlaps, base_moved, notices }
    }
}

#[derive(Serialize)]
pub struct View {
    connected: bool,
    projects: Vec<ProjectView>,
    worktrees: Vec<WorktreeView>,
    agents: Vec<AgentView>,
    /// The shells nebula keeps open in checkouts, in nebula's order.
    terminals: Vec<TerminalView>,
    /// Archived sessions, newest first: off the map, but nebula keeps them
    /// to restore or delete.
    archived: Vec<ArchivedView>,
    groups: Vec<GroupView>,
    /// Pairs of live checkouts in one project that change the same files.
    overlaps: Vec<Overlap>,
    /// Branches whose base changed some of their files since they left it.
    base_moved: Vec<BaseMoved>,
    /// Notifications sent that still stand: for a machine linked to this
    /// one, never for a page.
    notices: Vec<Notice>,
}

#[derive(Serialize)]
struct TerminalView {
    id: String,
    worktree_id: String,
    name: String,
    /// Whether its shell is running; attaching starts one that isn't.
    alive: bool,
    /// Set on the worktree's RUN TERMINAL: the command it runs.
    run_command: Option<String>,
}

#[derive(Serialize)]
struct ArchivedView {
    id: String,
    worktree_id: String,
    name: String,
    /// Epoch ms; 0 when nebula didn't record it.
    archived_at: i64,
    kind: String,
    last_prompt: Option<String>,
}

#[derive(Serialize)]
struct GroupView {
    id: String,
    /// A group of projects, or a task orchestrator.
    kind: groups::Kind,
    name: String,
    /// A task's color, which its workers' worktrees get.
    color: Option<String>,
    /// What a task was started for.
    brief: Option<String>,
    /// Its projects that nebula still has (a task with none: any project).
    projects: Vec<String>,
    /// Its orchestrator session, while there is one.
    orchestrator: Option<String>,
    /// The project that is its orchestrator's folder: the map draws it as
    /// part of the group, not a region of its own.
    orchestrator_project: Option<String>,
    /// The sessions it coordinates, oldest first.
    workers: Vec<String>,
    /// A task's projects on linked machines.
    remote: Vec<groups::Remote>,
    /// Its orchestrator is an ordinary session that leads it, with a place
    /// of its own on the map.
    lead: bool,
}

#[derive(Serialize)]
struct ProjectView {
    id: String,
    name: String,
    path: String,
    muted: bool,
    /// Its GitHub repo, `host/owner/name`: the same repo checked out on
    /// another machine has the same one.
    repo: Option<String>,
    #[serde(skip)]
    sort_order: i64,
}

#[derive(Serialize)]
struct WorktreeView {
    id: String,
    project_id: String,
    branch: String,
    is_main: bool,
    /// Its color on the map, `#rrggbb`, when it has one.
    color: Option<String>,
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
    /// What it has running in the background, whatever its status: a turn
    /// can end with agents and shells still at work.
    background: Vec<Work>,
    last_prompt: Option<String>,
    /// Epoch ms the last prompt was sent: when the current turn began.
    prompt_at: Option<i64>,
    /// How long that turn is likely to take, once sized.
    estimate: Option<Size>,
    role: &'static str,
    /// The GitHub issue it was started for, as nebula keeps it.
    issue_url: Option<String>,
    /// The linked machine's task that leads it, when one does.
    led_by: Option<workers::LedBy>,
}

/// A turn waiting to be sized.
struct Sizing {
    agent: AgentId,
    session_id: Option<String>,
    prompt_at: i64,
    repo: std::path::PathBuf,
    worktrees: Vec<std::path::PathBuf>,
    ask: Ask,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}
