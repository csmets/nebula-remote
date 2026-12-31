//! A Claude session's conversation, read from its transcript JSONL
//! (`<claude config>/projects/<cwd slug>/<session id>.jsonl`) and boiled
//! down to what a phone shows: prompts, replies, one line per tool call, and
//! open questions. Transcripts only grow, so each one is parsed once and
//! then only from where the last read stopped.

use crate::outcome::checks::{self, Run, Verdict};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

/// How much of the conversation one response carries.
const MAX_ITEMS: usize = 300;

/// How Claude records that `/effort` changed the level, up to its name.
const EFFORT_SET: &str = "<local-command-stdout>Set effort level to ";

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Item {
    User { text: String, at: Option<String> },
    Assistant { text: String, at: Option<String> },
    /// Something the harness told the agent, such as a background task ending.
    System { text: String, at: Option<String> },
    Tool { id: String, name: String, summary: String, state: ToolState, at: Option<String> },
    Question { id: String, questions: Vec<Question>, answered: bool, at: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolState {
    Pending,
    Ok,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Question {
    #[serde(default)]
    pub question: String,
    #[serde(default)]
    pub header: String,
    #[serde(default, rename(deserialize = "multiSelect"))]
    pub multi_select: bool,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    /// What was picked (or typed), once answered; several picks are
    /// comma-joined, as Claude records them.
    #[serde(default, skip_deserializing)]
    pub answer: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuestionOption {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Default)]
struct Parsed {
    path: PathBuf,
    offset: u64,
    items: Vec<Item>,
    /// tool_use id → index into `items`, to settle it when its result lands.
    tools: HashMap<String, usize>,
    /// The tests and builds it ran, in order.
    checks: Vec<Run>,
    /// tool_use id → its runs in `checks`, until their verdict is in.
    open_checks: HashMap<String, Vec<usize>>,
    /// Shell commands sent to the background, in the order they started.
    shells: Vec<BackgroundShell>,
    /// Bash tool_use id → (command, description), until its result says
    /// whether it went to the background.
    bash_calls: HashMap<String, (String, Option<String>)>,
    /// Agents, monitors and workflows sent to the background, in order.
    tasks: Vec<BackgroundTask>,
    /// Tool_use id of a call that may start one → (kind, description),
    /// until its result says whether it did.
    task_calls: HashMap<String, (TaskKind, Option<String>)>,
    /// TaskStop / KillShell tool_use id → the task it stops.
    stops: HashMap<String, String>,
    /// The effort level last seen: a reply's own, or a switch since.
    effort: Option<String>,
}

/// A shell command Claude runs in the background (`run_in_background`, or
/// moved there), whose output Claude writes to a file as it goes.
#[derive(Debug, Clone)]
pub struct BackgroundShell {
    /// Claude's task id for it (`b4wvhtopi`).
    pub task_id: String,
    /// The command's first line.
    pub command: String,
    /// What Claude said it's for, if it said.
    pub description: Option<String>,
    pub started_at: Option<String>,
    /// Where Claude writes its output, as the transcript records it: only
    /// read after `shells::output_file` checks it.
    pub output: PathBuf,
    /// The transcript says it ended (a notification, or Claude stopped it).
    /// One still open may have died without a word: `shells` checks.
    pub ended: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Agent,
    Monitor,
    Workflow,
    Shell,
}

/// Work other than a shell that Claude runs in the background, inside its
/// own process: a subagent, a monitor, a workflow.
#[derive(Debug, Clone)]
pub struct BackgroundTask {
    pub task_id: String,
    pub kind: TaskKind,
    pub description: Option<String>,
    pub started_at: Option<String>,
    /// The transcript says it ended. One still open may have died with the
    /// process it ran in: `background` checks.
    pub ended: bool,
}

#[derive(Default)]
pub struct Transcripts {
    parsed: Mutex<HashMap<String, Parsed>>,
}

pub struct Conversation {
    pub items: Vec<Item>,
    pub truncated: bool,
    /// Tests and builds run among `items` (`Run::item` indexes them).
    pub checks: Vec<Run>,
}

impl Transcripts {
    /// The tail of a session's conversation; None when no transcript exists.
    pub fn read(&self, session_id: &str) -> Option<Conversation> {
        self.caught_up(session_id, |entry| {
            let start = entry.items.len().saturating_sub(MAX_ITEMS);
        let checks = entry
            .checks
            .iter()
            .filter(|run| run.item >= start)
            .map(|run| Run { item: run.item - start, ..run.clone() })
            .collect();
        Conversation { items: entry.items[start..].to_vec(), truncated: start > 0, checks }
        })
    }

    /// Every shell the session sent to the background, ended ones too;
    /// None when no transcript exists.
    pub fn shells(&self, session_id: &str) -> Option<Vec<BackgroundShell>> {
        self.caught_up(session_id, |entry| entry.shells.clone())
    }

    /// Everything the session sent to the background, ended or not: its
    /// shells, and the rest. None when no transcript exists.
    pub fn background(&self, session_id: &str) -> Option<(Vec<BackgroundShell>, Vec<BackgroundTask>)> {
        self.caught_up(session_id, |entry| (entry.shells.clone(), entry.tasks.clone()))
    }

    /// The effort level the session was last on, as its transcript has it.
    /// A switch in the middle of a turn is only written when the turn ends.
    pub fn effort(&self, session_id: &str) -> Option<String> {
        self.caught_up(session_id, |entry| entry.effort.clone()).flatten()
    }

    /// `f` on a session's transcript, read up to its end.
    fn caught_up<T>(&self, session_id: &str, f: impl FnOnce(&Parsed) -> T) -> Option<T> {
        let mut parsed = self.parsed.lock();
        let entry = match parsed.get_mut(session_id) {
            Some(entry) if entry.path.exists() => entry,
            _ => {
                let path = find(session_id)?;
                parsed.insert(session_id.into(), Parsed { path, ..Default::default() });
                parsed.get_mut(session_id).unwrap()
            }
        };
        if let Err(e) = entry.catch_up() {
            tracing::warn!(error = %e, session_id, "reading transcript failed");
        }
        Some(f(entry))
    }

    /// One line for a notification: an open question or permission request
    /// when `waiting`, else the last thing the agent said.
    pub fn headline(&self, session_id: &str, waiting: bool) -> Option<String> {
        let conversation = self.read(session_id)?;
        let items = conversation.items.iter().rev();
        let line = if waiting {
            items
                .filter_map(|item| match item {
                    Item::Question { questions, answered: false, .. } => {
                        questions.first().map(|q| q.question.clone())
                    }
                    Item::Tool { name, summary, state: ToolState::Pending, .. } => {
                        Some(format!("Wants to run {name}: {summary}"))
                    }
                    _ => None,
                })
                .next()
        } else {
            items
                .filter_map(|item| match item {
                    Item::Assistant { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .next()
        }?;
        Some(clip(&strip_markdown(&line), 180))
    }
}

/// Claude names a transcript after the session but files it under the
/// directory it was started in, which a worktree move changes — so search.
fn find(session_id: &str) -> Option<PathBuf> {
    let projects = nebula_core::paths::claude_config_dir()?.join("projects");
    let file = format!("{session_id}.jsonl");
    std::fs::read_dir(projects)
        .ok()?
        .flatten()
        .map(|dir| dir.path().join(&file))
        .find(|path| path.exists())
}

impl Parsed {
    fn catch_up(&mut self) -> std::io::Result<()> {
        let mut file = std::fs::File::open(&self.path)?;
        let len = file.metadata()?.len();
        if len < self.offset {
            // Rewritten rather than appended to: start over.
            *self = Parsed { path: std::mem::take(&mut self.path), ..Default::default() };
        }
        if len == self.offset {
            return Ok(());
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut buf = Vec::with_capacity((len - self.offset) as usize);
        file.read_to_end(&mut buf)?;
        // Only whole lines: the writer may be mid-line.
        let Some(end) = buf.iter().rposition(|&b| b == b'\n') else {
            return Ok(());
        };
        for line in buf[..end].split(|&b| b == b'\n') {
            self.ingest(line);
        }
        self.offset += end as u64 + 1;
        Ok(())
    }

    fn ingest(&mut self, line: &[u8]) {
        // Most lines are request blobs and bookkeeping; skip them unparsed.
        let Ok(text) = std::str::from_utf8(line) else { return };
        if text.contains("<task-notification>")
            && (text.contains(r#""type":"attachment""#) || text.contains(r#""type":"queue-operation""#))
        {
            self.queued_notification(text);
            return;
        }
        // A switch made mid-turn is a system line, not a user one.
        if text.contains(EFFORT_SET) && text.contains(r#""type":"system""#) {
            let Ok(entry) = serde_json::from_str::<Entry>(text) else { return };
            if entry.kind == "system" && !entry.is_sidechain {
                self.push_effort(entry.content.as_str().unwrap_or_default(), entry.timestamp);
            }
            return;
        }
        if !text.contains(r#""type":"user""#) && !text.contains(r#""type":"assistant""#) {
            return;
        }
        let Ok(entry) = serde_json::from_str::<Entry>(text) else { return };
        if entry.is_sidechain || entry.is_meta {
            return;
        }
        let Some(message) = entry.message else { return };
        let at = entry.timestamp;
        let result = entry.tool_use_result;
        if entry.kind == "assistant" && entry.effort.is_some() {
            self.effort = entry.effort;
        }
        match (entry.kind.as_str(), message.content) {
            ("user", Value::String(s)) => self.push_user(&s, at),
            ("user", Value::Array(blocks)) => {
                for block in blocks {
                    match block.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(s) = block.get("text").and_then(Value::as_str) {
                                self.push_user(s, at.clone());
                            }
                        }
                        Some("tool_result") => {
                            self.settle(&block, result.as_ref());
                            self.settle_check(&block);
                        }
                        _ => {}
                    }
                }
            }
            ("assistant", Value::Array(blocks)) => {
                for block in blocks {
                    match block.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            let text = block.get("text").and_then(Value::as_str).unwrap_or("").trim();
                            if !text.is_empty() {
                                self.items.push(Item::Assistant { text: text.into(), at: at.clone() });
                            }
                        }
                        Some("tool_use") => self.push_tool(&block, at.clone()),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    /// `/effort`'s own word that the level changed; false for other text.
    fn push_effort(&mut self, text: &str, at: Option<String>) -> bool {
        let Some(level) = text.trim().strip_prefix(EFFORT_SET).and_then(|rest| rest.split_whitespace().next()) else {
            return false;
        };
        self.items.push(Item::System { text: format!("Effort set to {level}"), at });
        self.effort = Some(level.to_string());
        true
    }

    fn push_user(&mut self, text: &str, at: Option<String>) {
        let text = text.trim();
        if self.push_effort(text, at.clone()) {
            return;
        }
        // Slash-command bookkeeping Claude records as user turns.
        if text.is_empty()
            || text.starts_with("<local-command-")
            || text.starts_with("Caveat:")
            || text.starts_with("<system-reminder>")
        {
            return;
        }
        if text.starts_with("<task-notification>") {
            self.settle_background_check(text);
            self.end_shells(text);
            let summary = tag(text, "summary").unwrap_or("Background task finished");
            self.items.push(Item::System { text: summary.to_string(), at });
            return;
        }
        // "[Request interrupted by user]", "[… for tool use]": Claude's marker
        // for an Esc or a declined permission prompt.
        if let Some(note) = text.strip_prefix("[Request interrupted").and_then(|t| t.strip_suffix(']')) {
            self.items.push(Item::System { text: format!("Interrupted{note}"), at });
            return;
        }
        // What came of it follows, as a note.
        if tag(text, "command-name") == Some("/effort") {
            return;
        }
        let text = match tag(text, "command-name") {
            Some(name) => match tag(text, "command-args").filter(|a| !a.is_empty()) {
                Some(args) => format!("{name} {args}"),
                None => name.to_string(),
            },
            None => text.to_string(),
        };
        self.items.push(Item::User { text, at });
    }

    fn push_tool(&mut self, block: &Value, at: Option<String>) {
        let id = block.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
        let name = block.get("name").and_then(Value::as_str).unwrap_or("tool").to_string();
        let input = block.get("input").cloned().unwrap_or(Value::Null);
        let item = if name == "AskUserQuestion" {
            let questions = input
                .get("questions")
                .cloned()
                .and_then(|q| serde_json::from_value(q).ok())
                .unwrap_or_default();
            Item::Question { id: id.clone(), questions, answered: false, at }
        } else {
            if name == "Bash" {
                self.open_check(&id, &input, at.clone());
                let field = |key: &str| input.get(key).and_then(Value::as_str);
                if let Some(command) = field("command") {
                    let description = field("description").map(|d| clip(d, 200));
                    self.bash_calls.insert(id.clone(), (clip(command.lines().next().unwrap_or(""), 200), description));
                }
            }
            let starts = match name.as_str() {
                "Agent" | "Task" | "SendMessage" => Some(TaskKind::Agent),
                "Monitor" => Some(TaskKind::Monitor),
                "Workflow" => Some(TaskKind::Workflow),
                _ => None,
            };
            if let Some(kind) = starts {
                let description = input.get("description").and_then(Value::as_str).map(|d| clip(d, 200));
                self.task_calls.insert(id.clone(), (kind, description));
            }
            if name == "TaskStop" || name == "KillShell" {
                let task = ["task_id", "shell_id", "id"].iter().find_map(|k| input.get(*k).and_then(Value::as_str));
                if let Some(task) = task {
                    self.stops.insert(id.clone(), task.to_string());
                }
            }
            let summary = tool_summary(&name, &input);
            Item::Tool { id: id.clone(), name, summary, state: ToolState::Pending, at }
        };
        self.tools.insert(id, self.items.len());
        self.items.push(item);
    }

    /// Settles a tool call from its result block; `details` is the entry's
    /// structured `toolUseResult`, where a question's answers are keyed by
    /// question text.
    fn settle(&mut self, result: &Value, details: Option<&Value>) {
        let Some(id) = result.get("tool_use_id").and_then(Value::as_str) else { return };
        let failed = result.get("is_error").and_then(Value::as_bool).unwrap_or(false);
        self.settle_shell(id, failed, details);
        self.settle_task(id, failed, details);
        let Some(&i) = self.tools.get(id) else { return };
        match &mut self.items[i] {
            Item::Tool { state, .. } => *state = if failed { ToolState::Error } else { ToolState::Ok },
            Item::Question { answered, questions, .. } => {
                *answered = true;
                let answers = details.and_then(|d| d.get("answers")).and_then(Value::as_object);
                for q in questions.iter_mut() {
                    q.answer = answers.and_then(|a| a.get(&q.question)).and_then(Value::as_str).map(str::to_string);
                }
            }
            _ => {}
        }
    }
}

impl Parsed {
    /// Notes a Bash call that runs tests or a build, to settle with its result.
    fn open_check(&mut self, id: &str, input: &Value, at: Option<String>) {
        let Some(command) = input.get("command").and_then(Value::as_str) else { return };
        let found = checks::recognize(command);
        if found.is_empty() {
            return;
        }
        let first_line = clip(command.lines().next().unwrap_or(""), 200);
        let mut runs = Vec::new();
        for (label, kind) in found {
            runs.push(self.checks.len());
            self.checks.push(Run {
                label,
                kind,
                verdict: Verdict::Running,
                command: first_line.clone(),
                at: at.clone(),
                item: self.items.len(),
            });
        }
        self.open_checks.insert(id.to_string(), runs);
    }

    /// A check's verdict from its tool result; one sent to the background
    /// waits for the notification that it ended.
    fn settle_check(&mut self, result: &Value) {
        let Some(id) = result.get("tool_use_id").and_then(Value::as_str) else { return };
        let Some(runs) = self.open_checks.get(id) else { return };
        let output = match result.get("content") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(blocks)) => {
                blocks.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n")
            }
            _ => String::new(),
        };
        let failed = result.get("is_error").and_then(Value::as_bool).unwrap_or(false);
        let command = runs.first().map(|&i| self.checks[i].command.clone()).unwrap_or_default();
        let verdict = checks::verdict(&command, &output, failed);
        for &i in runs {
            self.checks[i].verdict = verdict;
        }
        if verdict != Verdict::Running {
            self.open_checks.remove(id);
        }
    }

    fn settle_background_check(&mut self, text: &str) {
        let Some(runs) = tag(text, "tool-use-id").and_then(|id| self.open_checks.remove(id)) else { return };
        let verdict = checks::background_verdict(
            tag(text, "status").unwrap_or(""),
            tag(text, "summary").unwrap_or(""),
            tag(text, "output-file"),
        );
        for i in runs {
            self.checks[i].verdict = verdict;
        }
    }
}

impl Parsed {
    /// A Bash call's result: if it went to the background, a shell starts;
    /// a TaskStop that worked ends one.
    fn settle_shell(&mut self, id: &str, failed: bool, details: Option<&Value>) {
        if let Some(task) = self.stops.remove(id) {
            if !failed {
                self.shells.iter_mut().filter(|s| s.task_id == task).for_each(|s| s.ended = true);
                self.tasks.iter_mut().filter(|t| t.task_id == task).for_each(|t| t.ended = true);
            }
            return;
        }
        let Some((command, description)) = self.bash_calls.remove(id) else { return };
        let field = |key: &str| details.and_then(|d| d.get(key)).and_then(Value::as_str);
        let (Some(task_id), Some(output)) = (field("backgroundTaskId"), field("backgroundOutputPath")) else { return };
        if failed || task_id.is_empty() {
            return;
        }
        let started_at = self.called_at(id);
        self.shells.push(BackgroundShell {
            task_id: task_id.to_string(),
            command,
            description,
            started_at,
            output: PathBuf::from(output),
            ended: false,
        });
    }

    /// When a tool call was made.
    fn called_at(&self, id: &str) -> Option<String> {
        match self.items.get(*self.tools.get(id)?)? {
            Item::Tool { at, .. } => at.clone(),
            _ => None,
        }
    }

    /// The result of a call that may start an agent, monitor or workflow in
    /// the background, or (a message to one that finished) start it again.
    fn settle_task(&mut self, id: &str, failed: bool, details: Option<&Value>) {
        let Some((kind, description)) = self.task_calls.remove(id) else { return };
        let Some(details) = details.filter(|_| !failed) else { return };
        let field = |key: &str| details.get(key).and_then(Value::as_str).filter(|v| !v.is_empty());
        let started_at = self.called_at(id);
        if let Some(resumed) = field("resumedAgentId") {
            if let Some(task) = self.tasks.iter_mut().find(|t| t.task_id == resumed) {
                task.ended = false;
                task.started_at = started_at;
                return;
            }
        }
        let task_id = match kind {
            // An agent that ran in the foreground has an id too, and is done.
            TaskKind::Agent if details.get("isAsync").and_then(Value::as_bool) == Some(true) => field("agentId"),
            TaskKind::Agent => field("resumedAgentId"),
            _ => field("taskId"),
        };
        let Some(task_id) = task_id else { return };
        self.tasks.push(BackgroundTask { task_id: task_id.to_string(), kind, description, started_at, ended: false });
    }

    /// A task notification that arrived mid-turn: Claude records it as a
    /// queued command (and an attachment once it's read) instead of a user
    /// message. It ends what ran in the background and settles checks all
    /// the same; the chat shows it once Claude reads it.
    fn queued_notification(&mut self, text: &str) {
        let Ok(entry) = serde_json::from_str::<Value>(text) else { return };
        if entry.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            return;
        }
        let prompt = match entry.get("type").and_then(Value::as_str) {
            Some("attachment") => entry.pointer("/attachment/prompt"),
            Some("queue-operation") => entry.get("content"),
            _ => None,
        };
        let Some(prompt) = prompt.and_then(Value::as_str) else { return };
        if prompt.trim_start().starts_with("<task-notification>") {
            self.settle_background_check(prompt);
            self.end_shells(prompt);
        }
    }

    /// A task notification names the tasks that ended (several, when
    /// Claude sums up the ones a previous run left behind).
    fn end_shells(&mut self, text: &str) {
        let mut rest = text;
        while let Some(start) = rest.find("<task-id>") {
            rest = &rest[start..];
            if let Some(task) = tag(rest, "task-id") {
                self.shells.iter_mut().filter(|s| s.task_id == task).for_each(|s| s.ended = true);
            }
            let after = &rest["<task-id>".len()..];
            // A monitor's events name it too: only a status says it ended.
            let own = &after[..after.find("<task-id>").unwrap_or(after.len())];
            if let Some(task) = tag(rest, "task-id").filter(|_| own.contains("<status>")) {
                self.tasks.iter_mut().filter(|t| t.task_id == task).for_each(|t| t.ended = true);
            }
            rest = after;
        }
    }
}

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    message: Option<Message>,
    #[serde(default, rename = "isSidechain")]
    is_sidechain: bool,
    #[serde(default, rename = "isMeta")]
    is_meta: bool,
    #[serde(default)]
    timestamp: Option<String>,
    /// On a reply: the effort level it was made at.
    #[serde(default)]
    effort: Option<String>,
    /// On a system line, its text.
    #[serde(default)]
    content: Value,
    #[serde(default, rename = "toolUseResult")]
    tool_use_result: Option<Value>,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    content: Value,
}

/// The one argument that says what a tool call did.
fn tool_summary(name: &str, input: &Value) -> String {
    let field = |key: &str| input.get(key).and_then(Value::as_str);
    let text = match name {
        "Bash" => field("command"),
        "Read" | "Edit" | "Write" | "NotebookEdit" => field("file_path"),
        "Grep" | "Glob" => field("pattern"),
        "WebFetch" => field("url"),
        "WebSearch" => field("query"),
        "Agent" | "Task" => field("description"),
        "Skill" => field("skill"),
        _ => None,
    }
    .map(str::to_string)
    .or_else(|| {
        input
            .as_object()
            .and_then(|o| o.values().find_map(Value::as_str))
            .map(str::to_string)
    })
    .unwrap_or_default();
    clip(text.lines().next().unwrap_or(""), 200)
}

fn tag<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let start = text.find(&open)? + open.len();
    let end = start + text[start..].find(&close)?;
    Some(text[start..end].trim())
}

fn strip_markdown(text: &str) -> String {
    text.split_whitespace()
        .map(|w| w.trim_matches(|c| matches!(c, '*' | '`' | '#' | '_')))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max - 1).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(lines: &[&str]) -> Vec<Item> {
        let mut p = Parsed::default();
        for line in lines {
            p.ingest(line.as_bytes());
        }
        p.items
    }

    #[test]
    fn tool_calls_settle_and_questions_are_answered() {
        let items = parse(&[
            r#"{"type":"user","message":{"role":"user","content":"fix the build"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo build\nmore"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":true}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"q1","name":"AskUserQuestion","input":{"questions":[{"question":"Which?","header":"Pick","multiSelect":false,"options":[{"label":"A","description":"a"}]}]}}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Done."}]}}"#,
        ]);
        assert!(matches!(&items[0], Item::User { text, .. } if text == "fix the build"));
        assert!(matches!(&items[1], Item::Tool { summary, state: ToolState::Error, .. } if summary == "cargo build"));
        assert!(matches!(&items[2], Item::Question { answered: false, questions, .. } if questions[0].options[0].label == "A"));
        assert!(matches!(&items[3], Item::Assistant { text, .. } if text == "Done."));
    }

    #[test]
    fn follows_the_effort_level() {
        let mut p = Parsed::default();
        let mut after = |line: &str| {
            p.ingest(line.as_bytes());
            p.effort.clone()
        };
        let reply = |level: &str| format!(r#"{{"type":"assistant","effort":"{level}","message":{{"content":[{{"type":"text","text":"Done."}}]}}}}"#);
        assert_eq!(after(&reply("medium")).as_deref(), Some("medium"));
        // Switched between turns, then in the middle of one.
        after(r#"{"type":"user","message":{"content":"<command-name>/effort</command-name>\n<command-message>effort</command-message>\n<command-args></command-args>"}}"#);
        let idle = r#"{"type":"user","message":{"content":"<local-command-stdout>Set effort level to low (this session only): Quick</local-command-stdout>"}}"#;
        assert_eq!(after(idle).as_deref(), Some("low"));
        let running = r#"{"type":"system","subtype":"local_command","content":"<local-command-stdout>Set effort level to xhigh (this session only): Deeper</local-command-stdout>"}"#;
        assert_eq!(after(running).as_deref(), Some("xhigh"));
        // Words about it aren't a switch, and a subagent's level isn't the session's.
        after(r#"{"type":"user","message":{"content":"Set effort level to max (this session only)"}}"#);
        assert_eq!(after(&reply("max").replace(r#""type":"assistant""#, r#""type":"assistant","isSidechain":true"#)).as_deref(), Some("xhigh"));
        let shown: Vec<&str> = p.items.iter().map(|i| match i {
            Item::User { text, .. } | Item::Assistant { text, .. } | Item::System { text, .. } => text.as_str(),
            _ => "",
        }).collect();
        assert_eq!(shown, ["Done.", "Effort set to low", "Effort set to xhigh", "Set effort level to max (this session only)"]);
    }

    #[test]
    fn answered_questions_carry_their_answers() {
        let items = parse(&[
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"q1","name":"AskUserQuestion","input":{"questions":[{"question":"Color?","options":[{"label":"Red"},{"label":"Blue"}]},{"question":"Pets?","multiSelect":true,"options":[{"label":"Cat"},{"label":"Dog"}]}]}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"q1","content":"Your questions have been answered"}]},"toolUseResult":{"answers":{"Color?":"Green","Pets?":"Cat, Dog"}}}"#,
        ]);
        let Item::Question { answered: true, questions, .. } = &items[0] else { panic!("{items:?}") };
        assert_eq!(questions[0].answer.as_deref(), Some("Green"));
        assert_eq!(questions[1].answer.as_deref(), Some("Cat, Dog"));
    }

    #[test]
    fn records_the_checks_it_ran() {
        let mut p = Parsed::default();
        for line in [
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cd server && cargo test 2>&1 | tail -3"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"test result: FAILED. 1 passed; 1 failed"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"git status"}}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t3","name":"Bash","input":{"command":"npm run build","run_in_background":true}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t3","content":[{"type":"text","text":"Command running in background with ID: b1. Output is being written to: /nonexistent"}]}]}}"#,
            r#"{"type":"user","message":{"content":"<task-notification>\n<task-id>b1</task-id>\n<tool-use-id>t3</tool-use-id>\n<status>completed</status>\n<summary>Background command \"build\" completed (exit code 0)</summary>\n</task-notification>"}}"#,
        ] {
            p.ingest(line.as_bytes());
        }
        let runs: Vec<(&str, Verdict, usize)> = p.checks.iter().map(|r| (r.label.as_str(), r.verdict, r.item)).collect();
        assert_eq!(runs, [("cargo test", Verdict::Failed, 0), ("npm run build", Verdict::Passed, 2)]);
        assert!(p.open_checks.is_empty());
    }

    #[test]
    fn tracks_shells_sent_to_the_background() {
        let mut p = Parsed::default();
        for line in [
            r#"{"type":"assistant","timestamp":"T1","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"npm run dev\nmore","description":"Start the dev server","run_in_background":true}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"Command running in background with ID: b1."}]},"toolUseResult":{"stdout":"","backgroundTaskId":"b1","backgroundOutputPath":"/tmp/claude-1000/x/s/tasks/b1.output"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"sleep 100","run_in_background":true}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"Command running in background with ID: b2."}]},"toolUseResult":{"backgroundTaskId":"b2","backgroundOutputPath":"/tmp/claude-1000/x/s/tasks/b2.output"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t3","name":"Bash","input":{"command":"ls"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t3","content":"a b"}]},"toolUseResult":{"stdout":"a b"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t4","name":"Bash","input":{"command":"cargo build","run_in_background":true}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t4","content":"Command running in background with ID: b3."}]},"toolUseResult":{"backgroundTaskId":"b3","backgroundOutputPath":"/tmp/claude-1000/x/s/tasks/b3.output"}}"#,
            r#"{"type":"user","message":{"content":"<task-notification>\n<task-id>b2</task-id>\n<status>completed</status>\n<summary>done</summary>\n</task-notification>"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t5","name":"TaskStop","input":{"task_id":"b3"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t5","content":"stopped"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t6","name":"Bash","input":{"command":"cargo test","run_in_background":true}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t6","content":"Command running in background with ID: b4."}]},"toolUseResult":{"backgroundTaskId":"b4","backgroundOutputPath":"/tmp/claude-1000/x/s/tasks/b4.output"}}"#,
            r#"{"type":"attachment","isSidechain":false,"attachment":{"type":"queued_command","prompt":"<task-notification>\n<task-id>b4</task-id>\n<tool-use-id>t6</tool-use-id>\n<status>completed</status>\n<summary>Background command \"Run tests\" completed (exit code 0)","commandMode":"task-notification"}}"#,
        ] {
            p.ingest(line.as_bytes());
        }
        let shells: Vec<(&str, &str, bool)> = p.shells.iter().map(|s| (s.task_id.as_str(), s.command.as_str(), s.ended)).collect();
        assert_eq!(
            shells,
            [("b1", "npm run dev", false), ("b2", "sleep 100", true), ("b3", "cargo build", true), ("b4", "cargo test", true)]
        );
        // Ended mid-turn, its check settles too.
        assert_eq!(p.checks.last().map(|r| r.verdict), Some(Verdict::Passed));
        assert_eq!(p.shells[0].description.as_deref(), Some("Start the dev server"));
        assert_eq!(p.shells[0].started_at.as_deref(), Some("T1"));
        assert!(p.bash_calls.is_empty() && p.stops.is_empty());
    }

    #[test]
    fn tracks_agents_and_monitors_in_the_background() {
        let mut p = Parsed::default();
        let open = |p: &Parsed| p.tasks.iter().filter(|t| !t.ended).map(|t| t.task_id.clone()).collect::<Vec<_>>();
        for line in [
            r#"{"type":"assistant","timestamp":"T1","message":{"content":[{"type":"tool_use","id":"t1","name":"Agent","input":{"description":"Review it","prompt":"x"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"launched"}]},"toolUseResult":{"isAsync":true,"status":"async_launched","agentId":"a1"}}"#,
            // One that ran in the foreground is over with its result.
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Agent","input":{"description":"Quick","prompt":"x"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"done"}]},"toolUseResult":{"status":"completed","agentId":"a2"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t3","name":"Monitor","input":{"command":"tail -f x","description":"Errors"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t3","content":"started"}]},"toolUseResult":{"taskId":"m1","timeoutMs":30000,"persistent":false}}"#,
            r#"{"type":"queue-operation","operation":"enqueue","content":"<task-notification>\n<task-id>m1</task-id>\n<summary>Monitor event</summary>\n<event>one</event>\n</task-notification>"}"#,
        ] {
            p.ingest(line.as_bytes());
        }
        assert_eq!(open(&p), ["a1", "m1"]);
        assert_eq!((p.tasks[0].kind, p.tasks[0].description.as_deref(), p.tasks[0].started_at.as_deref()), (TaskKind::Agent, Some("Review it"), Some("T1")));
        p.ingest(br#"{"type":"queue-operation","operation":"enqueue","content":"<task-notification>\n<task-id>m1</task-id>\n<status>completed</status>\n</task-notification>"}"#);
        p.ingest(br#"{"type":"user","message":{"content":"<task-notification>\n<task-id>a1</task-id>\n<status>completed</status>\n<summary>done</summary>\n</task-notification>"}}"#);
        assert!(open(&p).is_empty());
        // A message to a finished agent sets it going again.
        p.ingest(br#"{"type":"assistant","timestamp":"T2","message":{"content":[{"type":"tool_use","id":"t4","name":"SendMessage","input":{"to":"a1","message":"more"}}]}}"#);
        p.ingest(br#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t4","content":"ok"}]},"toolUseResult":{"success":true,"resumedAgentId":"a1"}}"#);
        assert_eq!(open(&p), ["a1"]);
        assert!(p.task_calls.is_empty());
    }

    #[test]
    fn skips_sidechains_meta_and_command_noise() {
        let items = parse(&[
            r#"{"type":"user","isSidechain":true,"message":{"content":"subagent prompt"}}"#,
            r#"{"type":"user","isMeta":true,"message":{"content":"meta"}}"#,
            r#"{"type":"user","message":{"content":"<local-command-stdout>ok</local-command-stdout>"}}"#,
            r#"{"type":"user","message":{"content":"<command-name>/model</command-name><command-args>opus</command-args>"}}"#,
            r#"{"type":"user","message":{"content":"<task-notification>\n<status>completed</status>\n<summary>Build finished</summary>\n</task-notification>"}}"#,
            r#"{"type":"user","message":{"content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#,
        ]);
        assert_eq!(items.len(), 3);
        assert!(matches!(&items[0], Item::User { text, .. } if text == "/model opus"));
        assert!(matches!(&items[1], Item::System { text, .. } if text == "Build finished"));
        assert!(matches!(&items[2], Item::System { text, .. } if text == "Interrupted by user for tool use"));
    }
}
