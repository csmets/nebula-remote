//! A project's notes: things to do or remember, jotted down on the phone
//! while away and read back at the PC. Each note is a task item that can be
//! ticked off, and the sessions started from it are kept on it, so a note
//! shows the work it led to.
//!
//! Kept on the PC, one file per project. Only the server writes them, so a
//! lock in this process is enough.

use crate::config::{data_dir, now_ms, write_private};
use crate::screen::Conflict;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_NOTES: usize = 1000;
const MAX_SESSIONS: usize = 50;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Notes {
    /// Oldest first.
    #[serde(default)]
    pub notes: Vec<Note>,
    /// Goes up with every change, for a screen to see one cheaply.
    #[serde(default)]
    pub version: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    /// Plain text, as typed.
    pub text: String,
    #[serde(default)]
    pub done: bool,
    pub created_at: i64,
    /// When its text last changed: an edit names the one it was made on.
    pub updated_at: i64,
    /// Sessions started from it, oldest first.
    #[serde(default)]
    pub sessions: Vec<String>,
}

/// A change to one note.
#[derive(Debug, Default, Deserialize)]
pub struct Edit {
    pub text: Option<String>,
    /// The `updated_at` the new text was written over. When the note has
    /// changed since (on another screen), the edit is refused rather than
    /// lose that change.
    pub base: Option<i64>,
    pub done: Option<bool>,
}

fn safe_id(id: &str) -> Result<()> {
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(Conflict("bad id".into()).into());
    }
    Ok(())
}

fn dir() -> PathBuf {
    data_dir().join("notes")
}

fn file_in(dir: &Path, project: &str) -> Result<PathBuf> {
    safe_id(project)?;
    Ok(dir.join(format!("{project}.json")))
}

fn load_in(dir: &Path, project: &str) -> Result<Notes> {
    let path = file_in(dir, project)?;
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("reading {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Notes::default()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

fn modify_in<T>(dir: &Path, project: &str, change: impl FnOnce(&mut Notes) -> Result<T>) -> Result<T> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let path = file_in(dir, project)?;
    let mut notes = load_in(dir, project)?;
    let out = change(&mut notes)?;
    notes.version += 1;
    write_private(&path, &serde_json::to_vec(&notes)?)?;
    Ok(out)
}

fn clean_text(text: &str) -> Result<String> {
    // Trailing spaces and blank lines go; the text's own layout stays.
    let text = text.trim_end().trim_start_matches(['\n', '\r']);
    if text.trim().is_empty() {
        return Err(Conflict("the note is empty".into()).into());
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(Conflict(format!("the note is too long (over {} KB)", MAX_TEXT_BYTES / 1024)).into());
    }
    Ok(text.to_string())
}

fn new_id(taken: impl Fn(&str) -> bool) -> String {
    loop {
        let mut bytes = [0u8; 4];
        rand::fill(&mut bytes);
        let id = format!("n{}", hex::encode(bytes));
        if !taken(&id) {
            return id;
        }
    }
}

fn find<'a>(notes: &'a mut Notes, id: &str) -> Result<&'a mut Note> {
    notes
        .notes
        .iter_mut()
        .find(|n| n.id == id)
        .ok_or_else(|| Conflict("that note was deleted".into()).into())
}

fn add_in(dir: &Path, project: &str, text: &str) -> Result<Note> {
    let text = clean_text(text)?;
    modify_in(dir, project, |notes| {
        if notes.notes.len() >= MAX_NOTES {
            return Err(Conflict("this project has too many notes: delete some done ones".into()).into());
        }
        let at = now_ms();
        let note = Note {
            id: new_id(|id| notes.notes.iter().any(|n| n.id == id)),
            text,
            done: false,
            created_at: at,
            updated_at: at,
            sessions: vec![],
        };
        notes.notes.push(note.clone());
        Ok(note)
    })
}

fn edit_in(dir: &Path, project: &str, id: &str, edit: Edit) -> Result<Note> {
    let text = edit.text.as_deref().map(clean_text).transpose()?;
    modify_in(dir, project, |notes| {
        let note = find(notes, id)?;
        if let Some(text) = text {
            if edit.base.is_some_and(|base| base != note.updated_at) && text != note.text {
                return Err(Conflict("this note was changed on another screen".into()).into());
            }
            if text != note.text {
                note.text = text;
                note.updated_at = now_ms().max(note.updated_at + 1);
            }
        }
        if let Some(done) = edit.done {
            note.done = done;
        }
        Ok(note.clone())
    })
}

fn remove_in(dir: &Path, project: &str, id: &str) -> Result<()> {
    modify_in(dir, project, |notes| {
        let before = notes.notes.len();
        notes.notes.retain(|n| n.id != id);
        if notes.notes.len() == before {
            return Err(Conflict("that note was deleted".into()).into());
        }
        Ok(())
    })
}

fn link_in(dir: &Path, project: &str, id: &str, agent: &str) -> Result<()> {
    modify_in(dir, project, |notes| {
        let note = find(notes, id)?;
        if !note.sessions.iter().any(|s| s == agent) {
            note.sessions.push(agent.to_string());
            if note.sessions.len() > MAX_SESSIONS {
                note.sessions.remove(0);
            }
        }
        Ok(())
    })
}

/// The project's notes, oldest first.
pub fn load(project: &str) -> Result<Notes> {
    load_in(&dir(), project)
}

/// Adds a note; returns it.
pub fn add(project: &str, text: &str) -> Result<Note> {
    add_in(&dir(), project, text)
}

/// Changes a note's text, or ticks it off; returns it as it is now.
pub fn edit(project: &str, id: &str, edit: Edit) -> Result<Note> {
    edit_in(&dir(), project, id, edit)
}

pub fn remove(project: &str, id: &str) -> Result<()> {
    remove_in(&dir(), project, id)
}

/// Records a session started from the note.
pub fn link(project: &str, id: &str, agent: &str) -> Result<()> {
    link_in(&dir(), project, id, agent)
}

/// Whether the project has a note by that id.
pub fn exists(project: &str, id: &str) -> bool {
    load(project).is_ok_and(|n| n.notes.iter().any(|n| n.id == id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let mut bytes = [0u8; 6];
        rand::fill(&mut bytes);
        let dir = std::env::temp_dir().join(format!("nebula-remote-notes-{}", hex::encode(bytes)));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn adds_edits_ticks_off_and_deletes() {
        let dir = temp();
        let note = add_in(&dir, "p1", "\n\n  - fix the login\n  - then the logout  \n\n").unwrap();
        assert_eq!(note.text, "  - fix the login\n  - then the logout");
        assert!(!note.done);

        let edited = edit_in(&dir, "p1", &note.id, Edit { text: Some("fix the login".into()), base: Some(note.updated_at), done: None }).unwrap();
        assert_eq!(edited.text, "fix the login");
        assert!(edited.updated_at > note.updated_at);

        let ticked = edit_in(&dir, "p1", &note.id, Edit { done: Some(true), ..Edit::default() }).unwrap();
        assert!(ticked.done);
        assert_eq!(ticked.updated_at, edited.updated_at, "ticking off isn't an edit of the text");

        let loaded = load_in(&dir, "p1").unwrap();
        assert_eq!(loaded.notes.len(), 1);
        assert_eq!(loaded.version, 3);

        remove_in(&dir, "p1", &note.id).unwrap();
        assert!(load_in(&dir, "p1").unwrap().notes.is_empty());
        assert!(remove_in(&dir, "p1", &note.id).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_edit_over_a_newer_one_is_refused() {
        let dir = temp();
        let note = add_in(&dir, "p1", "one").unwrap();
        let phone = edit_in(&dir, "p1", &note.id, Edit { text: Some("two".into()), base: Some(note.updated_at), done: None }).unwrap();
        // The PC still had the first text open.
        let pc = edit_in(&dir, "p1", &note.id, Edit { text: Some("three".into()), base: Some(note.updated_at), done: None });
        assert!(pc.unwrap_err().downcast_ref::<Conflict>().is_some());
        // Saving what's already there is no conflict.
        edit_in(&dir, "p1", &note.id, Edit { text: Some("two".into()), base: Some(note.updated_at), done: None }).unwrap();
        assert_eq!(load_in(&dir, "p1").unwrap().notes[0].text, phone.text);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn empty_notes_and_bad_ids_are_refused() {
        let dir = temp();
        assert!(add_in(&dir, "p1", " \n\t ").is_err());
        assert!(add_in(&dir, "../x", "hi").is_err());
        assert!(add_in(&dir, "", "hi").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sessions_link_once() {
        let dir = temp();
        let note = add_in(&dir, "p1", "do it").unwrap();
        link_in(&dir, "p1", &note.id, "a1").unwrap();
        link_in(&dir, "p1", &note.id, "a1").unwrap();
        link_in(&dir, "p1", &note.id, "a2").unwrap();
        assert_eq!(load_in(&dir, "p1").unwrap().notes[0].sessions, ["a1", "a2"]);
        assert!(link_in(&dir, "p1", "nope", "a3").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
