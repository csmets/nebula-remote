//! What a session's terminal shows right now, and acting on it the way a
//! person at the keyboard would: picking an option in a permission dialog
//! or question, typing a reply.
//!
//! The screen is rebuilt by attaching to the PTY at its own size (so nothing
//! is resized) and replaying its scrollback into a terminal emulator.

use crate::daemon::{self, Connection, Writer};
use anyhow::{bail, Context, Result};
use nebula_core::{AgentId, ClientRequest, ServerEvent, SessionRef};
use serde::Serialize;
use std::time::Duration;
use tokio::sync::mpsc;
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

const ESC: &[u8] = b"\x1b";
const ENTER: &[u8] = b"\r";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Dialog {
    /// The text above the options: the question, or the command to approve.
    pub prompt: Vec<String>,
    pub options: Vec<DialogOption>,
    pub selected: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DialogOption {
    pub label: String,
    /// Wrapped continuation or the description under the label.
    pub detail: String,
    /// Claude's "Type something." option: choosing it takes typed text.
    pub free_text: bool,
}

/// Finds an open select dialog — Claude's permission prompts, questions,
/// and their review step — from the cursor (`❯`) on its highlighted option.
/// Options share that option's column; deeper lines continue the one above.
pub fn dialog(lines: &[String]) -> Option<Dialog> {
    let cursor = lines.iter().rposition(|l| marker(l).is_some())?;
    let (before, after) = marker(&lines[cursor])?;
    let column = before + 1 + indent(after);

    let mut options: Vec<(String, Vec<String>)> = vec![(after.trim().to_string(), Vec::new())];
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
            std::cmp::Ordering::Greater => pending.insert(0, line.trim().to_string()),
            std::cmp::Ordering::Equal => {
                options.insert(0, (line.trim().to_string(), std::mem::take(&mut pending)));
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
            std::cmp::Ordering::Greater => options.last_mut()?.1.push(line.trim().to_string()),
            std::cmp::Ordering::Equal => options.push((line.trim().to_string(), Vec::new())),
            std::cmp::Ordering::Less => break,
        }
    }

    // A numbered list, or a key hint under it, tells a dialog from the
    // prompt box (which also starts with `❯`).
    let numbered = options.iter().all(|(label, _)| number(label).is_some());
    if options.len() < 2 || !(numbered || hint) {
        return None;
    }
    let options = options
        .into_iter()
        .map(|(label, detail)| {
            let label = number(&label).unwrap_or(&label).to_string();
            DialogOption {
                free_text: label.starts_with("Type something"),
                label,
                detail: detail.join(" "),
            }
        })
        .collect();
    Some(Dialog { prompt: prompt(lines, first), options, selected })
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
pub async fn choose(id: &AgentId, index: usize, expect: &str, text: Option<&str>) -> Result<()> {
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
        if let Some(text) = text.filter(|t| !t.is_empty()) {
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
    let mut live = match Live::attach(id, false).await? {
        Some(live) => live,
        None => {
            let mut live = Live::attach(id, true).await?.context("nebula could not start the session")?;
            live.until_ready().await?;
            live
        }
    };
    let result = async {
        if live.dialog().is_some() {
            if !dismiss {
                return Err(Conflict("a question is open — answer it or dismiss it first".into()).into());
            }
            live.send(ESC).await?;
            live.settle(Duration::from_millis(300), Duration::from_secs(2)).await;
        }
        // As nebula's own follow-up box does: a bracketed paste only for
        // several lines (a one-liner stays out of the "[Pasted text]"
        // placeholder), and Enter as its own write.
        let body = if text.contains('\n') {
            format!("\x1b[200~{text}\x1b[201~")
        } else {
            text.to_string()
        };
        live.send(body.as_bytes()).await?;
        sleep(Duration::from_millis(80)).await;
        live.send(ENTER).await
    }
    .await;
    live.detach().await;
    result
}

/// Raw keys into a running session, such as Esc to interrupt a turn.
pub async fn keys(id: &AgentId, data: &[u8]) -> Result<()> {
    daemon::send_only(ClientRequest::Input { session: SessionRef::Agent(id.clone()), data: data.to_vec() }).await
}

#[cfg(test)]
mod tests {
    use super::*;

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
