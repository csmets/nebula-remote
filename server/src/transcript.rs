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
        let start = entry.items.len().saturating_sub(MAX_ITEMS);
        let checks = entry
            .checks
            .iter()
            .filter(|run| run.item >= start)
            .map(|run| Run { item: run.item - start, ..run.clone() })
            .collect();
        Some(Conversation { items: entry.items[start..].to_vec(), truncated: start > 0, checks })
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

    fn push_user(&mut self, text: &str, at: Option<String>) {
        let text = text.trim();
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
        let Some(&i) = self.tools.get(id) else { return };
        let failed = result.get("is_error").and_then(Value::as_bool).unwrap_or(false);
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
