//! A project's rules: what every change in it must meet ("account for
//! thousands of users"), kept on the PC rather than in the repo, and checked
//! by the agents themselves. Two Claude Code hooks do the enforcing (see
//! [`hook`]): every prompt brings the rules back into the agent's context,
//! and a turn that changed code can't end until the agent has checked its
//! work against each rule and recorded what it found (`nebula-remote rules
//! report`). The report is shown on the session's outcome card.
//!
//! One file per project. The server is the only writer; the hooks only read
//! them, and find a session's project by its checkout's path, which each
//! file keeps, so they never need to ask nebula. A project can also use
//! rules shared with others ([`shared`]).

pub mod hook;
pub mod install;
pub mod shared;
pub mod sync;

use crate::config::{data_dir, now_ms, write_private};
use crate::screen::Conflict;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

const MAX_TEXT_BYTES: usize = 2000;
const MAX_RULES: usize = 40;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Rules {
    /// The project's checkout, for a hook to know which project a session
    /// is in: kept current on every change.
    #[serde(default)]
    pub root: PathBuf,
    /// In the order they were added.
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// The shared sets it uses, by id. One that was deleted counts for nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sets: Vec<String>,
    /// The number the next rule gets. Numbers aren't reused, so a report on
    /// a deleted rule never answers a new one.
    #[serde(default)]
    pub next: u32,
    /// Goes up with every change, for a screen to see one cheaply.
    #[serde(default)]
    pub version: u64,
}

impl Rules {
    /// The rules agents are held to now, the ones not switched off: its own,
    /// then each shared set's.
    fn active(&self, sets: &[shared::Set]) -> Vec<Rule> {
        let shared = shared::of(self, sets).into_iter().flat_map(|s| &s.rules);
        self.rules.iter().chain(shared).filter(|r| r.enabled).cloned().collect()
    }
}

/// A project that holds its agents to rules.
#[derive(Debug, Clone)]
pub struct Held {
    pub project: String,
    pub root: PathBuf,
    /// The rules that are on, shared ones too.
    pub active: Vec<Rule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    /// `r1`, `r2`…: what an agent's report names it by. A shared rule's is
    /// `sr1`, `sr2`…
    pub id: String,
    /// Plain text, as typed.
    pub text: String,
    /// Off: kept, but agents aren't held to it.
    #[serde(default = "on")]
    pub enabled: bool,
    pub created_at: i64,
    /// When its text last changed: an edit names the one it was made on.
    pub updated_at: i64,
    /// When it was last switched on or off; 0: never.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub switched_at: i64,
    /// A shared rule's name on every machine; its `id` is this machine's.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub uid: String,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// The time of a change to something last changed at `last`: later, even
/// when that was on a machine whose clock is ahead.
fn after(last: i64) -> i64 {
    now_ms().max(last.saturating_add(1))
}

fn on() -> bool {
    true
}

/// A change to one rule.
#[derive(Debug, Default, Deserialize)]
pub struct Edit {
    pub text: Option<String>,
    /// The `updated_at` the new text was written over. When the rule has
    /// changed since (on another screen), the edit is refused rather than
    /// lose that change.
    pub base: Option<i64>,
    pub enabled: Option<bool>,
}

fn safe_id(id: &str) -> Result<()> {
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(Conflict("bad id".into()).into());
    }
    Ok(())
}

pub(crate) fn dir() -> PathBuf {
    data_dir().join("rules")
}

fn file_in(dir: &Path, project: &str) -> Result<PathBuf> {
    safe_id(project)?;
    Ok(dir.join(format!("{project}.json")))
}

fn load_in(dir: &Path, project: &str) -> Result<Rules> {
    let path = file_in(dir, project)?;
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("reading {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Rules::default()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Held while any rules file, a project's or the shared sets', is changed.
fn locked() -> MutexGuard<'static, ()> {
    static WRITING: Mutex<()> = Mutex::new(());
    WRITING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Writes a project's rules. Only while [`locked`].
fn save_in(dir: &Path, project: &str, root: &Path, rules: &mut Rules) -> Result<()> {
    rules.root = root.to_path_buf();
    rules.version += 1;
    write_private(&file_in(dir, project)?, &serde_json::to_vec_pretty(rules)?)
}

fn modify_in<T>(dir: &Path, project: &str, root: &Path, change: impl FnOnce(&mut Rules) -> Result<T>) -> Result<T> {
    let _writing = locked();
    let mut rules = load_in(dir, project)?;
    let out = change(&mut rules)?;
    save_in(dir, project, root, &mut rules)?;
    Ok(out)
}

fn clean_text(text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Conflict("the rule is empty".into()).into());
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(Conflict(format!("keep a rule under {MAX_TEXT_BYTES} characters: agents read every rule on every prompt")).into());
    }
    Ok(text.to_string())
}

fn new_rule(id: String, text: String) -> Rule {
    let at = now_ms();
    Rule { id, text, enabled: true, created_at: at, updated_at: at, switched_at: 0, uid: String::new() }
}

fn edit_rule(rules: &mut [Rule], id: &str, edit: Edit) -> Result<Rule> {
    let text = edit.text.as_deref().map(clean_text).transpose()?;
    let rule = rules.iter_mut().find(|r| r.id == id).ok_or_else(|| Conflict("that rule was deleted".into()))?;
    if let Some(text) = text.filter(|t| *t != rule.text) {
        if edit.base.is_some_and(|base| base != rule.updated_at) {
            return Err(Conflict("this rule was changed on another screen".into()).into());
        }
        rule.text = text;
        rule.updated_at = after(rule.updated_at);
    }
    if let Some(enabled) = edit.enabled.filter(|e| *e != rule.enabled) {
        rule.enabled = enabled;
        rule.switched_at = after(rule.switched_at);
    }
    Ok(rule.clone())
}

fn remove_rule(rules: &mut Vec<Rule>, id: &str) -> Result<()> {
    let before = rules.len();
    rules.retain(|r| r.id != id);
    if rules.len() == before {
        return Err(Conflict("that rule was deleted".into()).into());
    }
    Ok(())
}

fn add_in(dir: &Path, project: &str, root: &Path, text: &str) -> Result<Rule> {
    let text = clean_text(text)?;
    modify_in(dir, project, root, |rules| {
        if rules.rules.len() + shared::count_in(dir, rules)? >= MAX_RULES {
            return Err(Conflict(format!("a project can have {MAX_RULES} rules, shared ones counted: fold some together")).into());
        }
        let taken = rules.rules.iter().filter_map(|r| r.id.strip_prefix('r')?.parse::<u32>().ok()).max().unwrap_or(0);
        let number = rules.next.max(taken + 1).max(1);
        rules.next = number + 1;
        let rule = new_rule(format!("r{number}"), text);
        rules.rules.push(rule.clone());
        Ok(rule)
    })
}

fn edit_in(dir: &Path, project: &str, root: &Path, id: &str, edit: Edit) -> Result<Rule> {
    modify_in(dir, project, root, |rules| edit_rule(&mut rules.rules, id, edit))
}

fn remove_in(dir: &Path, project: &str, root: &Path, id: &str) -> Result<()> {
    modify_in(dir, project, root, |rules| remove_rule(&mut rules.rules, id))
}

/// Every project that has, or had, rules: switched off or deleted ones too.
pub(crate) fn listed_in(dir: &Path) -> Vec<(String, Rules)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let project = name.strip_suffix(".json")?;
            Some((project.to_string(), load_in(dir, project).ok()?))
        })
        .collect()
}

/// Every project with a rule on, its own or a shared one.
fn all_in(dir: &Path) -> Vec<Held> {
    let projects = listed_in(dir);
    if projects.is_empty() {
        return Vec::new();
    }
    let sets = shared::all_in(dir);
    projects
        .into_iter()
        .map(|(project, r)| Held { project, active: r.active(&sets), root: r.root })
        .filter(|h| !h.active.is_empty())
        .collect()
}

/// The rules a project's agents are held to now, shared ones too.
fn active_in(dir: &Path, rules: &Rules) -> Vec<Rule> {
    rules.active(&if rules.sets.is_empty() { Vec::new() } else { shared::all_in(dir) })
}

/// The project's rules, in the order they were added.
pub fn load(project: &str) -> Result<Rules> {
    load_in(&dir(), project)
}

/// Adds a rule; returns it. `root` is the project's checkout.
pub fn add(project: &str, root: &Path, text: &str) -> Result<Rule> {
    add_in(&dir(), project, root, text)
}

/// Changes a rule's text, or switches it on or off; returns it as it is now.
pub fn edit(project: &str, root: &Path, id: &str, edit: Edit) -> Result<Rule> {
    edit_in(&dir(), project, root, id, edit)
}

pub fn remove(project: &str, root: &Path, id: &str) -> Result<()> {
    remove_in(&dir(), project, root, id)
}

/// Every project with a rule on, and the ones that are.
pub fn all() -> Vec<Held> {
    all_in(&dir())
}

/// Whether any project holds its agents to a rule.
pub fn any() -> bool {
    !all().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn temp(name: &str) -> PathBuf {
        let mut bytes = [0u8; 6];
        rand::fill(&mut bytes);
        let dir = std::env::temp_dir().join(format!("nebula-remote-{name}-{}", hex::encode(bytes)));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn adds_edits_switches_off_and_deletes() {
        let dir = temp("rules");
        let root = Path::new("/home/me/projects/app");
        let one = add_in(&dir, "p1", root, "  Account for thousands of users.\n").unwrap();
        assert_eq!(one.id, "r1");
        assert_eq!(one.text, "Account for thousands of users.");
        let two = add_in(&dir, "p1", root, "No new dependencies without saying why.").unwrap();
        assert_eq!(two.id, "r2");

        let edited = edit_in(&dir, "p1", root, "r1", Edit { text: Some("Scale to 10k users.".into()), base: Some(one.updated_at), enabled: None }).unwrap();
        assert!(edited.updated_at > one.updated_at);
        let off = edit_in(&dir, "p1", root, "r2", Edit { enabled: Some(false), ..Edit::default() }).unwrap();
        assert!(!off.enabled);
        assert_eq!(off.updated_at, two.updated_at, "switching off isn't an edit of the text");

        let rules = load_in(&dir, "p1").unwrap();
        assert_eq!(rules.root, root);
        assert_eq!(rules.active(&[]).iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["r1"]);
        assert_eq!(rules.version, 4);

        remove_in(&dir, "p1", root, "r1").unwrap();
        assert!(remove_in(&dir, "p1", root, "r1").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn numbers_are_never_reused() {
        let dir = temp("rules");
        let root = Path::new("/p");
        add_in(&dir, "p1", root, "one").unwrap();
        add_in(&dir, "p1", root, "two").unwrap();
        remove_in(&dir, "p1", root, "r2").unwrap();
        assert_eq!(add_in(&dir, "p1", root, "three").unwrap().id, "r3");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_edit_over_a_newer_one_is_refused() {
        let dir = temp("rules");
        let root = Path::new("/p");
        let rule = add_in(&dir, "p1", root, "one").unwrap();
        edit_in(&dir, "p1", root, "r1", Edit { text: Some("two".into()), base: Some(rule.updated_at), enabled: None }).unwrap();
        let stale = edit_in(&dir, "p1", root, "r1", Edit { text: Some("three".into()), base: Some(rule.updated_at), enabled: None });
        assert!(stale.unwrap_err().downcast_ref::<Conflict>().is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn empty_rules_long_rules_and_bad_ids_are_refused() {
        let dir = temp("rules");
        let root = Path::new("/p");
        assert!(add_in(&dir, "p1", root, " \n ").is_err());
        assert!(add_in(&dir, "p1", root, &"x".repeat(MAX_TEXT_BYTES + 1)).is_err());
        assert!(add_in(&dir, "../x", root, "hi").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_projects_with_a_rule_on_are_listed() {
        let dir = temp("rules");
        add_in(&dir, "p1", Path::new("/a"), "one").unwrap();
        add_in(&dir, "p2", Path::new("/b"), "two").unwrap();
        edit_in(&dir, "p2", Path::new("/b"), "r1", Edit { enabled: Some(false), ..Edit::default() }).unwrap();
        let all = all_in(&dir);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].project, "p1");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
