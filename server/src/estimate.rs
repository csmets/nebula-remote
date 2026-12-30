//! How long a session's current turn is likely to take, so the map can show
//! which sessions will be busy for a while. Each new prompt is sized once by
//! Claude Code run headless on a small model, shown this project's recent
//! prompts and how long each really took (timed from the transcripts on
//! disk): the best evidence of how fast work goes here.
//!
//! The answer is a size, not a clock: quick (< 5 min), short (5–20),
//! medium (20–45) or long (45+). Past turns are timed from the prompt to
//! the agent's last reply, so time spent waiting on a question or a
//! permission dialog counts too, as it does for the person waiting.

use crate::transcript::Item;
use anyhow::{bail, Context, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::collections::HashMap;
use std::io::{BufRead, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant, SystemTime};
use tokio::io::AsyncWriteExt;
use tokio::sync::Semaphore;

/// How long the model gets to answer.
const TIMEOUT: Duration = Duration::from_secs(60);
/// How long a project's timed history is reused before it's read again.
const HISTORY_FOR: Duration = Duration::from_secs(10 * 60);
/// Transcripts read per project, newest first.
const HISTORY_FILES: usize = 80;
/// How much of the end of each transcript is read.
const TAIL_BYTES: u64 = 32 << 20;
/// A transcript written to this recently may be mid-turn.
const STILL_GOING: Duration = Duration::from_secs(10 * 60);
/// Past turns shown to the model as examples.
const EXAMPLES: usize = 40;
/// Prompts older than this aren't sized: the turn is long over, or the
/// session was left running and forgotten.
const FRESH_MS: i64 = 6 * 60 * 60 * 1000;
/// Estimates running at once.
static SLOTS: Semaphore = Semaphore::const_new(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    Quick,
    Short,
    Medium,
    Long,
}

impl Size {
    pub const ALL: [Size; 4] = [Size::Quick, Size::Short, Size::Medium, Size::Long];

    pub fn of_secs(secs: u32) -> Size {
        match secs {
            s if s < 5 * 60 => Size::Quick,
            s if s < 20 * 60 => Size::Short,
            s if s < 45 * 60 => Size::Medium,
            _ => Size::Long,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Size::Quick => "quick",
            Size::Short => "short",
            Size::Medium => "medium",
            Size::Long => "long",
        }
    }

    /// The first size word in the model's answer.
    fn parse(answer: &str) -> Option<Size> {
        let answer = answer.to_lowercase();
        answer
            .split(|c: char| !c.is_ascii_alphabetic())
            .find_map(|w| Size::ALL.into_iter().find(|s| s.word() == w))
    }
}

/// A past turn: the prompt, what the agent had said just before it, and
/// how long the agent then worked.
#[derive(Debug, Clone)]
pub struct Turn {
    pub prompt: String,
    pub before: Option<String>,
    /// Epoch ms the prompt was sent.
    pub at: i64,
    pub secs: u32,
}

/// What a new prompt is sized from.
pub struct Ask {
    pub project: String,
    pub branch: String,
    pub prompt: String,
    /// The agent's last reply before the prompt, which a short answer
    /// ("yes, build it") is about.
    pub before: Option<String>,
    /// The session's earlier prompts, oldest first.
    pub earlier: Vec<String>,
}

#[derive(Clone, Copy)]
enum Slot {
    Pending,
    Done(Size),
    Failed,
}

/// A project's timed turns, and when they were read.
type Read = (Instant, Arc<Vec<Turn>>);

/// Each session's estimate, for the prompt it was made for.
#[derive(Default)]
pub struct Estimator {
    /// Agent id → (the prompt's submit time, its estimate).
    slots: Mutex<HashMap<String, (i64, Slot)>>,
    /// Repo path → when read, and its timed turns.
    history: Mutex<HashMap<PathBuf, Read>>,
}

impl Estimator {
    /// The size estimated for the prompt sent at `prompt_at`, once known.
    pub fn get(&self, agent: &str, prompt_at: i64) -> Option<Size> {
        match self.slots.lock().get(agent) {
            Some(&(at, Slot::Done(size))) if at == prompt_at => Some(size),
            _ => None,
        }
    }

    /// Claims the estimate for this prompt: true once per prompt, and only
    /// for a recent one.
    pub fn claim(&self, agent: &str, prompt_at: i64, now: i64) -> bool {
        if now - prompt_at > FRESH_MS {
            return false;
        }
        let mut slots = self.slots.lock();
        if slots.get(agent).is_some_and(|&(at, _)| at == prompt_at) {
            return false;
        }
        slots.insert(agent.to_string(), (prompt_at, Slot::Pending));
        true
    }

    /// Sizes a claimed prompt and keeps the answer; false when it failed.
    pub async fn run(&self, agent: &str, prompt_at: i64, repo: &Path, worktrees: Vec<PathBuf>, ask: Ask) -> bool {
        let outcome = async {
            let _slot = SLOTS.acquire().await?;
            let history = self.history(repo, worktrees).await;
            estimate(&ask, &history, prompt_at).await
        }
        .await;
        let slot = match &outcome {
            Ok(size) => Slot::Done(*size),
            Err(e) => {
                tracing::warn!(agent, "estimating a turn failed: {e:#}");
                Slot::Failed
            }
        };
        let mut slots = self.slots.lock();
        if let Some(entry) = slots.get_mut(agent).filter(|(at, _)| *at == prompt_at) {
            entry.1 = slot;
        }
        outcome.is_ok()
    }

    pub fn forget(&self, agent: &str) {
        self.slots.lock().remove(agent);
    }

    /// The project's timed turns, read again every so often.
    pub async fn history(&self, repo: &Path, worktrees: Vec<PathBuf>) -> Arc<Vec<Turn>> {
        if let Some((read_at, turns)) = self.history.lock().get(repo) {
            if read_at.elapsed() < HISTORY_FOR {
                return Arc::clone(turns);
            }
        }
        let path = repo.to_path_buf();
        let turns = tokio::task::spawn_blocking(move || project_history(&path, &worktrees))
            .await
            .unwrap_or_default();
        let turns = Arc::new(turns);
        self.history.lock().insert(repo.to_path_buf(), (Instant::now(), Arc::clone(&turns)));
        turns
    }
}

/// Claude Code's folder name for a working directory under `projects/`.
fn slug(path: &Path) -> String {
    path.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// Every timed turn of a project: its main checkout's transcripts, and its
/// worktrees', the ones still there and the deleted ones nebula kept beside
/// it (`<repo>-worktrees/<branch>`). Oldest first.
pub fn project_history(repo: &Path, worktrees: &[PathBuf]) -> Vec<Turn> {
    let Some(projects) = nebula_core::paths::claude_config_dir().map(|d| d.join("projects")) else {
        return Vec::new();
    };
    let main = slug(repo);
    let beside = format!("{main}-worktrees-");
    let known: Vec<String> = worktrees.iter().map(|w| slug(w)).collect();
    let Ok(dirs) = std::fs::read_dir(&projects) else { return Vec::new() };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = dirs
        .flatten()
        .filter(|d| {
            let name = d.file_name().to_string_lossy().into_owned();
            name == main || name.starts_with(&beside) || known.contains(&name)
        })
        .filter_map(|d| std::fs::read_dir(d.path()).ok())
        .flat_map(|files| files.flatten())
        .filter(|f| f.path().extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|f| {
            let meta = f.metadata().ok()?;
            Some((meta.modified().ok()?, meta.len(), f.path()))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    let now = SystemTime::now();
    let mut turns: Vec<Turn> = files
        .iter()
        .take(HISTORY_FILES)
        .flat_map(|(modified, len, path)| {
            let mut turns = turns_of(path, *len, *modified).to_vec();
            // Written to lately: its last turn may still be going, and its
            // time so far would read as the whole of it.
            if now.duration_since(*modified).unwrap_or_default() < STILL_GOING {
                turns.pop();
            }
            turns
        })
        .collect();
    turns.sort_by_key(|t| t.at);
    turns
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    #[serde(default, rename = "isMeta")]
    meta: bool,
    #[serde(default, rename = "isSidechain")]
    sidechain: bool,
    #[serde(default, rename = "isCompactSummary")]
    compact_summary: bool,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    /// Left unparsed: tool calls and their output make most of a
    /// transcript, and only the text blocks are wanted.
    content: Option<Box<RawValue>>,
}

#[derive(Deserialize)]
struct Block {
    #[serde(rename = "type")]
    kind: Option<String>,
    text: Option<String>,
}

enum Content {
    Text(String),
    Blocks(Vec<Block>),
}

impl Content {
    fn of(raw: &RawValue) -> Option<Content> {
        let json = raw.get();
        if json.starts_with('"') {
            serde_json::from_str(json).ok().map(Content::Text)
        } else {
            serde_json::from_str(json).ok().map(Content::Blocks)
        }
    }
}

/// Each transcript's turns, as last read, with the size and time it had
/// then: a transcript that hasn't changed isn't read again.
static READ: LazyLock<Mutex<HashMap<PathBuf, (u64, SystemTime, Arc<Vec<Turn>>)>>> = LazyLock::new(Default::default);

fn turns_of(path: &Path, len: u64, modified: SystemTime) -> Arc<Vec<Turn>> {
    if let Some((l, m, turns)) = READ.lock().get(path) {
        if *l == len && *m == modified {
            return Arc::clone(turns);
        }
    }
    let turns = Arc::new(timed_turns(path));
    READ.lock().insert(path.to_path_buf(), (len, modified, Arc::clone(&turns)));
    turns
}

/// A transcript's turns, each timed from the prompt to the agent's last
/// message before the next prompt. Only its last few megabytes are read:
/// a long session's transcript runs to hundreds.
pub fn timed_turns(path: &Path) -> Vec<Turn> {
    let Ok(mut file) = std::fs::File::open(path) else { return Vec::new() };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let skip = len.saturating_sub(TAIL_BYTES);
    if skip > 0 && file.seek(SeekFrom::Start(skip)).is_err() {
        return Vec::new();
    }
    let mut lines = std::io::BufReader::new(file).split(b'\n').map_while(Result::ok);
    if skip > 0 {
        lines.next(); // Begun partway through.
    }
    let mut turns = Vec::new();
    let mut open: Option<(String, Option<String>, i64)> = None;
    let mut last_reply: Option<String> = None;
    let mut last_at: Option<i64> = None;
    let close = |open: &mut Option<(String, Option<String>, i64)>, last_at: Option<i64>, turns: &mut Vec<Turn>| {
        if let (Some((prompt, before, at)), Some(end)) = (open.take(), last_at) {
            if end >= at {
                turns.push(Turn { prompt, before, at, secs: ((end - at) / 1000) as u32 });
            }
        }
    };
    for line in lines {
        let Ok(entry) = serde_json::from_slice::<Line>(&line) else { continue };
        if entry.sidechain {
            continue;
        }
        let user = match entry.kind.as_deref() {
            Some("user") => true,
            Some("assistant") => false,
            _ => continue,
        };
        let Some(at) = entry.timestamp.as_deref().and_then(epoch_ms) else { continue };
        let content = entry.message.and_then(|m| m.content).and_then(|raw| Content::of(&raw));
        if user {
            if entry.meta || entry.compact_summary {
                continue;
            }
            if let Some(prompt) = content.and_then(prompt_text) {
                close(&mut open, last_at, &mut turns);
                open = Some((prompt, last_reply.clone(), at));
                last_at = None;
            }
        } else {
            if let Some(text) = content.and_then(reply_text) {
                last_reply = Some(text);
            }
            if open.is_some() {
                last_at = Some(at);
            }
        }
    }
    close(&mut open, last_at, &mut turns);
    turns
}

fn texts(blocks: Vec<Block>) -> String {
    blocks
        .into_iter()
        .filter(|b| b.kind.as_deref() == Some("text"))
        .filter_map(|b| b.text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A user entry's text, when it's something typed: not a tool result, a
/// slash command's bookkeeping (`<command-name>…`) or a harness note.
fn prompt_text(content: Content) -> Option<String> {
    let text = match content {
        Content::Text(s) => s,
        Content::Blocks(blocks) => {
            if blocks.iter().any(|b| b.kind.as_deref() == Some("tool_result")) {
                return None;
            }
            texts(blocks)
        }
    };
    let text = text.trim();
    if text.is_empty() || text.starts_with('<') || text.starts_with("[Request interrupted") {
        return None;
    }
    Some(text.to_string())
}

fn reply_text(content: Content) -> Option<String> {
    let Content::Blocks(blocks) = content else { return None };
    let text = texts(blocks);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// `2026-12-15T03:12:45.123Z` as epoch ms.
pub(crate) fn epoch_ms(stamp: &str) -> Option<i64> {
    let b = stamp.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[10] != b'T' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| stamp.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, min, s) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let ms = match stamp.get(19..20) {
        Some(".") => {
            let frac: String = stamp[20..].chars().take_while(char::is_ascii_digit).take(3).collect();
            format!("{frac:0<3}").parse::<i64>().ok()?
        }
        _ => 0,
    };
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + min) * 60_000 + s * 1000 + ms)
}

/// The prompt nebula clipped to `line`, as the transcript has it in full,
/// and the agent's last reply before it. A prompt not in the transcript yet
/// (it trails nebula by a moment) gets the last reply there is.
pub fn prompt_in(items: &[Item], line: &str) -> (Option<String>, Option<String>) {
    let squash = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    let head: String = squash(line).trim_end_matches('…').chars().take(60).collect();
    let at = items.iter().rposition(|item| matches!(item, Item::User { text, .. } if squash(text).starts_with(&head)));
    let reply = |end: usize| {
        items[..end].iter().rev().find_map(|item| match item {
            Item::Assistant { text, .. } => Some(text.clone()),
            _ => None,
        })
    };
    match at {
        Some(i) => match &items[i] {
            Item::User { text, .. } => (Some(text.clone()), reply(i)),
            _ => unreachable!(),
        },
        None => (None, reply(items.len())),
    }
}

const SYSTEM: &str = "You estimate how long an AI coding agent (Claude Code) will take to finish what a developer just asked it, so they can plan around it. The time runs from their message to the agent's final reply, with all its reading, editing, builds and tests in between.

Answer with exactly one word:
quick: under 5 minutes
short: 5 to 20 minutes
medium: 20 to 45 minutes
long: over 45 minutes

The input shows this developer's recent messages in the same project and how long each really took. They are your best evidence, better than your own sense of how big a task sounds: agents are often much faster, or slower, than the task suggests, and the pace differs from project to project. Find the past messages most like the new one and go with how long those took. When nothing is much like it, go with the sizes most common here.

A short reply such as \"yes\", \"go ahead\" or \"1\" takes as long as the work it agrees to, so read what the agent said just before it. Reply with the word only.";

/// The model's input: the project's timed history, then the new message.
pub fn describe(ask: &Ask, history: &[Turn], before_ms: i64) -> String {
    // The transcript can record the prompt a moment before nebula does.
    let past: Vec<&Turn> = history.iter().filter(|t| t.at < before_ms - 10_000).collect();
    let mut out = format!("Project: {} (branch {})\n\n", ask.project, ask.branch);
    if past.is_empty() {
        out.push_str("No earlier messages in this project are on record.\n\n");
    } else {
        let mut counts = [0usize; 4];
        for t in &past {
            counts[Size::of_secs(t.secs) as usize] += 1;
        }
        out.push_str(&format!(
            "Of the {} earlier messages on record here: {} quick, {} short, {} medium, {} long.\n\n",
            past.len(),
            counts[0],
            counts[1],
            counts[2],
            counts[3]
        ));
        out.push_str("Recent messages, oldest first, with how long each took:\n");
        for t in past.iter().rev().take(EXAMPLES).rev() {
            out.push_str(&format!("- [{}] {}\n", took(t.secs), one_line(&t.prompt, 220)));
        }
        out.push('\n');
    }
    if !ask.earlier.is_empty() {
        out.push_str("Earlier messages in this same session, oldest first:\n");
        for p in &ask.earlier {
            out.push_str(&format!("- {}\n", one_line(p, 220)));
        }
        out.push('\n');
    }
    if let Some(before) = &ask.before {
        out.push_str(&format!("What the agent said just before the new message:\n{}\n\n", clip_chars(before, 1500)));
    }
    out.push_str(&format!("The new message:\n{}\n", clip_chars(&ask.prompt, 4000)));
    out
}

fn took(secs: u32) -> String {
    let size = Size::of_secs(secs).word();
    if secs < 60 {
        format!("{size}, {secs}s")
    } else {
        format!("{size}, {} min", secs / 60)
    }
}

fn one_line(text: &str, max: usize) -> String {
    clip_chars(&text.split_whitespace().collect::<Vec<_>>().join(" "), max)
}

fn clip_chars(text: &str, max: usize) -> String {
    crate::transcript::clip(text.trim(), max)
}

/// `$NEBULA_REMOTE_ESTIMATE_MODEL`, else Haiku: an answer in a couple of
/// seconds, for next to nothing.
fn model() -> String {
    std::env::var("NEBULA_REMOTE_ESTIMATE_MODEL")
        .ok()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| "haiku".into())
}

/// Asks the model to size `ask`, shown only the history from before
/// `before_ms`.
pub async fn estimate(ask: &Ask, history: &[Turn], before_ms: i64) -> Result<Size> {
    let claude = crate::diagram::claude_command();
    // No tools, settings or MCP servers: it only reads what it's given, and
    // a folder of its own keeps any project's CLAUDE.md and hooks out.
    let dir = std::env::temp_dir();
    let mut child = tokio::process::Command::new(&claude)
        .args(["-p", "--model", &model(), "--system-prompt", SYSTEM])
        .args(["--tools", "", "--setting-sources", "", "--strict-mcp-config"])
        .args(["--no-session-persistence", "--output-format", "text"])
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("starting Claude Code (is `claude` on the service's PATH? set NEBULA_REMOTE_CLAUDE)")?;
    let input = describe(ask, history, before_ms);
    let mut stdin = child.stdin.take().context("no stdin")?;
    let writing = tokio::spawn(async move {
        let _ = stdin.write_all(input.as_bytes()).await;
    });
    let out = tokio::time::timeout(TIMEOUT, child.wait_with_output())
        .await
        .context("Claude took too long")?
        .context("running Claude Code")?;
    writing.abort();
    let said = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let reason = [err.trim(), said.trim()].into_iter().find(|s| !s.is_empty()).unwrap_or("no reason given");
        bail!("Claude Code failed: {}", clip_chars(reason, 500));
    }
    Size::parse(&said).with_context(|| format!("no size in the answer: {}", clip_chars(&said, 200)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_timestamps() {
        assert_eq!(epoch_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch_ms("1970-01-02T00:00:01.5Z"), Some(86_401_500));
        assert_eq!(epoch_ms("2026-12-15T03:12:45.123Z"), Some(1_797_304_365_123));
    }

    #[test]
    fn sizes() {
        assert_eq!(Size::of_secs(30), Size::Quick);
        assert_eq!(Size::of_secs(6 * 60), Size::Short);
        assert_eq!(Size::of_secs(30 * 60), Size::Medium);
        assert_eq!(Size::of_secs(3 * 3600), Size::Long);
        assert_eq!(Size::parse("Medium."), Some(Size::Medium));
        assert_eq!(Size::parse("I'd say long"), Some(Size::Long));
        assert_eq!(Size::parse("no idea"), None);
    }

    #[test]
    fn times_turns_from_prompt_to_last_reply() {
        let dir = std::env::temp_dir().join(format!("estimate-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        let lines = [
            r#"{"type":"user","timestamp":"2026-01-01T00:00:00Z","message":{"content":"fix the build"}}"#,
            r#"{"type":"assistant","timestamp":"2026-01-01T00:01:00Z","message":{"content":[{"type":"tool_use","name":"Bash"}]}}"#,
            r#"{"type":"user","timestamp":"2026-01-01T00:01:05Z","message":{"content":[{"type":"tool_result","content":"ok"}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-01-01T00:07:00Z","message":{"content":[{"type":"text","text":"Fixed. Want me to add a test?"}]}}"#,
            r#"{"type":"user","timestamp":"2026-01-01T00:09:00Z","message":{"content":"<command-name>/clear</command-name>"}}"#,
            r#"{"type":"user","timestamp":"2026-01-01T00:10:00Z","message":{"content":"yes"}}"#,
            r#"{"type":"assistant","timestamp":"2026-01-01T00:10:40Z","message":{"content":[{"type":"text","text":"Added."}]}}"#,
        ];
        std::fs::write(&path, lines.join("\n")).unwrap();
        let turns = timed_turns(&path);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(turns.len(), 2);
        assert_eq!((turns[0].prompt.as_str(), turns[0].secs), ("fix the build", 420));
        assert_eq!(turns[1].prompt, "yes");
        assert_eq!(turns[1].secs, 40);
        assert_eq!(turns[1].before.as_deref(), Some("Fixed. Want me to add a test?"));
    }
}
