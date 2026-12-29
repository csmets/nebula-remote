//! SHARED RULE SETS: rules written once and held to in several projects
//! ("Production web apps"). A project uses a set by listing its id in its
//! own rules file, which is also what lets a hook find a project that has
//! only shared rules.
//!
//! - All the sets are in one file, `<data>/rules/shared/sets.json`, a folder
//!   down so it's never read as a project's.
//! - Shared rules are numbered `sr1`, `sr2`… across every set, so a report's
//!   `r1` is always the project's own and `sr1` means one rule everywhere.
//! - A change to a set reaches each project that uses it at once: hooks read
//!   the file every time.

use super::{clean_text, edit_rule, listed_in, load_in, locked, new_rule, remove_rule, safe_id, save_in, Edit, Rule, Rules, MAX_RULES};
use crate::config::write_private;
use crate::screen::Conflict;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX_NAME: usize = 60;
const MAX_SETS: usize = 40;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Set {
    /// Random, so a project still naming a deleted set never gets another.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub rules: Vec<Rule>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Sets {
    #[serde(default)]
    sets: Vec<Set>,
    /// The number the next shared rule gets, never reused.
    #[serde(default)]
    next: u32,
}

/// A set, and the projects that use it.
#[derive(Debug, Clone, Serialize)]
pub struct Used {
    #[serde(flatten)]
    pub set: Set,
    pub projects: Vec<String>,
}

fn path_in(dir: &Path) -> PathBuf {
    dir.join("shared").join("sets.json")
}

fn read_in(dir: &Path) -> Result<Sets> {
    let path = path_in(dir);
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("reading {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Sets::default()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

fn write_in(dir: &Path, sets: &Sets) -> Result<()> {
    write_private(&path_in(dir), &serde_json::to_vec_pretty(sets)?)
}

fn find<'a>(sets: &'a mut Sets, id: &str) -> Result<&'a mut Set> {
    sets.sets.iter_mut().find(|s| s.id == id).ok_or_else(|| Conflict("that shared set was deleted".into()).into())
}

fn clean_name(name: &str) -> Result<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(Conflict("give the set a name".into()).into());
    }
    if name.chars().count() > MAX_NAME {
        return Err(Conflict(format!("keep the name under {MAX_NAME} characters")).into());
    }
    Ok(name)
}

fn name_free(sets: &Sets, name: &str, except: Option<&str>) -> Result<()> {
    if sets.sets.iter().any(|s| Some(s.id.as_str()) != except && s.name.to_lowercase() == name.to_lowercase()) {
        return Err(Conflict(format!("there's already a shared set called {name}")).into());
    }
    Ok(())
}

fn too_many(who: &str) -> anyhow::Error {
    Conflict(format!("{who} would have more than {MAX_RULES} rules, its shared ones counted: agents check every one")).into()
}

/// Every set, for reading many projects' rules at once. When the file can't
/// be read, projects go by their own rules and the reason goes to stderr.
pub(super) fn all_in(dir: &Path) -> Vec<Set> {
    read_in(dir).map(|s| s.sets).unwrap_or_else(|e| {
        eprintln!("nebula-remote rules: shared rules are left out: {e:#}");
        Vec::new()
    })
}

/// The sets a project uses, in the order it took them on.
pub(super) fn of<'a>(rules: &Rules, sets: &'a [Set]) -> Vec<&'a Set> {
    rules.sets.iter().filter_map(|id| sets.iter().find(|s| &s.id == id)).collect()
}

/// How many rules a project has, shared ones counted, on or off.
pub(super) fn count(rules: &Rules, sets: &[Set]) -> usize {
    rules.rules.len() + of(rules, sets).iter().map(|s| s.rules.len()).sum::<usize>()
}

/// How many shared rules a project has. An unreadable file is an error here,
/// as this decides whether another rule may be added.
pub(super) fn count_in(dir: &Path, rules: &Rules) -> Result<usize> {
    if rules.sets.is_empty() {
        return Ok(0);
    }
    Ok(of(rules, &read_in(dir)?.sets).iter().map(|s| s.rules.len()).sum())
}

fn list_in(dir: &Path) -> Result<Vec<Used>> {
    let projects = listed_in(dir);
    let using = |id: &str| projects.iter().filter(|(_, r)| r.sets.iter().any(|s| s == id)).map(|(p, _)| p.clone()).collect();
    Ok(read_in(dir)?.sets.into_iter().map(|set| Used { projects: using(&set.id), set }).collect())
}

/// Makes a set, used by `project` from the start.
fn create_in(dir: &Path, project: &str, root: &Path, name: &str) -> Result<Set> {
    let name = clean_name(name)?;
    let _writing = locked();
    let mut sets = read_in(dir)?;
    name_free(&sets, &name, None)?;
    if sets.sets.len() >= MAX_SETS {
        return Err(Conflict(format!("there can be {MAX_SETS} shared sets: fold some together")).into());
    }
    let mut rules = load_in(dir, project)?;
    let mut bytes = [0u8; 8];
    rand::fill(&mut bytes);
    let set = Set { id: hex::encode(bytes), name, rules: Vec::new() };
    sets.sets.push(set.clone());
    write_in(dir, &sets)?;
    rules.sets.push(set.id.clone());
    save_in(dir, project, root, &mut rules)?;
    Ok(set)
}

fn attach_in(dir: &Path, project: &str, root: &Path, id: &str, on: bool) -> Result<()> {
    safe_id(id)?;
    let _writing = locked();
    let mut sets = read_in(dir)?;
    let mut rules = load_in(dir, project)?;
    if rules.sets.iter().any(|s| s == id) == on {
        return Ok(());
    }
    if on {
        find(&mut sets, id)?;
        // Ones deleted since are dropped on the way.
        rules.sets.retain(|s| sets.sets.iter().any(|set| &set.id == s));
        rules.sets.push(id.to_string());
        if count(&rules, &sets.sets) > MAX_RULES {
            return Err(too_many("this project"));
        }
    } else {
        rules.sets.retain(|s| s != id);
    }
    save_in(dir, project, root, &mut rules)
}

fn modify_in<T>(dir: &Path, change: impl FnOnce(&mut Sets) -> Result<T>) -> Result<T> {
    let _writing = locked();
    let mut sets = read_in(dir)?;
    let out = change(&mut sets)?;
    write_in(dir, &sets)?;
    Ok(out)
}

fn rename_in(dir: &Path, id: &str, name: &str) -> Result<()> {
    let name = clean_name(name)?;
    modify_in(dir, |sets| {
        find(sets, id)?;
        name_free(sets, &name, Some(id))?;
        find(sets, id)?.name = name;
        Ok(())
    })
}

/// Projects still naming it are left as they are: a set that isn't there
/// holds nobody to anything.
fn delete_in(dir: &Path, id: &str) -> Result<()> {
    modify_in(dir, |sets| {
        find(sets, id)?;
        sets.sets.retain(|s| s.id != id);
        Ok(())
    })
}

fn add_in(dir: &Path, id: &str, text: &str) -> Result<Rule> {
    let text = clean_text(text)?;
    modify_in(dir, |sets| {
        if find(sets, id)?.rules.len() >= MAX_RULES {
            return Err(too_many("this set"));
        }
        for (_, rules) in listed_in(dir).iter().filter(|(_, r)| r.sets.iter().any(|s| s == id)) {
            if count(rules, &sets.sets) >= MAX_RULES {
                let name = rules.root.file_name().map(|n| n.to_string_lossy().into_owned());
                return Err(too_many(name.as_deref().unwrap_or("a project that uses this set")));
            }
        }
        let taken = sets.sets.iter().flat_map(|s| &s.rules).filter_map(|r| r.id.strip_prefix("sr")?.parse::<u32>().ok()).max().unwrap_or(0);
        let number = sets.next.max(taken + 1);
        sets.next = number + 1;
        let rule = new_rule(format!("sr{number}"), text);
        find(sets, id)?.rules.push(rule.clone());
        Ok(rule)
    })
}

fn edit_in(dir: &Path, id: &str, rule: &str, edit: Edit) -> Result<Rule> {
    modify_in(dir, |sets| edit_rule(&mut find(sets, id)?.rules, rule, edit))
}

fn remove_in(dir: &Path, id: &str, rule: &str) -> Result<()> {
    modify_in(dir, |sets| remove_rule(&mut find(sets, id)?.rules, rule))
}

/// Every set, with the projects that use it.
pub fn list() -> Result<Vec<Used>> {
    list_in(&super::dir())
}

/// The sets a project uses.
pub fn used_by(rules: &Rules) -> Vec<Set> {
    of(rules, &all_in(&super::dir())).into_iter().cloned().collect()
}

/// Makes a set and has `project`, whose checkout is `root`, use it.
pub fn create(project: &str, root: &Path, name: &str) -> Result<Set> {
    create_in(&super::dir(), project, root, name)
}

/// Has a project use a set, or stop.
pub fn attach(project: &str, root: &Path, id: &str, on: bool) -> Result<()> {
    attach_in(&super::dir(), project, root, id, on)
}

pub fn rename(id: &str, name: &str) -> Result<()> {
    rename_in(&super::dir(), id, name)
}

/// Deletes a set and its rules, for every project that uses it.
pub fn delete(id: &str) -> Result<()> {
    delete_in(&super::dir(), id)
}

pub fn add(id: &str, text: &str) -> Result<Rule> {
    add_in(&super::dir(), id, text)
}

pub fn edit(id: &str, rule: &str, edit: Edit) -> Result<Rule> {
    edit_in(&super::dir(), id, rule, edit)
}

pub fn remove(id: &str, rule: &str) -> Result<()> {
    remove_in(&super::dir(), id, rule)
}

#[cfg(test)]
mod tests {
    use super::super::{add_in as add_own, all_in as held_in, tests::temp};
    use super::*;

    fn held(dir: &Path, project: &str) -> Vec<String> {
        held_in(dir).into_iter().find(|h| h.project == project).map(|h| h.active.into_iter().map(|r| r.id).collect()).unwrap_or_default()
    }

    #[test]
    fn a_set_holds_every_project_that_uses_it() {
        let dir = temp("rules-shared");
        let (a, b) = (Path::new("/a"), Path::new("/b"));
        add_own(&dir, "p1", a, "own").unwrap();
        let set = create_in(&dir, "p1", a, "  Web   apps ").unwrap();
        assert_eq!(set.name, "Web apps");
        let rule = add_in(&dir, &set.id, "Works on a phone.").unwrap();
        assert_eq!(held(&dir, "p1"), ["r1", "sr1"]);
        assert!(held(&dir, "p2").is_empty());

        // p2 has no rules of its own: the shared one is enough.
        attach_in(&dir, "p2", b, &set.id, true).unwrap();
        attach_in(&dir, "p2", b, &set.id, true).unwrap();
        assert_eq!(held(&dir, "p2"), ["sr1"]);
        let mut users = list_in(&dir).unwrap().remove(0).projects;
        users.sort();
        assert_eq!(users, ["p1", "p2"]);

        // Switched off, reworded: for both.
        edit_in(&dir, &set.id, "sr1", Edit { enabled: Some(false), ..Edit::default() }).unwrap();
        assert_eq!(held(&dir, "p1"), ["r1"]);
        assert!(held(&dir, "p2").is_empty());
        edit_in(&dir, &set.id, "sr1", Edit { enabled: Some(true), text: Some("Works on any phone.".into()), base: Some(rule.updated_at) }).unwrap();
        assert!(edit_in(&dir, &set.id, "sr1", Edit { text: Some("stale".into()), base: Some(rule.updated_at), enabled: None }).is_err());
        assert_eq!(held(&dir, "p2"), ["sr1"]);

        attach_in(&dir, "p1", a, &set.id, false).unwrap();
        assert_eq!(held(&dir, "p1"), ["r1"]);
        delete_in(&dir, &set.id).unwrap();
        assert!(held(&dir, "p2").is_empty());
        assert!(attach_in(&dir, "p1", a, &set.id, true).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn shared_numbers_are_one_run_and_never_reused() {
        let dir = temp("rules-shared");
        let one = create_in(&dir, "p1", Path::new("/a"), "One").unwrap();
        let two = create_in(&dir, "p1", Path::new("/a"), "Two").unwrap();
        assert_eq!(add_in(&dir, &one.id, "x").unwrap().id, "sr1");
        assert_eq!(add_in(&dir, &two.id, "y").unwrap().id, "sr2");
        delete_in(&dir, &two.id).unwrap();
        assert_eq!(add_in(&dir, &one.id, "z").unwrap().id, "sr3");
        remove_in(&dir, &one.id, "sr1").unwrap();
        assert!(remove_in(&dir, &one.id, "sr1").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn names_are_checked() {
        let dir = temp("rules-shared");
        let one = create_in(&dir, "p1", Path::new("/a"), "One").unwrap();
        create_in(&dir, "p1", Path::new("/a"), "Two").unwrap();
        assert!(create_in(&dir, "p1", Path::new("/a"), "one").is_err());
        assert!(create_in(&dir, "p1", Path::new("/a"), " ").is_err());
        assert!(rename_in(&dir, &one.id, "TWO").is_err());
        rename_in(&dir, &one.id, "ONE").unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_limit_counts_shared_rules() {
        let dir = temp("rules-shared");
        let (a, b) = (Path::new("/a"), Path::new("/b"));
        let set = create_in(&dir, "p1", a, "One").unwrap();
        add_in(&dir, &set.id, "shared").unwrap();
        for i in 1..MAX_RULES {
            add_own(&dir, "p1", a, &format!("own {i}")).unwrap();
        }
        assert!(add_own(&dir, "p1", a, "one more").is_err(), "its own");
        assert!(add_in(&dir, &set.id, "one more").is_err(), "a shared one");
        for i in 0..MAX_RULES {
            add_own(&dir, "p2", b, &format!("own {i}")).unwrap();
        }
        assert!(attach_in(&dir, "p2", b, &set.id, true).is_err(), "a set taken on");
        assert_eq!(held(&dir, "p2").len(), MAX_RULES);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unreadable_sets_leave_a_project_its_own_rules() {
        let dir = temp("rules-shared");
        add_own(&dir, "p1", Path::new("/a"), "own").unwrap();
        let set = create_in(&dir, "p1", Path::new("/a"), "One").unwrap();
        std::fs::write(path_in(&dir), "{").unwrap();
        assert_eq!(held(&dir, "p1"), ["r1"]);
        assert!(add_in(&dir, &set.id, "x").is_err(), "and are never written over");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
