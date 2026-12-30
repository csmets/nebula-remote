//! What Claude sessions have running in the background: subagents, shells,
//! monitors and workflows a turn left behind. nebula's status follows the
//! turn, so without this a session still at work looks idle.

use crate::estimate::epoch_ms;
use crate::shells;
use crate::transcript::{BackgroundTask, TaskKind, Transcripts};
use nebula_core::AgentId;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Work {
    pub kind: TaskKind,
    /// What it's for, as Claude put it, or a shell's command.
    pub label: Option<String>,
}

/// What each of these sessions has running, for those with any. The
/// sessions' own processes must be alive.
pub fn running(transcripts: &Transcripts, sessions: Vec<(AgentId, String)>) -> HashMap<AgentId, Vec<Work>> {
    let mut shells = Vec::new();
    let mut tasks = HashMap::new();
    for (_, sid) in &sessions {
        let Some((sh, ts)) = transcripts.background(sid) else { continue };
        shells.push((sid.clone(), sh));
        let open: Vec<BackgroundTask> = ts.into_iter().filter(|t| !t.ended).collect();
        if !open.is_empty() {
            tasks.insert(sid.clone(), open);
        }
    }
    let mut shells = shells::running_in(shells);
    let started = if tasks.is_empty() { HashMap::new() } else { process_starts() };
    let mut found = HashMap::new();
    for (id, sid) in sessions {
        let since = started.get(&sid).copied();
        let mut work: Vec<Work> = tasks
            .remove(&sid)
            .unwrap_or_default()
            .into_iter()
            .filter(|t| in_process(t, since))
            .map(|t| Work { kind: t.kind, label: t.description })
            .collect();
        work.extend(
            shells
                .remove(&sid)
                .unwrap_or_default()
                .into_iter()
                .map(|s| Work { kind: TaskKind::Shell, label: s.description.or(Some(s.command)) }),
        );
        if !work.is_empty() {
            found.insert(id, work);
        }
    }
    found
}

/// Whether a task belongs to the session's current process, started at
/// `since`: these run inside it, so a restart ends them without a word.
fn in_process(task: &BackgroundTask, since: Option<i64>) -> bool {
    match (since, task.started_at.as_deref().and_then(epoch_ms)) {
        (Some(since), Some(at)) => at >= since,
        // An older Claude keeps no record of its start: trust the transcript.
        _ => true,
    }
}

/// When each running Claude session's process started, by session id, from
/// the records Claude keeps in `<claude config>/sessions/<pid>.json`.
fn process_starts() -> HashMap<String, i64> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Record {
        session_id: String,
        started_at: i64,
    }
    let mut starts: HashMap<String, i64> = HashMap::new();
    let Some(dir) = nebula_core::paths::claude_config_dir().and_then(|d| std::fs::read_dir(d.join("sessions")).ok()) else {
        return starts;
    };
    for path in dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")) {
        let record = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Record>(&b).ok());
        if let Some(r) = record {
            // A record left by a crash is older than the live one.
            let latest = starts.entry(r.session_id).or_insert(r.started_at);
            *latest = r.started_at.max(*latest);
        }
    }
    starts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restart_ends_what_ran_inside_the_process() {
        let task = |at: Option<&str>| BackgroundTask {
            task_id: "a1".into(),
            kind: TaskKind::Agent,
            description: None,
            started_at: at.map(str::to_string),
            ended: false,
        };
        let start = epoch_ms("2026-12-30T01:00:00.000Z");
        assert!(in_process(&task(Some("2026-12-30T01:00:05.000Z")), start));
        assert!(!in_process(&task(Some("2026-12-30T00:59:00.000Z")), start));
        assert!(in_process(&task(Some("2026-12-30T00:59:00.000Z")), None));
        assert!(in_process(&task(None), start));
    }
}
