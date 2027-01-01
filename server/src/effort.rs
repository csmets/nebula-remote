//! Switching a Claude session's reasoning effort while it's open.
//!
//! nebula only sets the level a session starts with, so this uses Claude's
//! own `/effort` picker, as someone at the keyboard would. Not
//! `/effort <level>`: that also makes the level the default for every new
//! session, and the picker has a key for "this session only". The switch
//! counts from Claude's next request, in the middle of a turn too.
//!
//! Claude forgets it when its process ends, and that's often: nebula stops
//! a session nobody looks at after a few idle minutes, and resumes it with
//! `--effort` and the level it was made with. So the level is also kept as
//! the session's own in nebula's store ([`keep`]).

use crate::launch;
use crate::screen::{self, Conflict, Live, BACKSPACE, ENTER, ESC};
use anyhow::{bail, Context, Result};
use nebula_core::{paths, Agent, AgentId, AgentKind};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OpenFlags};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const COMMAND: &str = "/effort";
const THIS_SESSION_ONLY: &[u8] = b"s";

/// The last switch made here, by session, and when (epoch ms). Claude
/// doesn't always write one made mid-turn to the transcript, and its note
/// on the screen passes.
static SWITCHED: LazyLock<Mutex<HashMap<AgentId, (String, i64)>>> = LazyLock::new(Default::default);

#[derive(Serialize)]
pub struct EffortView {
    /// Fastest first; empty when it can't be switched.
    levels: Vec<String>,
    /// None: not known, as before a session's first start.
    level: Option<String>,
}

impl EffortView {
    pub async fn of(state: &crate::api::AppState, id: &AgentId) -> Result<Self> {
        let agent = state.hub.agent(id);
        let levels = agent.as_ref().map(levels).unwrap_or_default();
        let Some(agent) = agent.filter(|_| !levels.is_empty()) else {
            return Ok(Self { levels, level: None });
        };
        let level = match screen::read(id).await? {
            // Started again, it's on the level nebula starts it with.
            None => {
                SWITCHED.lock().remove(id);
                agent.effort
            }
            Some((lines, _)) => {
                let prompted = agent.recent_prompts.last().map(|p| p.submitted_at);
                let known = shown(&lines).or_else(|| switched(SWITCHED.lock().get(id), prompted));
                match known {
                    Some(level) => Some(level),
                    None => written(state, id).await?.or(agent.effort),
                }
            }
        };
        Ok(Self { level: level.filter(|l| levels.contains(l)), levels })
    }
}

/// A switch made here, while it's news: replies to a later prompt carry
/// their own level.
fn switched(last: Option<&(String, i64)>, prompted: Option<i64>) -> Option<String> {
    last.filter(|(_, at)| prompted.is_none_or(|p| p <= *at)).map(|(level, _)| level.clone())
}

/// The level a session's transcript has it on.
async fn written(state: &crate::api::AppState, id: &AgentId) -> Result<Option<String>> {
    let Some(session) = state.hub.fresh_session_id(id).await else { return Ok(None) };
    let transcripts = state.hub.transcripts.clone();
    Ok(tokio::task::spawn_blocking(move || transcripts.effort(&session)).await?)
}

/// The levels a session can be switched to: only Claude's own CLI, run
/// here, has the picker this knows.
pub fn levels(agent: &Agent) -> Vec<String> {
    if agent.kind != AgentKind::Claude || agent.cloud_session_id.is_some() {
        return Vec::new();
    }
    launch::efforts(agent.kind.as_str())
}

/// The level Claude shows by its prompt: `◐ medium · /effort` when it
/// starts, or its note of a switch. (The same note under a `/effort` in the
/// conversation, `⎿ Set effort…`, may be from before a restart.)
fn shown(lines: &[String]) -> Option<String> {
    lines.iter().rev().find_map(|line| {
        let line = line.trim();
        let level = match line.strip_suffix("· /effort") {
            Some(before) => before.split_whitespace().last(),
            None => line
                .strip_prefix("Set effort level to ")
                .and_then(|rest| rest.split_once(" ("))
                .map(|(level, _)| level),
        };
        level.map(str::to_string)
    })
}

/// Claude's open effort picker: a track with a mark on it, and under it the
/// levels the model has.
#[derive(Debug, PartialEq)]
struct Picker {
    levels: Vec<String>,
    selected: usize,
}

fn picker(lines: &[String]) -> Option<Picker> {
    let at = lines.iter().rposition(|l| mark(l).is_some())?;
    let (start, mark, end) = mark(&lines[at])?;
    let near = |from: usize, to: usize, text: &str| lines[from..to.min(lines.len())].iter().any(|l| l.contains(text));
    if !near(at.saturating_sub(4), at, "Effort") || !near(at + 1, at + 9, "to adjust") {
        return None;
    }
    // (middle column × 2, level), for the labels under the track; what's
    // beside it is another control's.
    let mut labels: Vec<(usize, String)> = Vec::new();
    let mut word: Option<(usize, String)> = None;
    for (column, c) in lines.get(at + 1)?.chars().chain([' ']).enumerate() {
        match (&mut word, c.is_whitespace()) {
            (Some((_, text)), false) => text.push(c),
            (None, false) => word = Some((column, c.to_string())),
            (Some(_), true) => {
                let (from, text) = word.take()?;
                if from >= start && from <= end {
                    labels.push((from + column - 1, text));
                }
            }
            (None, true) => {}
        }
    }
    let selected = labels.iter().enumerate().min_by_key(|(_, (middle, _))| middle.abs_diff(mark * 2))?.0;
    Some(Picker { levels: labels.into_iter().map(|(_, level)| level).collect(), selected })
}

/// A track's first column, its mark's, and its last: `───▲─────`.
fn mark(line: &str) -> Option<(usize, usize, usize)> {
    let chars: Vec<char> = line.chars().collect();
    let mark = chars.iter().position(|c| *c == '▲')?;
    let track = |c: &char| *c == '─';
    let before = chars[..mark].iter().rev().take_while(|c| track(c)).count();
    let after = chars[mark + 1..].iter().take_while(|c| track(c)).count();
    (before + after >= 10).then_some((mark - before, mark, mark + after))
}

/// Puts a session on `level`, now and whenever it's started again; one that
/// isn't running is started first. Nothing is typed over a question or a
/// draft.
pub async fn switch(id: &AgentId, level: &str) -> Result<()> {
    let _typing = screen::typing(id).await;
    let mut live = Live::attach_ready(id).await?;
    let mut opened = false;
    let result = pick(&mut live, level, &mut opened).await;
    // Esc only while the picker is there to take it: it would interrupt
    // the turn otherwise.
    if result.is_err() && opened {
        live.settle(Duration::from_millis(100), Duration::from_millis(500)).await;
        if picker(&live.lines()).is_some() {
            let _ = live.send(ESC).await;
        }
    }
    if result.is_ok() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or_default();
        SWITCHED.lock().insert(id.clone(), (level.to_string(), now));
    }
    live.detach().await;
    result?;
    let (session, to) = (id.clone(), level.to_string());
    let kept = tokio::task::spawn_blocking(move || keep(&paths::db_path(), &session, &to)).await?;
    kept.map_err(|e| {
        tracing::warn!(agent = %id, error = format!("{e:#}"), "couldn't keep the session's effort");
        Conflict(format!("switched to {level}, but couldn't save it — the session goes back when it's next restarted")).into()
    })
}

/// Makes `level` the one nebula starts the session with. nebula has no
/// request for this, but reads the session's row afresh at every start, and
/// does the same itself when a Codex session's effort is switched. Only ever
/// this column of this row: the store is nebula's, so it's never created
/// here, and one that has changed shape is an error.
fn keep(store: &Path, id: &AgentId, level: &str) -> Result<()> {
    let db = Connection::open_with_flags(store, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .context("opening nebula's store")?;
    db.busy_timeout(Duration::from_secs(5))?;
    let changed = db.execute("UPDATE agents SET effort = ?2 WHERE id = ?1", params![id.as_str(), level])?;
    if changed != 1 {
        bail!("nebula's store has no such session");
    }
    Ok(())
}

async fn pick(live: &mut Live, level: &str, opened: &mut bool) -> Result<()> {
    if live.dialog().is_some() {
        return Err(Conflict("a question is open — answer it first".into()).into());
    }
    // Open already, or a picture of one in the conversation: the keys below
    // are only safe on a picker that wasn't there before.
    if picker(&live.lines()).is_some() {
        return Err(Conflict("an effort picker is already on the session's screen — close it there first".into()).into());
    }
    live.send(COMMAND.as_bytes()).await?;
    // With a draft in the box, Enter would send the draft.
    if !live.until(Duration::from_secs(2), |l| screen::prompt_text(l) == Some(COMMAND)).await {
        live.send(&BACKSPACE.repeat(COMMAND.len())).await?;
        return Err(Conflict("there's an unsent message in the session's own prompt — send or clear it there first".into()).into());
    }
    live.send(ENTER).await?;
    if !live.until(Duration::from_secs(5), |l| picker(l).is_some()).await {
        return Err(Conflict("Claude didn't open its effort picker — try /effort in the terminal".into()).into());
    }
    *opened = true;

    let open = picker(&live.lines()).unwrap_or(Picker { levels: Vec::new(), selected: 0 });
    let Some(wanted) = open.levels.iter().position(|l| l == level) else {
        return Err(Conflict(format!("this model has no {level} effort (it has {})", open.levels.join(", "))).into());
    };
    let mut at = open.selected;
    while at != wanted {
        let next = if wanted > at { at + 1 } else { at - 1 };
        let key = live.sideways(wanted > at);
        live.send(key).await?;
        if !live.until(Duration::from_secs(2), |l| picker(l).is_some_and(|p| p.selected == next)).await {
            bail!("couldn't move Claude's effort picker to {level}");
        }
        at = next;
    }
    live.send(THIS_SESSION_ONLY).await?;
    if !live.until(Duration::from_secs(3), |l| picker(l).is_none()).await {
        bail!("Claude's effort picker didn't close");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn reads_the_picker() {
        let wide = screen(include_str!("../fixtures/effort.txt"));
        assert_eq!(picker(&wide), Some(Picker { levels: ["low", "medium", "high", "xhigh", "max"].map(String::from).into(), selected: 1 }));
        // It's no question to answer, and the prompt box under it is empty.
        assert_eq!(screen::dialog(&wide), None);
        assert_eq!(screen::prompt_text(&wide), Some(""));

        let narrow = screen(include_str!("../fixtures/effort_narrow.txt"));
        assert_eq!(picker(&narrow).unwrap().selected, 3);
        assert_eq!(picker(&narrow).unwrap().levels.len(), 5);
    }

    #[test]
    fn the_mark_is_on_the_nearest_level() {
        for (column, selected) in [(0, 0), (10, 1), (20, 2), (30, 3), (41, 4)] {
            let track: String = (0..42).map(|i| if i == column { '▲' } else { '─' }).collect();
            let lines = screen(&format!("  Effort\n    Faster\n    {track}\n    low     medium     high     xhigh      max\n  ←/→ to adjust"));
            assert_eq!(picker(&lines).unwrap().selected, selected, "{column}");
        }
    }

    #[test]
    fn a_track_alone_is_no_picker() {
        assert_eq!(picker(&screen("  ──────────▲──────────\n  low     medium     high")), None);
        assert_eq!(picker(&screen(include_str!("../fixtures/idle.txt"))), None);
    }

    #[test]
    fn a_switch_counts_until_the_next_prompt() {
        let last = ("max".to_string(), 100);
        assert_eq!(switched(Some(&last), None).as_deref(), Some("max"));
        assert_eq!(switched(Some(&last), Some(90)).as_deref(), Some("max"));
        assert_eq!(switched(Some(&last), Some(110)), None);
        assert_eq!(switched(None, Some(90)), None);
    }

    #[test]
    fn keeps_the_level_for_the_next_start() {
        let dir = std::env::temp_dir().join(format!("nebula-remote-test-effort-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("nebula.db");
        let id = |id: &str| AgentId::from(id.to_string());

        // Not there: an error, and not made.
        assert!(keep(&path, &id("a"), "high").is_err());
        assert!(!path.exists());

        // nebula has it open too, as its daemon does.
        let nebula = Connection::open(&path).unwrap();
        nebula
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE agents (id TEXT PRIMARY KEY, model TEXT, effort TEXT);
                 INSERT INTO agents VALUES ('a', 'opus', 'xhigh'), ('b', 'opus', NULL);",
            )
            .unwrap();
        keep(&path, &id("a"), "high").unwrap();
        let rows: Vec<(String, String, Option<String>)> = nebula
            .prepare("SELECT id, model, effort FROM agents ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(rows, [("a".into(), "opus".into(), Some("high".into())), ("b".into(), "opus".into(), None)]);

        assert!(keep(&path, &id("' OR 1=1 --"), "low").is_err());
        drop(nebula);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_the_level_by_the_prompt() {
        let level = |text: &str| shown(&screen(text));
        assert_eq!(level("❯\n────\n  auto mode on      ◐ medium · /effort").as_deref(), Some("medium"));
        assert_eq!(level("  Set effort level to max (this session only): Maximum capability").as_deref(), Some("max"));
        // One in the conversation may be from before a restart.
        assert_eq!(level("❯ /effort\n  ⎿  Set effort level to low (this session only): Quick"), None);
        assert_eq!(level("❯ /effort"), None);
    }
}
