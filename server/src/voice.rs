//! Speaking at the PC: a short alert when a session needs you or is done
//! ("Wrath Set Piece is done"), and the orchestrator's answer to what you
//! said to it. Everything goes through `nebula-say` (Piper), one line at a
//! time; alerts that land together are read as one sentence.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

/// How long to wait for more alerts before speaking, so a burst of
/// finishes is one sentence instead of a queue of them.
const GATHER: Duration = Duration::from_millis(1500);
/// The longest one line may speak for.
const SAY_TIMEOUT: Duration = Duration::from_secs(120);

enum Line {
    Alert { name: String, waiting: bool },
    Reply(String),
}

pub struct Speaker {
    tx: mpsc::UnboundedSender<Line>,
}

impl Speaker {
    pub fn start() -> Arc<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(run(rx));
        Arc::new(Self { tx })
    }

    /// "`name` needs you" (`waiting`) or "`name` is done".
    pub fn alert(&self, name: &str, waiting: bool) {
        let _ = self.tx.send(Line::Alert { name: name.to_string(), waiting });
    }

    /// Something to read out as is.
    pub fn reply(&self, text: String) {
        let _ = self.tx.send(Line::Reply(text));
    }
}

async fn run(mut rx: mpsc::UnboundedReceiver<Line>) {
    while let Some(first) = rx.recv().await {
        let mut batch = vec![first];
        let deadline = tokio::time::Instant::now() + GATHER;
        while let Ok(Some(line)) = tokio::time::timeout_at(deadline, rx.recv()).await {
            batch.push(line);
        }
        for text in phrase(batch) {
            say(&text).await;
        }
    }
}

/// Replies first, as they come; then who needs you; then who's done.
fn phrase(batch: Vec<Line>) -> Vec<String> {
    let mut replies = Vec::new();
    let mut waiting: Vec<String> = Vec::new();
    let mut done: Vec<String> = Vec::new();
    for line in batch {
        match line {
            Line::Reply(text) => replies.push(text),
            Line::Alert { name, waiting: true } => {
                done.retain(|n| n != &name);
                if !waiting.contains(&name) {
                    waiting.push(name);
                }
            }
            Line::Alert { name, waiting: false } => {
                if !waiting.contains(&name) && !done.contains(&name) {
                    done.push(name);
                }
            }
        }
    }
    let mut out = replies;
    if !waiting.is_empty() {
        let verb = if waiting.len() == 1 { "needs" } else { "need" };
        out.push(format!("{} {verb} you.", join(&waiting)));
    }
    if !done.is_empty() {
        let verb = if done.len() == 1 { "is" } else { "are" };
        out.push(format!("{} {verb} done.", join(&done)));
    }
    out
}

/// "A", "A and B", "A, B and C".
fn join(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// `$NEBULA_REMOTE_SAY`, else `~/.local/bin/nebula-say` (a systemd user
/// service's PATH doesn't have `~/.local/bin`), else whatever PATH finds.
fn say_command() -> PathBuf {
    if let Some(cmd) = std::env::var_os("NEBULA_REMOTE_SAY") {
        return cmd.into();
    }
    if let Some(home) = std::env::var_os("HOME") {
        let local = PathBuf::from(home).join(".local/bin/nebula-say");
        if local.exists() {
            return local;
        }
    }
    "nebula-say".into()
}

async fn say(text: &str) {
    let spawned = tokio::process::Command::new(say_command())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => {
            tracing::warn!(error = %e, "couldn't run nebula-say; run `make install-service`");
            return;
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes()).await;
    }
    if tokio::time::timeout(SAY_TIMEOUT, child.wait()).await.is_err() {
        tracing::warn!("nebula-say ran too long; stopped it");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert(name: &str, waiting: bool) -> Line {
        Line::Alert { name: name.into(), waiting }
    }

    #[test]
    fn bursts_become_one_sentence_each() {
        let out = phrase(vec![
            alert("Wrath", false),
            alert("Limbo", false),
            Line::Reply("Sent it.".into()),
            alert("Gluttony", true),
            alert("Treachery", false),
        ]);
        assert_eq!(out, ["Sent it.", "Gluttony needs you.", "Wrath, Limbo and Treachery are done."]);
    }

    #[test]
    fn waiting_wins_over_done_for_the_same_session() {
        assert_eq!(phrase(vec![alert("Wrath", false), alert("Wrath", true)]), ["Wrath needs you."]);
        assert_eq!(phrase(vec![alert("Wrath", true), alert("Wrath", false)]), ["Wrath needs you."]);
        assert_eq!(phrase(vec![alert("A", true), alert("B", true)]), ["A and B need you."]);
    }
}
