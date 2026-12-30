//! SHARED RULE SETS: rules written once and held to in several projects
//! ("Production web apps"). A project uses a set by listing its id in its
//! own rules file, which is also what lets a hook find a project that has
//! only shared rules.
//!
//! - All the sets are in one file, `<data>/rules/shared/sets.json`, a folder
//!   down so it's never read as a project's.
//! - Shared rules are numbered `sr1`, `sr2`… across every set, so a report's
//!   `r1` is always the project's own and `sr1` means one rule in every
//!   project. The numbers are this machine's; between machines a rule goes by
//!   its `uid`.
//! - A change to a set reaches each project that uses it at once: hooks read
//!   the file every time.
//! - Linked machines can keep their sets the same ([`super::sync`]). For each
//!   name, text and switch the latest change wins, and a deletion beats any
//!   edit, so machines that have heard the same changes agree, in whatever
//!   order they heard them.

use super::{after, clean_text, edit_rule, listed_in, load_in, locked, new_rule, remove_rule, safe_id, save_in, Edit, Rule, Rules, MAX_RULES};
use crate::config::write_private;
use crate::screen::Conflict;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use tokio::sync::watch;

const MAX_NAME: usize = 60;
const MAX_SETS: usize = 40;
/// The most sets, and rules in one, taken from another machine. Above what
/// one machine makes, as several can each add some before they meet.
const MAX_TAKEN: usize = 400;
const MAX_GONE: usize = 100_000;
/// The latest time taken from another machine: what a page can hold exactly.
const MAX_TIME: i64 = 1 << 53;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Set {
    /// Random, so a project still naming a deleted set never gets another.
    pub id: String,
    pub name: String,
    /// When it was last renamed; 0: never.
    #[serde(default)]
    pub named_at: i64,
    #[serde(default)]
    pub rules: Vec<Rule>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Sets {
    #[serde(default)]
    sets: Vec<Set>,
    /// The number the next shared rule gets, never reused.
    #[serde(default)]
    next: u32,
    /// The deleted sets' ids and rules' `uid`s, so that another machine that
    /// still has one drops it rather than bring it back.
    #[serde(default)]
    gone: BTreeSet<String>,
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
    let mut sets: Sets = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("reading {}", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Sets::default(),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    // Rules from before sets were synced: only this machine had them, so
    // its number for one, with the set's id, names it anywhere.
    for set in &mut sets.sets {
        for rule in set.rules.iter_mut().filter(|r| r.uid.is_empty()) {
            rule.uid = format!("{}{}", set.id, rule.id);
        }
    }
    Ok(sets)
}

static CHANGES: LazyLock<watch::Sender<u64>> = LazyLock::new(|| watch::channel(0).0);

/// Bumped whenever the sets change, or [`touch`] is called.
pub fn changes() -> watch::Receiver<u64> {
    CHANGES.subscribe()
}

/// Has the sets synced now.
pub fn touch() {
    CHANGES.send_modify(|n| *n = n.wrapping_add(1));
}

fn write_in(dir: &Path, sets: &Sets) -> Result<()> {
    write_private(&path_in(dir), &serde_json::to_vec_pretty(sets)?)?;
    touch();
    Ok(())
}

fn random_id() -> String {
    let mut bytes = [0u8; 8];
    rand::fill(&mut bytes);
    hex::encode(bytes)
}

/// The next shared rule's id here.
fn number(sets: &mut Sets) -> String {
    let taken = sets.sets.iter().flat_map(|s| &s.rules).filter_map(|r| r.id.strip_prefix("sr")?.parse::<u32>().ok()).max().unwrap_or(0);
    let number = sets.next.max(taken + 1);
    sets.next = number + 1;
    format!("sr{number}")
}

/// Refuses another machine's sets unless they're ones it could have made.
fn check(theirs: &Sets) -> Result<()> {
    let time = |t: i64| (0..=MAX_TIME).contains(&t);
    let good = theirs.sets.len() <= MAX_TAKEN
        && theirs.gone.len() <= MAX_GONE
        && theirs.gone.iter().all(|id| safe_id(id).is_ok())
        && theirs.sets.iter().all(|s| {
            safe_id(&s.id).is_ok()
                && clean_name(&s.name).is_ok_and(|n| n == s.name)
                && time(s.named_at)
                && s.rules.len() <= MAX_TAKEN
                && s.rules.iter().all(|r| {
                    safe_id(&r.uid).is_ok()
                        && clean_text(&r.text).is_ok_and(|t| t == r.text)
                        && [r.created_at, r.updated_at, r.switched_at].into_iter().all(time)
                })
        });
    if !good {
        return Err(Conflict("the other machine's rule sets don't read: is it the same version?".into()).into());
    }
    Ok(())
}

/// Folds another machine's sets into these. Not held to the limits on rules:
/// refusing one here would leave the machines different.
fn fold(mine: &mut Sets, theirs: Sets) {
    mine.gone.extend(theirs.gone);
    for set in theirs.sets {
        if mine.gone.contains(&set.id) {
            continue;
        }
        let at = mine.sets.iter().position(|s| s.id == set.id).unwrap_or_else(|| {
            mine.sets.push(Set { rules: Vec::new(), ..set.clone() });
            mine.sets.len() - 1
        });
        let here = &mut mine.sets[at];
        if (set.named_at, &set.name) > (here.named_at, &here.name) {
            here.name = set.name;
            here.named_at = set.named_at;
        }
        for rule in set.rules {
            if mine.gone.contains(&rule.uid) {
                continue;
            }
            match mine.sets[at].rules.iter_mut().find(|r| r.uid == rule.uid) {
                Some(here) => {
                    if (rule.updated_at, &rule.text) > (here.updated_at, &here.text) {
                        here.text = rule.text;
                        here.updated_at = rule.updated_at;
                    }
                    if (rule.switched_at, rule.enabled) > (here.switched_at, here.enabled) {
                        here.enabled = rule.enabled;
                        here.switched_at = rule.switched_at;
                    }
                }
                None => {
                    let id = number(mine);
                    mine.sets[at].rules.push(Rule { id, ..rule });
                }
            }
        }
        mine.sets[at].rules.sort_by(|a, b| (a.created_at, &a.uid).cmp(&(b.created_at, &b.uid)));
    }
    let gone = &mine.gone;
    mine.sets.retain(|s| !gone.contains(&s.id));
    for set in &mut mine.sets {
        set.rules.retain(|r| !gone.contains(&r.uid));
    }
}

fn merge_in(dir: &Path, theirs: Sets) -> Result<(Sets, bool)> {
    check(&theirs)?;
    let _writing = locked();
    let before = read_in(dir)?;
    let mut sets = before.clone();
    fold(&mut sets, theirs);
    let changed = sets != before;
    if changed {
        write_in(dir, &sets)?;
    }
    Ok((sets, changed))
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
    let set = Set { id: random_id(), name, named_at: 0, rules: Vec::new() };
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
        let set = find(sets, id)?;
        set.name = name;
        set.named_at = after(set.named_at);
        Ok(())
    })
}

/// Projects still naming it are left as they are: a set that isn't there
/// holds nobody to anything.
fn delete_in(dir: &Path, id: &str) -> Result<()> {
    modify_in(dir, |sets| {
        find(sets, id)?;
        sets.sets.retain(|s| s.id != id);
        sets.gone.insert(id.to_string());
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
        let rule = Rule { uid: random_id(), ..new_rule(number(sets), text) };
        find(sets, id)?.rules.push(rule.clone());
        Ok(rule)
    })
}

fn edit_in(dir: &Path, id: &str, rule: &str, edit: Edit) -> Result<Rule> {
    modify_in(dir, |sets| edit_rule(&mut find(sets, id)?.rules, rule, edit))
}

fn remove_in(dir: &Path, id: &str, rule: &str) -> Result<()> {
    modify_in(dir, |sets| {
        let rules = &mut find(sets, id)?.rules;
        let uid = rules.iter().find(|r| r.id == rule).map(|r| r.uid.clone());
        remove_rule(rules, rule)?;
        sets.gone.extend(uid);
        Ok(())
    })
}

/// Every set, with the projects that use it.
pub fn list() -> Result<Vec<Used>> {
    list_in(&super::dir())
}

/// All of it, to send another machine.
pub fn state() -> Result<Sets> {
    read_in(&super::dir())
}

/// Folds another machine's sets into this one's. Returns the result, and
/// whether anything changed here.
pub fn merge(theirs: Sets) -> Result<(Sets, bool)> {
    merge_in(&super::dir(), theirs)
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

    /// What a machine has, without its own numbers.
    fn plain(dir: &Path) -> Vec<(String, Vec<(String, bool)>)> {
        let mut sets = read_in(dir).unwrap().sets;
        sets.sort_by(|a, b| a.id.cmp(&b.id));
        sets.into_iter().map(|s| (s.name, s.rules.into_iter().map(|r| (r.text, r.enabled)).collect())).collect()
    }

    /// One sync, as `a` asks `b`.
    fn meet(a: &Path, b: &Path) {
        let (theirs, _) = merge_in(b, read_in(a).unwrap()).unwrap();
        merge_in(a, theirs).unwrap();
        assert_eq!(plain(a), plain(b));
        assert!(!merge_in(b, read_in(a).unwrap()).unwrap().1, "nothing left to say");
    }

    #[test]
    fn machines_that_meet_agree() {
        let (a, b) = (temp("rules-sync-a"), temp("rules-sync-b"));
        let set = create_in(&a, "p1", Path::new("/a"), "Web").unwrap().id;
        let one = add_in(&a, &set, "one").unwrap();
        let other = create_in(&b, "p9", Path::new("/z"), "Libs").unwrap().id;
        add_in(&b, &other, "libs only").unwrap();
        meet(&a, &b);
        assert_eq!(plain(&a).len(), 2);
        // Both called their first rule sr1: each numbers the other's anew.
        let id_in = |dir: &Path, text: &str| read_in(dir).unwrap().sets.iter().flat_map(|s| &s.rules).find(|r| r.text == text).unwrap().id.clone();
        assert_eq!((id_in(&a, "one"), id_in(&b, "one")), ("sr1".into(), "sr2".into()));
        // Using a set is each machine's own.
        assert!(held(&b, "p9").contains(&"sr1".to_string()) && !held(&b, "p9").contains(&"sr2".to_string()));

        // Apart: each adds, one rewords, the other switches off and renames.
        add_in(&a, &set, "from a").unwrap();
        add_in(&b, &set, "from b").unwrap();
        edit_in(&a, &set, &one.id, Edit { text: Some("one, reworded".into()), ..Edit::default() }).unwrap();
        edit_in(&b, &set, "sr2", Edit { enabled: Some(false), ..Edit::default() }).unwrap();
        rename_in(&b, &set, "Web apps").unwrap();
        meet(&a, &b);
        let web = plain(&a).into_iter().find(|(n, _)| n == "Web apps").unwrap().1;
        assert_eq!(web.len(), 3);
        assert!(web.contains(&("one, reworded".into(), false)));

        // Deleted on one, edited on the other: gone from both, and stays gone.
        edit_in(&a, &set, "sr1", Edit { text: Some("too late".into()), ..Edit::default() }).unwrap();
        remove_in(&b, &set, "sr2").unwrap();
        delete_in(&a, &other).unwrap();
        meet(&b, &a);
        meet(&a, &b);
        assert_eq!(plain(&a).len(), 1);
        assert_eq!(plain(&a)[0].1.len(), 2);
        for dir in [a, b] {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn the_latest_edit_wins_whatever_the_clocks_say() {
        let (a, b) = (temp("rules-sync-a"), temp("rules-sync-b"));
        let set = create_in(&a, "p1", Path::new("/a"), "Web").unwrap().id;
        add_in(&a, &set, "one").unwrap();
        // a's clock is a day ahead.
        modify_in(&a, |s| Ok(s.sets[0].rules[0].updated_at += 86_400_000)).unwrap();
        meet(&a, &b);
        edit_in(&b, &set, "sr1", Edit { text: Some("two".into()), ..Edit::default() }).unwrap();
        meet(&a, &b);
        assert_eq!(plain(&a)[0].1[0].0, "two");
        for dir in [a, b] {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn sets_that_dont_read_are_refused_whole() {
        let dir = temp("rules-sync");
        let set = |change: fn(&mut Set)| {
            let rule = Rule { uid: "u1".into(), ..new_rule("sr1".into(), "x".into()) };
            let mut set = Set { id: "a1".into(), name: "Web".into(), named_at: 0, rules: vec![rule] };
            change(&mut set);
            Sets { sets: vec![set], ..Sets::default() }
        };
        for bad in [
            set(|s| s.id = "../x".into()),
            set(|s| s.name = "a\nb".into()),
            set(|s| s.named_at = i64::MAX),
            set(|s| s.rules[0].uid = String::new()),
            set(|s| s.rules[0].text = "x".repeat(5000)),
        ] {
            assert!(merge_in(&dir, bad).is_err());
        }
        assert!(plain(&dir).is_empty());
        assert!(merge_in(&dir, set(|_| ())).unwrap().1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rules_from_before_syncing_get_a_lasting_name() {
        let dir = temp("rules-sync");
        let old = r#"{"sets":[{"id":"abc","name":"Web","rules":[{"id":"sr1","text":"x","enabled":true,"created_at":5,"updated_at":5}]}],"next":2}"#;
        write_private(&path_in(&dir), old.as_bytes()).unwrap();
        assert_eq!(read_in(&dir).unwrap().sets[0].rules[0].uid, "abcsr1");
        assert!(check(&read_in(&dir).unwrap()).is_ok());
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
