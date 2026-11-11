//! Phase 0 spike: print every live session with its PTY size, then stream
//! status changes and flag the ones the phone would be notified about.
//! Read-only — it sends nothing that changes daemon state.

use anyhow::Result;
use nebula_core::{
    AgentId, AgentStatus, ClientRequest, Entity, EntityId, ProjectId, ServerEvent, WorktreeId,
};
use nebula_remote::daemon::Connection;
use nebula_remote::notify::worth_notifying;
use std::collections::HashMap;

#[tokio::main]
async fn main() -> Result<()> {
    let mut conn = Connection::connect().await?;
    println!(
        "connected to nebula daemon (pid {}, protocol {})\n",
        conn.daemon_pid, conn.daemon_protocol
    );

    // RPCs first, so their replies aren't interleaved with subscription deltas.
    conn.send(&ClientRequest::ListSessions { req_id: 1 }).await?;
    let sessions = loop {
        if let ServerEvent::SessionList { sessions, .. } = conn.recv().await? {
            break sessions;
        }
    };
    for s in sessions.iter().filter(|s| s.alive) {
        conn.send(&ClientRequest::TailOutput {
            req_id: 2,
            session: s.session.clone(),
            max_bytes: 0,
            after_seq: None,
        })
        .await?;
        let tail = loop {
            if let ServerEvent::OutputTail { tail, .. } = conn.recv().await? {
                break tail;
            }
        };
        let size = tail.map_or("no pty".into(), |t| format!("pty {}x{}", t.cols, t.rows));
        println!(
            "  {:<15} {} / {} [{}]  {size}",
            s.status, s.project, s.name, s.branch
        );
    }
    println!(
        "  …and {} sessions with no live PTY\n",
        sessions.iter().filter(|s| !s.alive).count()
    );

    conn.send(&ClientRequest::Subscribe).await?;
    let mut tree = Tree::default();
    println!("watching status changes — Ctrl-C to stop");
    loop {
        match conn.recv().await? {
            ServerEvent::Snapshot {
                projects,
                worktrees,
                agents,
                ..
            } => {
                projects.into_iter().for_each(|p| tree.upsert(Entity::Project(p)));
                worktrees.into_iter().for_each(|w| tree.upsert(Entity::Worktree(w)));
                agents.into_iter().for_each(|a| tree.upsert(Entity::Agent(a)));
            }
            ServerEvent::EntityUpserted { entity } => tree.upsert(entity),
            ServerEvent::EntityRemoved {
                id: EntityId::Agent(id),
            } => {
                tree.agents.remove(&id);
            }
            ServerEvent::StatusChanged { agent, status, .. } => {
                let from = tree.agents.get_mut(&agent).map(|a| std::mem::replace(&mut a.1, status));
                let flag = if worth_notifying(from, status) { "  ← notify" } else { "" };
                println!(
                    "  {}: {} → {}{flag}",
                    tree.agents.get(&agent).map_or(agent.as_str(), |a| a.0.as_str()),
                    from.map_or("?", |s| s.as_str()),
                    status.as_str()
                );
            }
            _ => {}
        }
    }
}

/// Just enough of the tree to label a status change "project / session".
#[derive(Default)]
struct Tree {
    projects: HashMap<ProjectId, String>,
    worktrees: HashMap<WorktreeId, ProjectId>,
    agents: HashMap<AgentId, (String, AgentStatus)>,
}

impl Tree {
    fn upsert(&mut self, entity: Entity) {
        match entity {
            Entity::Project(p) => {
                self.projects.insert(p.id, p.name);
            }
            Entity::Worktree(w) => {
                self.worktrees.insert(w.id, w.project_id);
            }
            Entity::Agent(a) => {
                let project = self
                    .worktrees
                    .get(&a.worktree_id)
                    .and_then(|p| self.projects.get(p))
                    .map_or("?", String::as_str);
                let label = format!("{project} / {}", a.name);
                // StatusChanged owns status; an upsert only seeds it.
                let status = self.agents.get(&a.id).map_or(a.status, |known| known.1);
                self.agents.insert(a.id, (label, status));
            }
            _ => {}
        }
    }
}
