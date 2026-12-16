//! Conversations about a worktree's code, in line with it: findings an
//! agent files while it reviews (`nebula-remote review comment`), questions
//! the user asks about some lines, and the replies back and forth. The
//! code view shows each as a thread under its lines. Kept on the PC beside
//! the drafted review; nothing here is ever posted to GitHub.
//!
//! The agent writes with the CLI and the phone through the API, both into
//! the same file, so every change takes the file's lock.

use crate::config::{data_dir, now_ms, write_private};
use crate::daemon;
use crate::screen::Conflict;
use anyhow::{bail, Context, Result};
use nebula_core::{Agent, Worktree};
use serde::{Deserialize, Serialize};
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};

/// Starts every message the agent gets about a thread.
pub const TAG: &str = "[code review]";

const MAX_BODY_BYTES: usize = 32 * 1024;
const MAX_QUOTE_LINES: usize = 200;
const MAX_TITLE_CHARS: usize = 120;
const MAX_THREADS: usize = 400;
const MAX_MESSAGES: usize = 200;
const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;

pub const SEVERITIES: [&str; 5] = ["high", "medium", "low", "nit", "question"];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Discussion {
    #[serde(default)]
    pub threads: Vec<Thread>,
    /// Goes up with every change, for the code view to see one cheaply.
    #[serde(default)]
    pub version: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    /// Relative to the worktree, with forward slashes.
    pub path: String,
    /// First and last line, from 1; both 0 for the file as a whole.
    pub start: u32,
    pub end: u32,
    /// Those lines as they read when the thread began: how the code view
    /// finds them again after the file changes.
    #[serde(default)]
    pub quote: String,
    /// high, medium, low, nit or question, for an agent's finding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub resolved: bool,
    /// The session that answers it: the one that filed it, or the one the
    /// user's question went to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The session started to fix it, from the thread's Fix it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixer: Option<String>,
    pub at: i64,
    pub messages: Vec<Message>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Author {
    Agent,
    You,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub from: Author,
    /// Markdown.
    pub body: String,
    pub at: i64,
    /// The session that wrote it, for an agent's message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

impl Thread {
    /// "src/a.rs lines 12–18", or "src/a.rs (the whole file)".
    pub fn place(&self) -> String {
        match (self.start, self.end) {
            (0, _) => format!("{} (the whole file)", self.path),
            (s, e) if s == e => format!("{} line {s}", self.path),
            (s, e) => format!("{} lines {s}–{e}", self.path),
        }
    }

    /// Its last word is the user's: the agent owes an answer.
    pub fn waiting(&self) -> bool {
        self.messages.last().is_some_and(|m| m.from == Author::You)
    }
}

// -- the file --

fn safe_worktree(id: &str) -> Result<()> {
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(Conflict("bad worktree id".into()).into());
    }
    Ok(())
}

fn dir() -> PathBuf {
    data_dir().join("discussions")
}

fn file_path(worktree: &str) -> Result<PathBuf> {
    safe_worktree(worktree)?;
    Ok(dir().join(format!("{worktree}.json")))
}

/// The worktree's threads, oldest first.
pub fn load(worktree: &str) -> Result<Discussion> {
    let path = file_path(worktree)?;
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("reading {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Discussion::default()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Changes the worktree's threads under the file's lock, so the agent's
/// CLI and the server never write over each other.
pub fn modify<T>(worktree: &str, change: impl FnOnce(&mut Discussion) -> Result<T>) -> Result<T> {
    let path = file_path(worktree)?;
    std::fs::create_dir_all(dir())?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))
        .context("opening the discussion's lock")?;
    lock.lock().context("locking the discussion")?;
    let mut d = load(worktree)?;
    let out = change(&mut d)?;
    // Kept even with no threads left, so the version only ever goes up and
    // the code view never mistakes new threads for ones it has seen.
    d.version += 1;
    let bytes = serde_json::to_vec(&d)?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(Conflict("this worktree's review threads are too big: delete some resolved ones".into()).into());
    }
    write_private(&path, &bytes)?;
    Ok(out)
}

fn new_id(taken: impl Fn(&str) -> bool) -> String {
    loop {
        let mut bytes = [0u8; 3];
        rand::fill(&mut bytes);
        let id = format!("t{}", hex::encode(bytes));
        if !taken(&id) {
            return id;
        }
    }
}

fn message_id() -> String {
    let mut bytes = [0u8; 4];
    rand::fill(&mut bytes);
    hex::encode(bytes)
}

fn clean_body(body: &str) -> Result<String> {
    let body = body.trim();
    if body.is_empty() {
        return Err(Conflict("the message is empty".into()).into());
    }
    if body.len() > MAX_BODY_BYTES {
        return Err(Conflict(format!("the message is too long (over {} KB)", MAX_BODY_BYTES / 1024)).into());
    }
    Ok(body.to_string())
}

fn clean_severity(severity: Option<&str>) -> Result<Option<String>> {
    let Some(s) = severity.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if !SEVERITIES.contains(&s.as_str()) {
        bail!("severity is one of {}", SEVERITIES.join(", "));
    }
    Ok(Some(s))
}

fn clean_title(title: Option<&str>) -> Option<String> {
    let t = title?.split_whitespace().collect::<Vec<_>>().join(" ");
    (!t.is_empty()).then(|| t.chars().take(MAX_TITLE_CHARS).collect())
}

/// A new thread's place and opening message.
pub struct Opening {
    pub path: String,
    pub start: u32,
    pub end: u32,
    pub quote: String,
    pub severity: Option<String>,
    pub title: Option<String>,
    pub from: Author,
    pub agent: Option<String>,
    pub body: String,
}

/// Starts a thread; returns it.
pub fn open(worktree: &str, o: Opening) -> Result<Thread> {
    let body = clean_body(&o.body)?;
    let severity = clean_severity(o.severity.as_deref())?;
    let (start, end) = if o.start == 0 { (0, 0) } else { (o.start, o.end.max(o.start)) };
    if o.path.trim().is_empty() || o.path.contains('\0') {
        return Err(Conflict("which file is it about?".into()).into());
    }
    let quote = o.quote.lines().take(MAX_QUOTE_LINES).collect::<Vec<_>>().join("\n");
    modify(worktree, |d| {
        if d.threads.len() >= MAX_THREADS {
            return Err(Conflict("this worktree has too many review threads: delete some resolved ones".into()).into());
        }
        let at = now_ms();
        let thread = Thread {
            id: new_id(|id| d.threads.iter().any(|t| t.id == id)),
            path: o.path,
            start,
            end,
            quote,
            severity,
            title: clean_title(o.title.as_deref()),
            resolved: false,
            agent: o.agent.clone(),
            fixer: None,
            at,
            messages: vec![Message {
                id: message_id(),
                from: o.from,
                body,
                at,
                agent: if o.from == Author::Agent { o.agent } else { None },
            }],
        };
        d.threads.push(thread.clone());
        Ok(thread)
    })
}

fn find<'a>(d: &'a mut Discussion, id: &str) -> Result<&'a mut Thread> {
    d.threads
        .iter_mut()
        .find(|t| t.id == id)
        .ok_or_else(|| Conflict(format!("no review thread {id:?} in this worktree")).into())
}

/// Adds a message to a thread; returns the thread as it is now. A reply
/// reopens a resolved thread.
pub fn reply(worktree: &str, thread: &str, from: Author, agent: Option<String>, body: &str) -> Result<Thread> {
    let body = clean_body(body)?;
    modify(worktree, |d| {
        let t = find(d, thread)?;
        if t.messages.len() >= MAX_MESSAGES {
            return Err(Conflict("this thread is too long: start a new one".into()).into());
        }
        t.messages.push(Message { id: message_id(), from, body, at: now_ms(), agent: agent.clone() });
        t.resolved = false;
        if from == Author::Agent && agent.is_some() {
            t.agent = agent;
        }
        Ok(t.clone())
    })
}

/// Takes a message back out: one the agent never got.
pub fn unsend(worktree: &str, thread: &str, message: &str) -> Result<()> {
    modify(worktree, |d| {
        if let Ok(t) = find(d, thread) {
            t.messages.retain(|m| m.id != message);
        }
        d.threads.retain(|t| !t.messages.is_empty());
        Ok(())
    })
}

/// Sets who answers a thread from now on.
pub fn assign(worktree: &str, thread: &str, agent: &str) -> Result<()> {
    modify(worktree, |d| {
        find(d, thread)?.agent = Some(agent.to_string());
        Ok(())
    })
}

/// Hands a thread to the session started to fix it: it answers from now on.
pub fn hand_to_fixer(worktree: &str, thread: &str, agent: &str) -> Result<Thread> {
    modify(worktree, |d| {
        let t = find(d, thread)?;
        t.agent = Some(agent.to_string());
        t.fixer = Some(agent.to_string());
        Ok(t.clone())
    })
}

pub fn resolve(worktree: &str, thread: &str, resolved: bool) -> Result<()> {
    modify(worktree, |d| {
        find(d, thread)?.resolved = resolved;
        Ok(())
    })
}

pub fn remove(worktree: &str, thread: &str) -> Result<()> {
    modify(worktree, |d| {
        d.threads.retain(|t| t.id != thread);
        Ok(())
    })
}

/// Deletes the resolved threads, or every one.
pub fn clear(worktree: &str, resolved_only: bool) -> Result<()> {
    modify(worktree, |d| {
        d.threads.retain(|t| resolved_only && !t.resolved);
        Ok(())
    })
}

// -- what the agent is told --

const FENCE: &str = "```";

fn quoted(text: &str) -> String {
    text.lines().map(|l| if l.is_empty() { ">".to_string() } else { format!("> {l}") }).collect::<Vec<_>>().join("\n")
}

fn code(thread: &Thread) -> Option<String> {
    if thread.start == 0 || thread.quote.trim().is_empty() {
        return None;
    }
    let lines: Vec<&str> = thread.quote.lines().collect();
    let shown = if lines.len() > 24 {
        let mut cut = lines[..18].join("\n");
        cut.push_str(&format!("\n… {} more lines", lines.len() - 18));
        cut
    } else {
        thread.quote.clone()
    };
    let fence = if shown.contains(FENCE) { "~~~~" } else { FENCE };
    Some(format!("{fence}\n{shown}\n{fence}"))
}

fn how_to_answer(thread: &Thread) -> String {
    format!(
        "Answer in that thread, so it shows under the code in nebula-remote's code view (Markdown is fine):\n\n\
         nebula-remote review reply {id} <<'EOF'\nyour answer\nEOF\n\n\
         `nebula-remote review show {id}` prints the whole thread. Don't post anything to GitHub.",
        id = thread.id
    )
}

/// The message that takes the user's reply to the agent.
pub fn reply_message(thread: &Thread, body: &str) -> String {
    let about = match (&thread.title, thread.messages.first()) {
        (Some(title), Some(first)) if first.from == Author::Agent => format!(", on your finding “{title}”"),
        (None, Some(first)) if first.from == Author::Agent => ", on your finding".to_string(),
        _ => String::new(),
    };
    let mut out = format!("{TAG} The user replied in thread {} ({}{about}):\n\n{}", thread.id, thread.place(), quoted(body.trim()));
    if let Some(code) = code(thread) {
        out.push_str(&format!("\n\nThe code it's on:\n{code}"));
    }
    out.push_str("\n\n");
    out.push_str(&how_to_answer(thread));
    out
}

/// The message that takes the user's question about some code to the agent.
pub fn question_message(thread: &Thread) -> String {
    let body = thread.messages.first().map_or("", |m| m.body.as_str());
    let mut out = format!("{TAG} The user asks about {} (thread {}):", thread.place(), thread.id);
    if let Some(code) = code(thread) {
        out.push_str(&format!("\n{code}"));
    }
    out.push_str(&format!("\n\n{}\n\n{}", quoted(body.trim()), how_to_answer(thread)));
    out
}

/// What a fix's first prompt quotes of the thread, at most: the session
/// reads the rest with `review show`.
const FIX_CONVERSATION_BYTES: usize = 10 * 1024;

/// The first prompt of a session started to fix a thread: the finding, the
/// code it's on, what's been said about it, and how to report back.
/// `note` is what the user added for it.
pub fn fix_message(thread: &Thread, note: Option<&str>) -> String {
    let what = match (thread.messages.first().map(|m| m.from), &thread.severity) {
        (Some(Author::You), _) => "a point the user raised in review".to_string(),
        (_, Some(severity)) => format!("a {severity}-severity review finding"),
        _ => "a review finding".to_string(),
    };
    let mut out = format!("{TAG} Fix {what} on this branch: thread {} on {}.", thread.id, thread.place());
    if let Some(title) = &thread.title {
        out.push_str(&format!("\n\n**{title}**"));
    }
    if let Some(code) = code(thread) {
        out.push_str(&format!("\n\nThe code it's on, as it read when the thread began (it may have moved since):\n{code}"));
    }

    // The opening message and the latest ones, as many as fit.
    let said: Vec<String> = thread
        .messages
        .iter()
        .map(|m| {
            let who = if m.from == Author::You { "The user" } else { "The reviewer" };
            format!("{who}:\n{}", quoted(m.body.trim()))
        })
        .collect();
    if let Some((first, rest)) = said.split_first() {
        let mut kept: Vec<&String> = Vec::new();
        let mut size = first.len();
        for m in rest.iter().rev() {
            if size + m.len() > FIX_CONVERSATION_BYTES {
                break;
            }
            size += m.len();
            kept.push(m);
        }
        out.push_str("\n\nThe thread so far:\n\n");
        out.push_str(first);
        let skipped = rest.len() - kept.len();
        if skipped > 0 {
            out.push_str(&format!("\n\n… {skipped} more messages (`nebula-remote review show {}` has them)", thread.id));
        }
        for m in kept.into_iter().rev() {
            out.push_str("\n\n");
            out.push_str(m);
        }
    }
    if let Some(note) = note.map(str::trim).filter(|n| !n.is_empty()) {
        out.push_str(&format!("\n\nThe user's instructions for this fix:\n{}", quoted(note)));
    }
    out.push_str(&format!(
        "\n\nMake the fix here, in this worktree, keeping to this one finding. When it's done, say in the thread what you \
         changed (Markdown is fine), then resolve it:\n\n\
         nebula-remote review reply {id} <<'EOF'\nwhat you changed\nEOF\n\
         nebula-remote review resolve {id}\n\n\
         If you find it shouldn't change, or you need the user to decide, say why in the thread and leave it open. \
         Don't post anything to GitHub.",
        id = thread.id
    ));
    out
}

/// The session a thread's messages go to: the one on it while it's still
/// around, else `preferred`, else the worktree's most recently active.
pub fn recipient<'a>(thread: Option<&Thread>, preferred: Option<&str>, agents: &'a [Agent]) -> Option<&'a Agent> {
    let live = |id: &str| agents.iter().find(|a| a.id.as_str() == id && !a.archived);
    thread
        .and_then(|t| t.agent.as_deref())
        .and_then(live)
        .or_else(|| preferred.and_then(live))
        .or_else(|| agents.iter().filter(|a| !a.archived).max_by_key(|a| a.status_changed_at))
}

// -- the CLI the agent runs --

/// Where a CLI call is: the worktree, and the session running it.
pub struct Caller {
    pub worktree: Worktree,
    pub agent: Option<String>,
}

/// The worktree a CLI call acts on: `--worktree`, else the calling
/// session's, else the one it runs in.
pub async fn caller(explicit: Option<&str>) -> Result<Caller> {
    let (_, worktrees, agents) = daemon::snapshot().await?;
    let agent = nebula_core::env::non_empty(nebula_core::env::AGENT_ID);
    if let Some(id) = explicit {
        let w = worktrees.into_iter().find(|w| w.id.as_str() == id).with_context(|| format!("no worktree {id:?}"))?;
        return Ok(Caller { worktree: w, agent });
    }
    let of_agent = agent
        .as_deref()
        .and_then(|id| agents.iter().find(|a| a.id.as_str() == id))
        .and_then(|a| worktrees.iter().find(|w| w.id == a.worktree_id));
    if let Some(w) = of_agent {
        return Ok(Caller { worktree: w.clone(), agent });
    }
    let cwd = std::env::current_dir()?;
    let w = worktrees
        .iter()
        .filter(|w| cwd.starts_with(&w.path))
        .max_by_key(|w| w.path.components().count())
        .context("run this from a nebula session, or inside one of nebula's worktrees (or pass --worktree)")?;
    Ok(Caller { worktree: w.clone(), agent })
}

/// `12`, `12-18`, `12..18` or `12:18`.
fn parse_lines(raw: &str) -> Result<(u32, u32)> {
    let raw = raw.trim();
    let (a, b) = raw
        .split_once("..")
        .or_else(|| raw.split_once('-'))
        .or_else(|| raw.split_once(':'))
        .or_else(|| raw.split_once('–'))
        .unwrap_or((raw, raw));
    let a: u32 = a.trim().parse().with_context(|| format!("{raw:?} isn't a line or a range like 12-18"))?;
    let b: u32 = b.trim().parse().with_context(|| format!("{raw:?} isn't a line or a range like 12-18"))?;
    if a == 0 || b == 0 {
        bail!("lines count from 1");
    }
    Ok((a.min(b), a.max(b)))
}

/// `src/a.rs:12-18` split into the path and its lines.
fn split_place(file: &str) -> (&str, Option<&str>) {
    match file.rsplit_once(':') {
        Some((path, lines)) if !path.is_empty() && lines.chars().next().is_some_and(|c| c.is_ascii_digit()) => (path, Some(lines)),
        _ => (file, None),
    }
}

/// The path as the worktree knows it: relative, with forward slashes.
fn worktree_path(root: &Path, file: &str) -> Result<String> {
    let given = Path::new(file);
    let root_real = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let rel: PathBuf = if given.is_absolute() {
        given
            .strip_prefix(root)
            .or_else(|_| given.strip_prefix(&root_real))
            .map(Path::to_path_buf)
            .map_err(|_| anyhow::anyhow!("{file} isn't in this worktree ({})", root.display()))?
    } else {
        // From a folder inside the worktree, a path may be relative to it.
        let cwd = std::env::current_dir().ok();
        let from_cwd = cwd
            .as_deref()
            .filter(|c| *c != root && c.starts_with(root))
            .map(|c| c.join(given))
            .filter(|p| p.exists() && !root.join(given).exists());
        match from_cwd {
            Some(full) => full.strip_prefix(root).map(Path::to_path_buf).unwrap_or_else(|_| given.to_path_buf()),
            None => given.to_path_buf(),
        }
    };
    let mut parts = Vec::new();
    for c in rel.components() {
        match c {
            std::path::Component::Normal(p) => parts.push(p.to_string_lossy().into_owned()),
            std::path::Component::CurDir => {}
            _ => bail!("{file} isn't a path inside the worktree"),
        }
    }
    if parts.is_empty() || parts[0] == ".git" {
        bail!("{file} isn't a file in the worktree");
    }
    Ok(parts.join("/"))
}

/// The message: the words given, else what's piped in.
fn body_text(words: &[String]) -> Result<String> {
    let joined = words.join(" ");
    if !joined.trim().is_empty() && joined.trim() != "-" {
        return Ok(joined);
    }
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        bail!("give the message as arguments, or pipe it in (a heredoc: <<'EOF' … EOF)");
    }
    let mut text = String::new();
    stdin.lock().read_to_string(&mut text)?;
    if text.trim().is_empty() {
        bail!("the message is empty");
    }
    Ok(text)
}

pub struct NewFinding {
    pub file: String,
    pub lines: Option<String>,
    pub severity: Option<String>,
    pub title: Option<String>,
    pub body: Vec<String>,
}

/// `nebula-remote review comment`.
pub async fn comment_cli(worktree: Option<&str>, f: NewFinding) -> Result<()> {
    let caller = caller(worktree).await?;
    let root = &caller.worktree.path;
    let (file, inline) = split_place(&f.file);
    let path = worktree_path(root, file)?;
    let (start, end) = match f.lines.as_deref().or(inline) {
        Some(l) if l.trim() != "0" => parse_lines(l)?,
        _ => (0, 0),
    };
    let full = root.join(&path);
    let quote = if start == 0 {
        String::new()
    } else {
        let text = std::fs::read(&full)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .with_context(|| format!("{path} isn't on disk in this worktree: comment on the file as a whole (no lines), or on lines of the new code"))?;
        let lines: Vec<&str> = text.split('\n').collect();
        let count = if text.ends_with('\n') { lines.len() - 1 } else { lines.len() };
        if end as usize > count {
            bail!("{path} has {count} lines; line {end} isn't in it (line numbers are for the file as it is on disk now)");
        }
        lines[start as usize - 1..end as usize].join("\n")
    };
    let thread = open(
        caller.worktree.id.as_str(),
        Opening {
            path,
            start,
            end,
            quote,
            severity: f.severity,
            title: f.title,
            from: Author::Agent,
            agent: caller.agent,
            body: body_text(&f.body)?,
        },
    )?;
    println!("filed {} on {}", thread.id, thread.place());
    Ok(())
}

/// `nebula-remote review reply`.
pub async fn reply_cli(worktree: Option<&str>, thread: &str, body: &[String]) -> Result<()> {
    let caller = caller(worktree).await?;
    let t = reply(caller.worktree.id.as_str(), thread, Author::Agent, caller.agent, &body_text(body)?)?;
    println!("replied in {} ({})", t.id, t.place());
    Ok(())
}

/// `nebula-remote review resolve`.
pub async fn resolve_cli(worktree: Option<&str>, thread: &str, reopen: bool) -> Result<()> {
    let caller = caller(worktree).await?;
    resolve(caller.worktree.id.as_str(), thread, !reopen)?;
    println!("{} {thread}", if reopen { "reopened" } else { "resolved" });
    Ok(())
}

/// `nebula-remote review list`.
pub async fn list_cli(worktree: Option<&str>, all: bool, json: bool) -> Result<()> {
    let caller = caller(worktree).await?;
    let d = load(caller.worktree.id.as_str())?;
    let threads: Vec<&Thread> = d.threads.iter().filter(|t| all || !t.resolved).collect();
    if json {
        println!("{}", serde_json::to_string_pretty(&threads)?);
        return Ok(());
    }
    if threads.is_empty() {
        println!("no {}review threads on {}", if all { "" } else { "open " }, caller.worktree.branch);
        return Ok(());
    }
    for t in threads {
        let severity = t.severity.as_deref().map(|s| format!("[{s}] ")).unwrap_or_default();
        let headline = t
            .title
            .clone()
            .or_else(|| t.messages.first().map(|m| m.body.lines().next().unwrap_or_default().to_string()))
            .unwrap_or_default();
        let mut flags = Vec::new();
        if t.resolved {
            flags.push("resolved");
        }
        if t.waiting() {
            flags.push("the user is waiting for your answer");
        }
        let flags = if flags.is_empty() { String::new() } else { format!("  ({})", flags.join(", ")) };
        println!("{}  {severity}{}  {}{flags}", t.id, t.place(), clip(&headline, 90));
    }
    Ok(())
}

/// `nebula-remote review show`.
pub async fn show_cli(worktree: Option<&str>, thread: &str) -> Result<()> {
    let caller = caller(worktree).await?;
    let d = load(caller.worktree.id.as_str())?;
    let t = d.threads.iter().find(|t| t.id == thread).with_context(|| format!("no review thread {thread:?} here"))?;
    let severity = t.severity.as_deref().map(|s| format!(" [{s}]")).unwrap_or_default();
    println!("Thread {}{severity} on {}{}", t.id, t.place(), if t.resolved { " (resolved)" } else { "" });
    if let Some(title) = &t.title {
        println!("{title}");
    }
    if let Some(code) = code(t) {
        println!("\n{code}");
    }
    for m in &t.messages {
        let who = match m.from {
            Author::Agent => "Agent",
            Author::You => "User",
        };
        println!("\n— {who}:\n{}", m.body);
    }
    if t.waiting() {
        println!("\n(The user is waiting for your answer: nebula-remote review reply {} …)", t.id);
    }
    Ok(())
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lines_and_places() {
        assert_eq!(parse_lines("12").unwrap(), (12, 12));
        assert_eq!(parse_lines("12-18").unwrap(), (12, 18));
        assert_eq!(parse_lines("18..12").unwrap(), (12, 18));
        assert_eq!(parse_lines(" 3:4 ").unwrap(), (3, 4));
        assert!(parse_lines("0").is_err());
        assert!(parse_lines("a-b").is_err());
        assert_eq!(split_place("src/a.rs:12-18"), ("src/a.rs", Some("12-18")));
        assert_eq!(split_place("src/a.rs"), ("src/a.rs", None));
        assert_eq!(split_place("C:x"), ("C:x", None));
    }

    #[test]
    fn paths_stay_in_the_worktree() {
        let root = Path::new("/nowhere/wt");
        assert_eq!(worktree_path(root, "src/a.rs").unwrap(), "src/a.rs");
        assert_eq!(worktree_path(root, "./src/a.rs").unwrap(), "src/a.rs");
        assert_eq!(worktree_path(root, "/nowhere/wt/src/a.rs").unwrap(), "src/a.rs");
        for bad in ["../x", "/etc/passwd", ".git/config", "a/../../x"] {
            assert!(worktree_path(root, bad).is_err(), "{bad}");
        }
    }

    fn thread(first: Author) -> Thread {
        Thread {
            id: "t1a2b3c".into(),
            path: "src/a.rs".into(),
            start: 3,
            end: 4,
            quote: "let x = y.unwrap();\nx + 1".into(),
            severity: Some("high".into()),
            title: Some("Panics on empty input".into()),
            resolved: false,
            agent: Some("A1".into()),
            fixer: None,
            at: 0,
            messages: vec![Message { id: "m".into(), from: first, body: "Why unwrap?".into(), at: 0, agent: None }],
        }
    }

    #[test]
    fn tells_the_agent_where_and_how_to_answer() {
        let msg = reply_message(&thread(Author::Agent), "Is that\nreachable?");
        assert!(msg.starts_with("[code review] The user replied in thread t1a2b3c (src/a.rs lines 3–4, on your finding “Panics on empty input”)"), "{msg}");
        assert!(msg.contains("> Is that\n> reachable?"), "{msg}");
        assert!(msg.contains("```\nlet x = y.unwrap();\nx + 1\n```"), "{msg}");
        assert!(msg.contains("nebula-remote review reply t1a2b3c <<'EOF'"), "{msg}");
        let ask = question_message(&thread(Author::You));
        assert!(ask.starts_with("[code review] The user asks about src/a.rs lines 3–4 (thread t1a2b3c):"), "{ask}");
        assert!(ask.contains("> Why unwrap?"), "{ask}");
    }

    #[test]
    fn tells_a_fixer_what_to_fix_and_how_to_report() {
        let mut t = thread(Author::Agent);
        t.messages.push(Message { id: "n".into(), from: Author::You, body: "Only on the API path?".into(), at: 0, agent: None });
        let msg = fix_message(&t, Some("Return an error instead."));
        assert!(msg.starts_with("[code review] Fix a high-severity review finding on this branch: thread t1a2b3c on src/a.rs lines 3–4."), "{msg}");
        assert!(msg.contains("**Panics on empty input**"), "{msg}");
        assert!(msg.contains("The reviewer:\n> Why unwrap?\n\nThe user:\n> Only on the API path?"), "{msg}");
        assert!(msg.contains("The user's instructions for this fix:\n> Return an error instead."), "{msg}");
        assert!(msg.contains("nebula-remote review resolve t1a2b3c"), "{msg}");

        // A long thread keeps its opening and the latest messages.
        for i in 0..40 {
            t.messages.push(Message { id: format!("m{i}"), from: Author::You, body: format!("{i} {}", "x".repeat(600)), at: 0, agent: None });
        }
        let msg = fix_message(&t, None);
        assert!(msg.contains("> Why unwrap?") && msg.contains("> 39 x") && !msg.contains("> 0 x"), "kept the ends");
        assert!(msg.contains("more messages (`nebula-remote review show t1a2b3c` has them)"));
        assert!(!msg.contains("instructions for this fix"));
    }

    #[test]
    fn keeps_threads_under_a_lock() {
        let dir = std::env::temp_dir().join(format!("nr-discussion-{}", std::process::id()));
        std::env::set_var("NEBULA_REMOTE_DATA", &dir);
        let wt = "W1";
        let t = open(
            wt,
            Opening {
                path: "src/a.rs".into(),
                start: 4,
                end: 2,
                quote: "a\nb\nc".into(),
                severity: Some("High".into()),
                title: Some("  Two\n words ".into()),
                from: Author::Agent,
                agent: Some("A1".into()),
                body: " Found it ".into(),
            },
        )
        .unwrap();
        assert_eq!((t.start, t.end, t.severity.as_deref(), t.title.as_deref()), (4, 4, Some("high"), Some("Two words")));
        assert!(open(wt, Opening { severity: Some("huge".into()), ..opening() }).is_err());
        let m = reply(wt, &t.id, Author::You, None, "Really?").unwrap();
        assert!(m.waiting());
        resolve(wt, &t.id, true).unwrap();
        let after = reply(wt, &t.id, Author::Agent, Some("A2".into()), "Yes.").unwrap();
        assert!(!after.resolved && !after.waiting());
        assert_eq!(after.agent.as_deref(), Some("A2"));
        let you = &load(wt).unwrap().threads[0].messages[1];
        unsend(wt, &t.id, &you.id.clone()).unwrap();
        assert_eq!(load(wt).unwrap().threads[0].messages.len(), 2);
        assert!(reply(wt, "nope", Author::You, None, "x").is_err());
        assert!(reply(wt, &t.id, Author::You, None, "  ").is_err());
        clear(wt, true).unwrap();
        assert_eq!(load(wt).unwrap().threads.len(), 1);
        clear(wt, false).unwrap();
        let empty = load(wt).unwrap();
        assert!(empty.threads.is_empty());
        assert!(empty.version > 5, "the version keeps counting");
        assert!(load("../x").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    fn opening() -> Opening {
        Opening {
            path: "a".into(),
            start: 1,
            end: 1,
            quote: String::new(),
            severity: None,
            title: None,
            from: Author::You,
            agent: None,
            body: "x".into(),
        }
    }
}
