//! Worktree colors: a color on a worktree's card on the map, so the
//! worktrees that belong together (one feature's branches across a group's
//! projects, the sessions an orchestrator started for one task) read as one
//! at a glance. Picked on the map, or by an orchestrator with
//! `nebula-remote color` (or `group spawn --color`).
//!
//! A file each, `<data>/worktree-colors/<worktree id>`, holding `#rrggbb`:
//! the CLI and the server both write them, and a file each means two
//! writers never race over one. The server reads them again every couple of
//! seconds, so a color the CLI sets reaches the map on its own.

use crate::config::{data_dir, write_private};
use crate::screen::Conflict;
use anyhow::{bail, Context, Result};
use nebula_core::{Agent, AgentRole, Project, Worktree};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// The colors to pick from by name, on the map and from the CLI: bright
/// enough for the dark theme, deep enough for the light one. The web app's
/// picker shows the same ones (`web/src/map/colors.ts`).
pub const PALETTE: &[(&str, &str)] = &[
    ("red", "#e5484d"),
    ("orange", "#f76b15"),
    ("yellow", "#e2b308"),
    ("lime", "#7cb342"),
    ("green", "#30a46c"),
    ("teal", "#12a594"),
    ("cyan", "#00a2c7"),
    ("blue", "#0090ff"),
    ("indigo", "#3e63dd"),
    ("violet", "#6e56cf"),
    ("purple", "#ab4aba"),
    ("pink", "#d6409f"),
    ("brown", "#a07553"),
    ("gray", "#8b8d98"),
];

fn dir() -> PathBuf {
    data_dir().join("worktree-colors")
}

/// Worktree ids name files: nothing but ULID-ish characters.
fn safe(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A color as given, a name from the palette or a hex color (`#e5484d`,
/// `e5484d`, `#e54`), as `#rrggbb`.
pub fn parse(raw: &str) -> Result<String> {
    let raw = raw.trim();
    if let Some((_, hex)) = PALETTE.iter().find(|(name, _)| name.eq_ignore_ascii_case(raw)) {
        return Ok((*hex).to_string());
    }
    let digits = raw.strip_prefix('#').unwrap_or(raw);
    if digits.chars().all(|c| c.is_ascii_hexdigit()) {
        match digits.len() {
            6 => return Ok(format!("#{}", digits.to_ascii_lowercase())),
            3 => return Ok(format!("#{}", digits.chars().flat_map(|c| [c, c]).collect::<String>().to_ascii_lowercase())),
            _ => {}
        }
    }
    let names: Vec<&str> = PALETTE.iter().map(|(name, _)| *name).collect();
    Err(Conflict(format!("{raw:?} isn't a color: use one of {}, or a hex color like #e5484d", names.join(", "))).into())
}

/// The palette's name for a color, when it has one.
pub fn name_of(hex: &str) -> Option<&'static str> {
    PALETTE.iter().find(|(_, h)| h.eq_ignore_ascii_case(hex)).map(|(name, _)| *name)
}

/// `teal (#12a594)`, or just the hex for a color off the palette.
pub fn describe(hex: &str) -> String {
    match name_of(hex) {
        Some(name) => format!("{name} ({hex})"),
        None => hex.to_string(),
    }
}

/// Every worktree's color, by worktree id.
pub fn all() -> HashMap<String, String> {
    let Ok(entries) = std::fs::read_dir(dir()) else { return HashMap::new() };
    entries
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().into_string().ok().filter(|n| safe(n))?;
            let text = std::fs::read_to_string(e.path()).ok()?;
            let color = parse(&text).ok()?;
            Some((id, color))
        })
        .collect()
}

/// A palette color no worktree has and not in `taken` (other tasks'), in
/// the palette's order; when every one is used, the least used.
pub fn unused(taken: &HashSet<String>) -> String {
    let worktrees = all();
    let uses = |hex: &str| {
        worktrees.values().filter(|c| c.eq_ignore_ascii_case(hex)).count()
            + taken.iter().filter(|c| c.eq_ignore_ascii_case(hex)).count()
    };
    PALETTE
        .iter()
        .filter(|(name, _)| *name != "gray")
        .min_by_key(|(_, hex)| uses(hex))
        .map(|(_, hex)| (*hex).to_string())
        .unwrap_or_else(|| PALETTE[0].1.to_string())
}

/// Colors a worktree (a color from [`parse`]), or with None takes its
/// color off.
pub fn set(worktree: &str, color: Option<&str>) -> Result<()> {
    if !safe(worktree) {
        bail!("not a worktree id: {worktree:?}");
    }
    let path = dir().join(worktree);
    match color {
        Some(color) => write_private(&path, format!("{color}\n").as_bytes()),
        None => match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        },
    }
}

// -- the CLI --

/// The worktrees a `nebula-remote color` call is about.
#[derive(Debug, Default)]
pub struct Targets {
    pub sessions: Vec<String>,
    pub worktrees: Vec<String>,
    pub branches: Vec<String>,
    /// Where `branches` are looked for.
    pub project: Option<String>,
}

impl Targets {
    fn is_empty(&self) -> bool {
        self.sessions.is_empty() && self.worktrees.is_empty() && self.branches.is_empty()
    }
}

/// `--session`s' worktrees, `--worktree`s, and every worktree on a
/// `--branch` (in `--project`, else the calling group's projects, else
/// every project); with none of them, the calling session's own worktree.
fn resolve<'a>(t: &Targets, projects: &[Project], worktrees: &'a [Worktree], agents: &[Agent]) -> Result<Vec<&'a Worktree>> {
    let mut out: Vec<&Worktree> = Vec::new();
    let mut add = |w: &'a Worktree| {
        if !out.iter().any(|o| o.id == w.id) {
            out.push(w);
        }
    };
    if t.is_empty() {
        if t.project.is_some() {
            bail!("--project only narrows --branch: say which branch");
        }
        add(own(worktrees, agents)?);
        return Ok(out);
    }
    for id in &t.sessions {
        let a = agents.iter().find(|a| a.id.as_str() == id).with_context(|| format!("no session {id:?}"))?;
        add(worktrees.iter().find(|w| w.id == a.worktree_id).with_context(|| format!("session {id:?} has no worktree"))?);
    }
    for id in &t.worktrees {
        add(worktrees.iter().find(|w| w.id.as_str() == id).with_context(|| format!("no worktree {id:?}"))?);
    }
    if !t.branches.is_empty() {
        let (scope, place) = branch_scope(t.project.as_deref(), projects, agents)?;
        for branch in &t.branches {
            let on: Vec<&Worktree> =
                worktrees.iter().filter(|w| &w.branch == branch && scope.contains(w.project_id.as_str())).collect();
            if on.is_empty() {
                bail!("no worktree is on branch {branch:?} in {place}");
            }
            on.into_iter().for_each(&mut add);
        }
    }
    Ok(out)
}

/// The projects `--branch` looks in, and how to name them in an error.
fn branch_scope(project: Option<&str>, projects: &[Project], agents: &[Agent]) -> Result<(HashSet<String>, String)> {
    if let Some(raw) = project {
        let p = projects
            .iter()
            .find(|p| p.id.as_str() == raw)
            .or_else(|| projects.iter().find(|p| p.name.eq_ignore_ascii_case(raw.trim())))
            .with_context(|| format!("no project {raw:?} (see `nebula orchestrator list`)"))?;
        return Ok((HashSet::from([p.id.to_string()]), p.name.clone()));
    }
    let caller = nebula_core::env::non_empty(nebula_core::env::AGENT_ID);
    let orchestrating = caller.is_some_and(|id| agents.iter().any(|a| a.id.as_str() == id && a.role == AgentRole::Orchestrator));
    if orchestrating {
        // A task that keeps to no projects may color any.
        if let Some(group) = crate::groups::resolve(None).ok().filter(|g| g.scope().is_some()) {
            let label = format!("the {} “{}”", group.noun(), group.name);
            return Ok((group.projects.into_iter().collect(), label));
        }
    }
    Ok((projects.iter().map(|p| p.id.to_string()).collect(), "any project".into()))
}

/// The calling session's worktree, else the one this runs in.
fn own<'a>(worktrees: &'a [Worktree], agents: &[Agent]) -> Result<&'a Worktree> {
    let by_agent = nebula_core::env::non_empty(nebula_core::env::AGENT_ID)
        .and_then(|id| agents.iter().find(|a| a.id.as_str() == id))
        .and_then(|a| worktrees.iter().find(|w| w.id == a.worktree_id));
    if let Some(w) = by_agent {
        return Ok(w);
    }
    let cwd = std::env::current_dir()?;
    worktrees
        .iter()
        .filter(|w| cwd.starts_with(&w.path))
        .max_by_key(|w| w.path.components().count())
        .context("say which worktrees (--session, --worktree or --branch), or run this from a nebula session")
}

fn place(w: &Worktree, projects: &[Project]) -> String {
    let project = projects.iter().find(|p| p.id == w.project_id).map_or("?", |p| p.name.as_str());
    let branch = if w.is_main { format!("root ({})", w.branch) } else { w.branch.clone() };
    format!("{project} · {branch}")
}

/// `nebula-remote color set` (a color) and `clear` (None).
pub async fn set_cli(color: Option<&str>, targets: &Targets) -> Result<()> {
    let color = color.map(parse).transpose()?;
    let (projects, worktrees, agents) = crate::daemon::snapshot().await?;
    let chosen = resolve(targets, &projects, &worktrees, &agents)?;
    for w in &chosen {
        set(w.id.as_str(), color.as_deref())?;
    }
    let what = color.as_deref().map_or_else(|| "took the color off".to_string(), |c| format!("colored {}", describe(c)));
    println!("{what}:");
    for w in &chosen {
        println!("  {}  ({})", place(w, &projects), w.id);
    }
    Ok(())
}

#[derive(Serialize)]
struct Colored {
    worktree_id: String,
    project: String,
    branch: String,
    is_main: bool,
    color: String,
    name: Option<&'static str>,
}

#[derive(Serialize)]
struct Swatch {
    name: &'static str,
    hex: &'static str,
    /// Some worktree has it now.
    used: bool,
}

/// `nebula-remote color list`: the worktrees with a color, and the names
/// to pick from, the ones no worktree has first.
pub async fn list_cli(json: bool) -> Result<()> {
    let (projects, worktrees, _) = crate::daemon::snapshot().await?;
    let colors = all();
    let mut colored: Vec<Colored> = worktrees
        .iter()
        .filter_map(|w| {
            let color = colors.get(w.id.as_str())?;
            let project = projects.iter().find(|p| p.id == w.project_id)?;
            Some(Colored {
                worktree_id: w.id.to_string(),
                project: project.name.clone(),
                branch: w.branch.clone(),
                is_main: w.is_main,
                color: color.clone(),
                name: name_of(color),
            })
        })
        .collect();
    colored.sort_by(|a, b| (&a.color, &a.project, &a.branch).cmp(&(&b.color, &b.project, &b.branch)));
    let used: HashSet<&str> = colored.iter().map(|c| c.color.as_str()).collect();
    let palette: Vec<Swatch> =
        PALETTE.iter().map(|&(name, hex)| Swatch { name, hex, used: used.contains(hex) }).collect();
    if json {
        let out = serde_json::json!({ "worktrees": colored, "palette": palette });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    if colored.is_empty() {
        println!("No worktree has a color yet.");
    } else {
        println!("Worktrees with a color:");
        let mut last: Option<&str> = None;
        for c in &colored {
            let head = if last == Some(c.color.as_str()) { String::new() } else { describe(&c.color) };
            last = Some(&c.color);
            let branch = if c.is_main { format!("root ({})", c.branch) } else { c.branch.clone() };
            println!("  {head:<18}  {} · {branch}  ({})", c.project, c.worktree_id);
        }
    }
    let free: Vec<&str> = palette.iter().filter(|s| !s.used).map(|s| s.name).collect();
    let taken: Vec<&str> = palette.iter().filter(|s| s.used).map(|s| s.name).collect();
    println!("\nFree: {}", if free.is_empty() { "(none: every name is in use)".into() } else { free.join(", ") });
    if !taken.is_empty() {
        println!("In use: {}", taken.join(", "));
    }
    println!("Any hex color works too, like #e5484d.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_names_or_hex() {
        assert_eq!(parse("teal").unwrap(), "#12a594");
        assert_eq!(parse(" Teal ").unwrap(), "#12a594");
        assert_eq!(parse("#E5484D").unwrap(), "#e5484d");
        assert_eq!(parse("e5484d").unwrap(), "#e5484d");
        assert_eq!(parse("#0aF").unwrap(), "#00aaff");
        for bad in ["", "#", "#12345", "#1234567", "chartreuse", "#ggg", "red; rm"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn palette_hexes_parse_to_themselves() {
        for (name, hex) in PALETTE {
            assert_eq!(parse(hex).unwrap(), *hex, "{name}");
            assert_eq!(name_of(hex), Some(*name));
        }
        assert_eq!(describe("#12a594"), "teal (#12a594)");
        assert_eq!(describe("#123456"), "#123456");
    }

    #[test]
    fn worktree_ids_are_safe_file_names() {
        assert!(safe("01JABCDEF"));
        for bad in ["", "../x", "a/b", ".", "a b"] {
            assert!(!safe(bad), "{bad:?}");
        }
    }
}
