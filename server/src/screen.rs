//! What a session's terminal shows right now, and acting on it the way a
//! person at the keyboard would: picking an option in a permission dialog
//! or question, typing a reply.
//!
//! The screen is rebuilt by attaching to the PTY at its own size (so nothing
//! is resized) and replaying its scrollback into a terminal emulator.

use crate::daemon::{self, Connection, Writer};
use anyhow::{bail, Context, Result};
use nebula_core::{AgentId, ClientRequest, ServerEvent, SessionRef};
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::sync::{mpsc, OwnedMutexGuard};
use tokio::time::{sleep, timeout, Instant};

/// A refusal the caller can act on (HTTP 409), as opposed to a failure.
#[derive(Debug)]
pub struct Conflict(pub String);

impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Conflict {}

/// The size a session without a PTY is started at; the desktop TUI resizes
/// it to its pane as soon as it looks.
pub const START_SIZE: (u16, u16) = (120, 40);

pub(crate) const ESC: &[u8] = b"\x1b";
pub(crate) const ENTER: &[u8] = b"\r";
const SPACE: &[u8] = b" ";
pub(crate) const BACKSPACE: &[u8] = b"\x7f";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Dialog {
    /// The text above the options: the question, or the command to approve.
    pub prompt: Vec<String>,
    pub options: Vec<DialogOption>,
    pub selected: usize,
    /// A pick-several question: its options are checkboxes, toggled in
    /// place, and an action row (Submit, Next) moves on.
    pub multi: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DialogOption {
    pub label: String,
    /// Wrapped continuation or the description under the label.
    pub detail: String,
    /// Claude's "Type something" option: choosing it takes typed text. In a
    /// pick-several question its label is the text typed so far, if any.
    pub free_text: bool,
    /// In a pick-several question, whether the box is ticked; None for its
    /// action rows and for every option of any other dialog.
    pub checked: Option<bool>,
}

/// An option as read off the screen: its label's column, the label, and the
/// deeper lines under it with their columns.
struct Row {
    indent: usize,
    label: String,
    detail: Vec<(usize, String)>,
}

/// Finds an open select dialog — Claude's permission prompts, questions,
/// and their review step — from the cursor (`❯`) on its highlighted option.
/// Options share one column; deeper lines continue the one above. In a
/// pick-several question the action row under the options (Submit, Next)
/// sits deeper than the options but shallower than their text.
pub fn dialog(lines: &[String]) -> Option<Dialog> {
    let cursor = lines.iter().rposition(|l| marker(l).is_some())?;
    let (before, after) = marker(&lines[cursor])?;
    // The options' column; the cursor's own row may sit deeper (an action row).
    let column = before + 1 + indent(after).min(1);

    let mut rows = vec![Row { indent: before + 1 + indent(after), label: after.trim().to_string(), detail: Vec::new() }];
    let mut selected = 0;
    let mut hint = false;

    // Up: options above the cursor, and the lines they wrap onto.
    let mut first = cursor;
    let mut pending = Vec::new();
    for i in (0..cursor).rev() {
        let line = &lines[i];
        if line.trim().is_empty() || is_rule(line) {
            continue;
        }
        match indent(line).cmp(&column) {
            std::cmp::Ordering::Greater => pending.insert(0, (indent(line), line.trim().to_string())),
            std::cmp::Ordering::Equal => {
                rows.insert(0, Row { indent: column, label: line.trim().to_string(), detail: std::mem::take(&mut pending) });
                selected += 1;
                first = i;
            }
            std::cmp::Ordering::Less => break,
        }
    }
    // (Deeper lines left above the first option belong to the prompt.)
    // Down: the rest of the options, to the key hint or the end.
    for line in &lines[cursor + 1..] {
        if line.trim().is_empty() || is_rule(line) {
            continue;
        }
        // Claude has printed these capitalised and, lately, not.
        let lower = line.to_lowercase();
        if ["esc to cancel", "enter to select", "enter to confirm"].iter().any(|h| lower.contains(h)) {
            hint = true;
            break;
        }
        match indent(line).cmp(&column) {
            std::cmp::Ordering::Greater => rows.last_mut()?.detail.push((indent(line), line.trim().to_string())),
            std::cmp::Ordering::Equal => rows.push(Row { indent: column, label: line.trim().to_string(), detail: Vec::new() }),
            std::cmp::Ordering::Less => break,
        }
    }

    // A numbered list, or a key hint under it, tells a dialog from the
    // prompt box (which also starts with `❯`).
    let numbered = rows.iter().filter(|r| r.indent == column).all(|r| number(&r.label).is_some());
    let multi = rows.iter().any(|r| checkbox(number(&r.label).unwrap_or(&r.label)).is_some());
    if rows.len() < 2 || !(numbered || hint) {
        return None;
    }

    // A pick-several question's action row reads as a line under the last
    // option, shallower than that option's text: it is an option of its own.
    if multi {
        let mut split = Vec::new();
        for (i, mut row) in rows.into_iter().enumerate() {
            let text = row.indent + row.label.chars().count() - strip(&row.label).chars().count();
            let actions = match row.detail.iter().position(|(at, _)| *at < text) {
                Some(at) => row.detail.split_off(at),
                None => Vec::new(),
            };
            if i == selected {
                selected = split.len();
            }
            split.push(row);
            split.extend(actions.into_iter().map(|(indent, label)| Row { indent, label, detail: Vec::new() }));
        }
        rows = split;
    }

    let last_box = rows.iter().rposition(|r| checkbox(number(&r.label).unwrap_or(&r.label)).is_some());
    let options = rows
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            let label = number(&row.label).unwrap_or(&row.label);
            let checked = checkbox(label).map(|(ticked, _)| ticked);
            let label = checkbox(label).map_or(label, |(_, rest)| rest).to_string();
            DialogOption {
                // Claude always ends a pick-several list with its free-text
                // option, which shows what was typed in place of its label.
                free_text: label.starts_with("Type something") || Some(i) == last_box,
                label,
                detail: row.detail.into_iter().map(|(_, t)| t).collect::<Vec<_>>().join(" "),
                checked,
            }
        })
        .collect();
    Some(Dialog { prompt: prompt(lines, first), options, selected, multi })
}

/// A label without its number and checkbox: where its text starts.
fn strip(label: &str) -> &str {
    let label = number(label).unwrap_or(label);
    checkbox(label).map_or(label, |(_, rest)| rest)
}

/// `"[✔] Cat"` → `(true, "Cat")`, `"[ ] Dog"` → `(false, "Dog")`.
fn checkbox(label: &str) -> Option<(bool, &str)> {
    let rest = label.strip_prefix('[')?;
    let mut chars = rest.chars();
    let mark = chars.next()?;
    let rest = chars.as_str().strip_prefix("] ")?;
    match mark {
        ' ' => Some((false, rest)),
        '✔' | '✓' | 'x' | 'X' | '×' | '■' => Some((true, rest)),
        _ => None,
    }
}

/// The dialog's text: from the first option up to the full-width rule
/// that opens it.
fn prompt(lines: &[String], first: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in lines[..first].iter().rev().take(16) {
        if line.trim_start().starts_with("──") && is_rule(line) {
            break;
        }
        if !line.trim().is_empty() && !is_rule(line) {
            out.push(line.trim().to_string());
        }
    }
    out.reverse();
    out
}

/// Whether the CLI is at its prompt box — up and taking input. The box's
/// top edge can carry the session title (`─── name ─`).
pub fn prompt_box(lines: &[String]) -> bool {
    lines.windows(2).any(|w| w[0].starts_with("────") && marker(&w[1]).is_some())
}

/// What's in the prompt box, on its first line: a draft, or Claude's
/// placeholder. None when the box isn't up. Its mark is in the first column:
/// the menu of commands under it marks its own pick further in.
pub(crate) fn prompt_text(lines: &[String]) -> Option<&str> {
    lines
        .windows(2)
        .rev()
        .filter(|w| w[0].starts_with("────"))
        .find_map(|w| marker(&w[1]).filter(|(column, _)| *column == 0))
        .map(|(_, text)| text.trim())
}

impl Dialog {
    /// The same question, wherever its cursor is.
    pub fn same_as(&self, other: &Dialog) -> bool {
        self.prompt == other.prompt && self.options == other.options
    }

    /// One line for a notification: the question asked, else the last line
    /// of the prompt.
    pub fn headline(&self) -> String {
        let line = self.prompt.iter().find(|l| l.contains('?')).or(self.prompt.last());
        match line {
            Some(l) => match l.find('?') {
                Some(end) => l[..=end].to_string(),
                None => l.clone(),
            },
            None => self.options.first().map(|o| o.label.clone()).unwrap_or_default(),
        }
    }
}

/// `(columns before the cursor mark, the text after it)` for a cursor line.
fn marker(line: &str) -> Option<(usize, &str)> {
    let rest = line.trim_start();
    let after = rest.strip_prefix('❯').or_else(|| rest.strip_prefix('›'))?;
    Some((indent(line), after))
}

/// `"2. Blue"` → `"Blue"`.
fn number(label: &str) -> Option<&str> {
    let digits = label.len() - label.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 {
        return None;
    }
    label[digits..].strip_prefix(". ")
}

fn indent(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ').count()
}

fn is_rule(line: &str) -> bool {
    let t = line.trim();
    t.chars().count() >= 10 && t.chars().all(|c| matches!(c, '─' | '╌' | '━' | '═'))
}

/// Held while keys go into a session's terminal: an action is several
/// writes (move, check, Enter), and another's in between would be read as
/// part of it.
pub(crate) async fn typing(id: &AgentId) -> OwnedMutexGuard<()> {
    static SESSIONS: LazyLock<Mutex<HashMap<AgentId, Arc<tokio::sync::Mutex<()>>>>> = LazyLock::new(Default::default);
    let session = SESSIONS.lock().entry(id.clone()).or_default().clone();
    session.lock_owned().await
}

/// One session's terminal, attached for the length of an action.
pub struct Live {
    session: SessionRef,
    writer: Writer,
    events: mpsc::Receiver<ServerEvent>,
    parser: vt100::Parser,
    size: (u16, u16),
}

impl Live {
    /// Attaches at the PTY's own size. A session without a PTY is started
    /// when `start` is set (nebula resumes the agent), else None.
    pub async fn attach(id: &AgentId, start: bool) -> Result<Option<Self>> {
        let session = SessionRef::Agent(id.clone());
        let size = match daemon::pty_size(session.clone()).await? {
            Some(size) => size,
            None if start => START_SIZE,
            None => return Ok(None),
        };
        let (mut writer, mut events) = Connection::connect().await?.split();
        writer
            .send(&ClientRequest::Attach {
                session: session.clone(),
                from_seq: None,
                cols: size.0,
                rows: size.1,
            })
            .await?;
        let mut live = Self {
            session,
            writer,
            events: mpsc::channel(1).1,
            parser: vt100::Parser::new(size.1, size.0, 0),
            size,
        };
        let replay = timeout(Duration::from_secs(10), async {
            loop {
                match events.recv().await.context("nebula daemon closed the connection")? {
                    ServerEvent::Scrollback { data, .. } => return Ok(data),
                    ServerEvent::AttachRefused { message, .. } | ServerEvent::Error { message, .. } => {
                        bail!("nebula refused: {message}")
                    }
                    _ => {}
                }
            }
        })
        .await
        .context("nebula daemon did not replay the session")??;
        live.parser.process(&replay);
        live.events = events;
        Ok(Some(live))
    }

    /// Attaches to a session, starting it first when it has no PTY, and
    /// waits until a started one takes input.
    pub(crate) async fn attach_ready(id: &AgentId) -> Result<Self> {
        if let Some(live) = Self::attach(id, false).await? {
            return Ok(live);
        }
        let mut live = Self::attach(id, true).await?.context("nebula could not start the session")?;
        live.until_ready().await?;
        Ok(live)
    }

    /// Takes in output until the screen passes `ready`; false when it
    /// didn't within `max`.
    pub(crate) async fn until(&mut self, max: Duration, ready: impl Fn(&[String]) -> bool) -> bool {
        let deadline = Instant::now() + max;
        loop {
            if ready(&self.lines()) {
                return true;
            }
            if Instant::now() > deadline {
                return false;
            }
            self.settle(Duration::from_millis(50), Duration::from_millis(100)).await;
        }
    }

    pub fn lines(&self) -> Vec<String> {
        self.parser.screen().rows(0, self.size.0).map(|l| l.trim_end().to_string()).collect()
    }

    pub fn dialog(&self) -> Option<Dialog> {
        dialog(&self.lines())
    }

    pub fn size(&self) -> (u16, u16) {
        self.size
    }

    pub async fn send(&mut self, data: &[u8]) -> Result<()> {
        self.writer
            .send(&ClientRequest::Input { session: self.session.clone(), data: data.to_vec() })
            .await
    }

    /// Takes in output until it has been quiet for `quiet`, or `max` passed.
    pub async fn settle(&mut self, quiet: Duration, max: Duration) {
        let deadline = Instant::now() + max;
        loop {
            let wait = quiet.min(deadline.saturating_duration_since(Instant::now()));
            match timeout(wait, self.events.recv()).await {
                Ok(Some(event)) => self.take(event),
                _ => return,
            }
        }
    }

    fn take(&mut self, event: ServerEvent) {
        match event {
            ServerEvent::Output { data, .. } => self.parser.process(&data),
            // The PTY was respawned (a restart, a worktree move): start over.
            ServerEvent::Scrollback { data, .. } => {
                self.parser = vt100::Parser::new(self.size.1, self.size.0, 0);
                self.parser.process(&data);
            }
            _ => {}
        }
    }

    /// Waits for a freshly started CLI to reach its prompt box.
    async fn until_ready(&mut self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(45);
        loop {
            self.settle(Duration::from_millis(800), Duration::from_secs(3)).await;
            let lines = self.lines();
            if prompt_box(&lines) || dialog(&lines).is_some() {
                return Ok(());
            }
            if Instant::now() > deadline {
                bail!("the session didn't come up within 45 s");
            }
        }
    }

    /// The key for right or left, as the CLI has asked to get them.
    pub(crate) fn sideways(&self, right: bool) -> &'static [u8] {
        match (self.parser.screen().application_cursor(), right) {
            (false, true) => b"\x1b[C",
            (false, false) => b"\x1b[D",
            (true, true) => b"\x1bOC",
            (true, false) => b"\x1bOD",
        }
    }

    fn arrow(&self, down: bool) -> &'static [u8] {
        match (self.parser.screen().application_cursor(), down) {
            (false, true) => b"\x1b[B",
            (false, false) => b"\x1b[A",
            (true, true) => b"\x1bOB",
            (true, false) => b"\x1bOA",
        }
    }

    pub async fn detach(mut self) {
        let _ = self.writer.send(&ClientRequest::Detach { session: self.session.clone() }).await;
    }
}

/// The screen of a running session, for display.
pub async fn read(id: &AgentId) -> Result<Option<(Vec<String>, Option<Dialog>)>> {
    let Some(live) = Live::attach(id, false).await? else { return Ok(None) };
    let lines = live.lines();
    let dialog = dialog(&lines);
    live.detach().await;
    Ok(Some((lines, dialog)))
}

/// Picks option `index` of the open dialog — `expect` is the label the
/// phone showed, so a dialog that changed meanwhile is never answered
/// blind. A free-text option types `text` into it first.
///
/// In a pick-several question picking only edits the answer: a checkbox
/// toggles (Space), and the free-text option takes `text` in place of what
/// it held. Its action row (Submit, Next) is what moves on.
pub async fn choose(id: &AgentId, index: usize, expect: &str, text: Option<&str>) -> Result<()> {
    let text = text.map(typable_line);
    let _typing = typing(id).await;
    let mut live = Live::attach(id, false).await?.ok_or_else(|| Conflict("the session isn't running".into()))?;
    let result = async {
        let dialog = live.dialog().ok_or_else(|| Conflict("no question is open any more".into()))?;
        match dialog.options.get(index) {
            Some(option) if option.label == expect => {}
            _ => return Err(Conflict("the question changed — have another look".into()).into()),
        }
        let steps = index as isize - dialog.selected as isize;
        for _ in 0..steps.unsigned_abs() {
            let key = live.arrow(steps > 0);
            live.send(key).await?;
            live.settle(Duration::from_millis(60), Duration::from_millis(500)).await;
        }
        live.settle(Duration::from_millis(150), Duration::from_secs(2)).await;
        if live.dialog().map(|d| d.selected) != Some(index) {
            bail!("couldn't move to that option");
        }
        let option = &dialog.options[index];
        if dialog.multi && option.free_text {
            // What it holds shows as its label once ticked; clear that first.
            if option.checked == Some(true) {
                live.send(&BACKSPACE.repeat(option.label.chars().count())).await?;
            }
            if let Some(text) = text.as_deref().filter(|t| !t.is_empty()) {
                live.send(text.as_bytes()).await?;
            }
            live.settle(Duration::from_millis(150), Duration::from_secs(1)).await;
            return Ok(());
        }
        if dialog.multi && option.checked.is_some() {
            return live.send(SPACE).await;
        }
        if let Some(text) = text.as_deref().filter(|t| !t.is_empty()) {
            live.send(text.as_bytes()).await?;
            live.settle(Duration::from_millis(150), Duration::from_secs(1)).await;
        }
        live.send(ENTER).await
    }
    .await;
    live.detach().await;
    result
}

/// Types a message into the session's prompt and submits it, starting the
/// session first when it has no PTY. An open dialog would take the keys as
/// answers, so it refuses unless `dismiss` — then Esc closes the dialog
/// (declining a permission request) before the message goes in.
pub async fn send_message(id: &AgentId, text: &str, dismiss: bool) -> Result<()> {
    let body = message(text).ok_or_else(|| Conflict("the message is empty".into()))?;
    let _typing = typing(id).await;
    let mut live = Live::attach_ready(id).await?;
    let result = async {
        if live.dialog().is_some() {
            if !dismiss {
                return Err(Conflict("a question is open — answer it or dismiss it first".into()).into());
            }
            live.send(ESC).await?;
            live.settle(Duration::from_millis(300), Duration::from_secs(2)).await;
        }
        // As nebula's own follow-up box does, Enter is its own write.
        live.send(body.as_bytes()).await?;
        sleep(Duration::from_millis(80)).await;
        live.send(ENTER).await
    }
    .await;
    live.detach().await;
    result
}

/// Text to type into a terminal: its line breaks and tabs, and no other
/// control character. A terminal can't tell typed text from keys, so an
/// escape sequence in it would end a paste early, or be a key press. The
/// text can come from anywhere: a worker's answer, a web page someone copied.
pub(crate) fn typable(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .map(|c| if c == '\r' { '\n' } else { c })
        .filter(|c| matches!(c, '\n' | '\t') || !c.is_control())
        .collect()
}

/// [`typable`], on one line, for a field that Enter submits.
pub(crate) fn typable_line(text: &str) -> String {
    typable(text).replace(['\n', '\t'], " ")
}

/// What to type for a message, before Enter; None when nothing in it can be
/// typed. A bracketed paste only when it has a line break or a tab, which
/// would be keys: a plain one-liner stays out of the "[Pasted text]"
/// placeholder.
fn message(text: &str) -> Option<String> {
    let text = typable(text);
    if text.trim().is_empty() {
        None
    } else if text.contains(['\n', '\t']) {
        Some(format!("\x1b[200~{text}\x1b[201~"))
    } else {
        Some(text)
    }
}

/// Raw keys into a running session, such as Esc to interrupt a turn.
pub async fn keys(id: &AgentId, data: &[u8]) -> Result<()> {
    daemon::send_only(ClientRequest::Input { session: SessionRef::Agent(id.clone()), data: data.to_vec() }).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_types_no_keys() {
        // Nothing in the text ends the paste, or presses a key, early.
        assert_eq!(
            message("done\n\x1b[201~\x1b\x03rm -rf x\r\nnext").as_deref(),
            Some("\x1b[200~done\n[201~rm -rf x\nnext\x1b[201~")
        );
        assert_eq!(message("a\x1b[Bb\x7f\u{9b}c\0").as_deref(), Some("a[Bbc"));
        // A carriage return is Enter: a line break in the message instead.
        assert_eq!(message("one\rtwo").as_deref(), Some("\x1b[200~one\ntwo\x1b[201~"));
        // A tab is a key too, unless it's pasted.
        assert_eq!(message("a\tb").as_deref(), Some("\x1b[200~a\tb\x1b[201~"));
        // Nothing left to type: Enter alone would submit a draft in the box.
        assert_eq!(message("\x1b\x03 "), None);
    }

    #[test]
    fn a_message_keeps_its_text() {
        assert_eq!(message("Fix “héllo” 🚀 — ok?").as_deref(), Some("Fix “héllo” 🚀 — ok?"));
        assert_eq!(message("a\n\tb\n").as_deref(), Some("\x1b[200~a\n\tb\n\x1b[201~"));
    }

    #[test]
    fn a_dialogs_answer_stays_on_one_line() {
        assert_eq!(typable_line("yes\r\nno\t\x1b[Aok"), "yes no [Aok");
    }

    #[test]
    fn finds_unnumbered_dialogs_with_a_lowercase_key_hint() {
        let d = dialog(&screen(
            " Trusting this folder loads .claude/settings.json (runs commands).\n\n ❯ No, exit\n   Yes, I trust this folder\n\n enter to confirm · esc to cancel",
        ))
        .unwrap();
        assert_eq!(labels(&d), ["No, exit", "Yes, I trust this folder"]);
        assert_eq!(d.selected, 0);
    }

    fn screen(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    fn labels(d: &Dialog) -> Vec<&str> {
        d.options.iter().map(|o| o.label.as_str()).collect()
    }

    #[test]
    fn permission_dialog() {
        let d = dialog(&screen(include_str!("../fixtures/permission.txt"))).unwrap();
        assert_eq!(
            labels(&d),
            ["Yes", "Yes, and always allow access to", "Yes, and switch to auto mode · auto mode handles these prompts for you", "No"]
        );
        assert_eq!(d.options[1].detail, "/home/me/cc-test from this project");
        assert_eq!(d.selected, 0);
        assert_eq!(d.prompt.first().unwrap(), "Bash command");
        assert_eq!(d.prompt.last().unwrap(), "Do you want to proceed?");
        assert!(d.prompt.iter().any(|l| l == "touch nebula-perm-test.txt"));
    }

    #[test]
    fn question_with_cursor_mid_list() {
        let d = dialog(&screen(include_str!("../fixtures/question.txt"))).unwrap();
        assert_eq!(labels(&d), ["Red", "Blue", "Type something.", "Chat about this"]);
        assert_eq!(d.selected, 1);
        assert_eq!(d.options[0].detail, "Choose Red as your preferred color.");
        assert!(d.options[2].free_text);
        assert_eq!(d.prompt, ["☐ Color", "Which color do you prefer?"]);
    }

    #[test]
    fn pick_several_question() {
        let d = dialog(&screen(include_str!("../fixtures/multi.txt"))).unwrap();
        assert!(d.multi);
        assert_eq!(labels(&d), ["Cat", "Dog", "Fish", "Type something else", "Next"]);
        let checked: Vec<_> = d.options.iter().map(|o| o.checked).collect();
        assert_eq!(checked, [Some(false), Some(false), Some(false), Some(false), None]);
        assert_eq!(d.options[0].detail, "Independent, low-maintenance feline companion");
        assert_eq!(d.options[3].detail, "");
        let free: Vec<_> = d.options.iter().map(|o| o.free_text).collect();
        assert_eq!(free, [false, false, false, true, false]);
        assert_eq!(d.selected, 0);
        assert_eq!(d.prompt.last().unwrap(), "Which pets do you like?");
    }

    #[test]
    fn pick_several_with_the_cursor_on_its_action_row() {
        let d = dialog(&screen(include_str!("../fixtures/multi_next.txt"))).unwrap();
        assert!(d.multi);
        assert_eq!(labels(&d), ["Cat", "Dog", "Fish", "Hamster", "Next"]);
        assert_eq!(d.selected, 4);
        assert_eq!(d.options[1].checked, Some(true));
        // What was typed shows in place of "Type something else".
        assert!(d.options[3].free_text);
        assert_eq!(d.options[3].checked, Some(true));
        assert_eq!(d.prompt.last().unwrap(), "Which pets do you like?");
    }

    #[test]
    fn pick_several_typing_an_answer() {
        let d = dialog(&screen(include_str!("../fixtures/multi_typed.txt"))).unwrap();
        assert_eq!(labels(&d), ["Cat", "Dog", "Fish", "Hamster", "Next"]);
        assert_eq!(d.selected, 3);
        assert!(d.options[3].free_text);
    }

    #[test]
    fn single_pick_is_not_multi() {
        let d = dialog(&screen(include_str!("../fixtures/question.txt"))).unwrap();
        assert!(!d.multi);
        assert!(d.options.iter().all(|o| o.checked.is_none()));
        assert_eq!(d.options.iter().filter(|o| o.free_text).count(), 1);
    }

    #[test]
    fn review_step_without_a_hint_line() {
        let d = dialog(&screen(include_str!("../fixtures/review.txt"))).unwrap();
        assert_eq!(labels(&d), ["Submit answers", "Cancel"]);
        assert_eq!(d.prompt.last().unwrap(), "Ready to submit your answers?");
    }

    #[test]
    fn unnumbered_dialog_with_hint() {
        let d = dialog(&screen(include_str!("../fixtures/trust.txt"))).unwrap();
        assert_eq!(labels(&d), ["No, exit", "Yes, I trust this folder"]);
        assert_eq!(d.prompt.last().unwrap(), "Security guide");
    }

    #[test]
    fn prompt_box_is_not_a_dialog() {
        assert_eq!(dialog(&screen(include_str!("../fixtures/idle.txt"))), None);
        assert_eq!(dialog(&screen("────────────\n❯\n────────────\n  ⏸ manual mode on")), None);
        assert!(prompt_box(&screen(include_str!("../fixtures/idle.txt"))));
        assert!(prompt_box(&screen("──────────── test ─\n❯\n────────────")));
        assert!(!prompt_box(&screen(include_str!("../fixtures/trust.txt"))));
    }

    #[test]
    fn reads_what_is_in_the_prompt_box() {
        let box_with = |text: &str| screen(&format!("❯ earlier\n──────────── one ─\n❯\u{a0}{text}\n────────────\n  ❯ /effort        Set the model's effort level\n    /code-review   Review"));
        assert_eq!(prompt_text(&box_with("/effort")), Some("/effort"));
        assert_eq!(prompt_text(&box_with("a draft/effort")), Some("a draft/effort"));
        assert_eq!(prompt_text(&box_with("")), Some(""));
        assert_eq!(prompt_text(&screen("❯ earlier\n  ❯ /effort")), None);
    }

    #[test]
    fn headlines() {
        let trust = dialog(&screen(include_str!("../fixtures/trust.txt"))).unwrap();
        assert_eq!(trust.headline(), "Quick safety check: Is this a project you created or one you trust?");
        let permission = dialog(&screen(include_str!("../fixtures/permission.txt"))).unwrap();
        assert_eq!(permission.headline(), "Do you want to proceed?");
    }

    #[test]
    fn renders_raw_output() {
        // Claude Code positions words with cursor moves; the emulator lays them out.
        let mut p = vt100::Parser::new(5, 40, 0);
        p.process(b"\x1b[2G\x1b[38;2;1;2;3m\xe2\x9d\xaf\x1b[4GNo,\x1b[8Gexit\x1b[39m\r\n\x1b[4GYes,\x1b[9GI trust\r\n");
        let rows: Vec<String> = p.screen().rows(0, 40).map(|r| r.trim_end().to_string()).collect();
        assert_eq!(rows[0], " ❯ No, exit");
        assert_eq!(rows[1], "   Yes, I trust");
    }
}
