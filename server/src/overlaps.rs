//! Collisions: the files parallel worktrees of one project both change,
//! found while the work is going on instead of at merge time.
//!
//! Each live checkout is scanned for the files it changed since its branch
//! left the base (a project's main checkout: since HEAD), untracked files
//! included, and for what the base itself changed since then. Overlaps are
//! the pairwise intersections within a project. Scans use plumbing only
//! (`diff-index`, `diff-tree`, `ls-files`) with `GIT_OPTIONAL_LOCKS=0`:
//! porcelain `git diff` writes a refreshed index back, taking `index.lock`
//! from under an agent's own `git commit`.

use crate::changes::{self, git};
use crate::outcome::git::lines_in;
use anyhow::{bail, Context, Result};
use nebula_core::{Agent, AgentRole, Project, Worktree};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

/// Untracked files listed per checkout: past this, a generated folder
/// someone forgot to ignore.
const UNTRACKED_FILES: usize = 500;
/// Files listed for one overlap where the map shows it; the count is whole.
pub const VIEW_FILES: usize = 50;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Lines {
    pub added: u32,
    pub removed: u32,
}

/// What one checkout has changed, as last read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    /// What its changes are measured against: `origin/main`, or `HEAD` for
    /// a project's main checkout.
    pub base: String,
    /// The base's commit when it was read: when it moves, the other
    /// checkouts measured against it are read again.
    pub base_sha: String,
    /// Files changed since the base, untracked ones included.
    pub files: BTreeMap<String, Lines>,
    /// Files the base changed since the branch left it.
    pub base_moved: BTreeMap<String, Lines>,
}

/// Reads what `worktree` changed. `repo` is the project's main checkout,
/// where the base is looked up; `base_name` is nebula's worktree base
/// setting, if any.
pub async fn scan(worktree: &Path, repo: &Path, is_main: bool, base_name: Option<&str>) -> Result<Scan> {
    let head = line(worktree, &["rev-parse", "--verify", "-q", "HEAD"]).await;
    let mut out = Scan::default();
    match (&head, is_main) {
        (None, _) => {
            // No commits yet: everything in the index is new.
            out.base = "HEAD".into();
            let tracked = text(worktree, &["ls-files", "-z"]).await?;
            for path in tracked.split('\0').filter(|p| !p.is_empty()) {
                out.files.insert(path.to_string(), Lines { added: lines_in(&worktree.join(path)), removed: 0 });
            }
        }
        (Some(head), true) => {
            out.base = "HEAD".into();
            out.base_sha = head.clone();
            out.files = numstat(&text(worktree, &["diff-index", "--numstat", "-z", "--no-renames", "HEAD"]).await?);
        }
        (Some(_), false) => {
            let base = changes::comparison_base(repo, base_name).await.context("found no base branch to compare with")?;
            let from = line(worktree, &["merge-base", "HEAD", &base])
                .await
                .with_context(|| format!("this branch shares no history with {base}"))?;
            out.base_sha = line(worktree, &["rev-parse", "--verify", "-q", &format!("{base}^{{commit}}")]).await.unwrap_or_default();
            out.files = numstat(&text(worktree, &["diff-index", "--numstat", "-z", "--no-renames", &from]).await?);
            if !out.base_sha.is_empty() && out.base_sha != from {
                let moved = text(worktree, &["diff-tree", "-r", "--numstat", "-z", "--no-renames", &from, &out.base_sha]).await?;
                out.base_moved = numstat(&moved);
            }
            out.base = base;
        }
    }
    let untracked = text(worktree, &["ls-files", "--others", "--exclude-standard", "-z"]).await?;
    for path in untracked.split('\0').filter(|p| !p.is_empty()).take(UNTRACKED_FILES) {
        out.files.insert(path.to_string(), Lines { added: lines_in(&worktree.join(path)), removed: 0 });
    }
    Ok(out)
}

async fn text(dir: &Path, args: &[&str]) -> Result<String> {
    let out = git(dir, args).await?;
    if !out.status.success() {
        bail!("git {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

async fn line(dir: &Path, args: &[&str]) -> Option<String> {
    let text = text(dir, args).await.ok()?;
    let line = text.trim();
    (!line.is_empty()).then(|| line.to_string())
}

/// `--numstat -z --no-renames` rows: `added<TAB>removed<TAB>path<NUL>`,
/// with `-` for a binary file's counts.
fn numstat(text: &str) -> BTreeMap<String, Lines> {
    text.split('\0')
        .filter_map(|row| {
            let mut parts = row.splitn(3, '\t');
            let added = parts.next()?;
            let removed = parts.next()?;
            let path = parts.next().filter(|p| !p.is_empty())?;
            Some((path.to_string(), Lines { added: added.parse().unwrap_or(0), removed: removed.parse().unwrap_or(0) }))
        })
        .collect()
}

/// One checkout, as the comparison sees it.
pub struct Entry<'a> {
    pub project_id: &'a str,
    pub worktree_id: &'a str,
    pub branch: &'a str,
    pub is_main: bool,
    pub scan: &'a Scan,
}

#[derive(Debug, Clone, Serialize)]
pub struct Side {
    pub worktree_id: String,
    pub branch: String,
    pub is_main: bool,
}

/// A file both sides change, and how much each changes it.
#[derive(Debug, Clone, Serialize)]
pub struct Shared {
    pub path: String,
    pub a: Lines,
    pub b: Lines,
}

/// Two checkouts of one project that change the same files.
#[derive(Debug, Clone, Serialize)]
pub struct Overlap {
    pub project_id: String,
    pub a: Side,
    pub b: Side,
    /// Every shared file, or the first [`VIEW_FILES`] in the web app's view.
    pub files: Vec<Shared>,
    /// How many files they share in all.
    pub count: usize,
}

/// A branch whose base changed files the branch changes too, since it
/// left: `a` is the branch's side, `b` the base's.
#[derive(Debug, Clone, Serialize)]
pub struct BaseMoved {
    pub project_id: String,
    pub worktree_id: String,
    pub branch: String,
    pub base: String,
    pub files: Vec<Shared>,
    pub count: usize,
}

fn shared(a: &BTreeMap<String, Lines>, b: &BTreeMap<String, Lines>) -> Vec<Shared> {
    a.iter()
        .filter_map(|(path, &la)| b.get(path).map(|&lb| Shared { path: path.clone(), a: la, b: lb }))
        .collect()
}

fn side(e: &Entry) -> Side {
    Side { worktree_id: e.worktree_id.to_string(), branch: e.branch.to_string(), is_main: e.is_main }
}

/// Every pair of checkouts in one project that change a file in common,
/// ordered by project, then the main checkout and branch names.
pub fn overlaps(entries: &[Entry]) -> Vec<Overlap> {
    let mut sorted: Vec<&Entry> = entries.iter().collect();
    sorted.sort_by(|x, y| (x.project_id, !x.is_main, x.branch).cmp(&(y.project_id, !y.is_main, y.branch)));
    let mut out = Vec::new();
    for (i, a) in sorted.iter().enumerate() {
        for b in &sorted[i + 1..] {
            if a.project_id != b.project_id {
                continue;
            }
            let files = shared(&a.scan.files, &b.scan.files);
            if !files.is_empty() {
                out.push(Overlap { project_id: a.project_id.to_string(), a: side(a), b: side(b), count: files.len(), files });
            }
        }
    }
    out
}

/// Branches whose base changed some of the same files since they left it.
pub fn base_moved(entries: &[Entry]) -> Vec<BaseMoved> {
    let mut out: Vec<BaseMoved> = entries
        .iter()
        .filter(|e| !e.is_main)
        .filter_map(|e| {
            let files = shared(&e.scan.files, &e.scan.base_moved);
            (!files.is_empty()).then(|| BaseMoved {
                project_id: e.project_id.to_string(),
                worktree_id: e.worktree_id.to_string(),
                branch: e.branch.to_string(),
                base: e.scan.base.clone(),
                count: files.len(),
                files,
            })
        })
        .collect();
    out.sort_by(|x, y| (&x.project_id, &x.branch).cmp(&(&y.project_id, &y.branch)));
    out
}

impl Overlap {
    pub fn cap(mut self, n: usize) -> Self {
        self.files.truncate(n);
        self
    }
}

impl BaseMoved {
    pub fn cap(mut self, n: usize) -> Self {
        self.files.truncate(n);
        self
    }
}

/// Whether a checkout's changes count: a project's main checkout always,
/// another while a session in it isn't archived. A worktree everyone has
/// left is done with, as the map has it.
pub fn live(worktree: &Worktree, agents: &[&Agent]) -> bool {
    worktree.is_main || agents.iter().any(|a| a.worktree_id == worktree.id && !a.archived)
}

// -- `nebula-remote overlaps` --

#[derive(Serialize)]
struct CheckoutView {
    worktree_id: String,
    branch: String,
    is_main: bool,
    base: String,
    files: BTreeMap<String, Lines>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct ProjectReport {
    id: String,
    name: String,
    checkouts: Vec<CheckoutView>,
    overlaps: Vec<Overlap>,
    base_moved: Vec<BaseMoved>,
}

/// `nebula-remote overlaps`: the files each live checkout changes, and
/// which of them another checkout (or the base) changes too. Without
/// `--project`, the calling session's project; from an orchestrator, its
/// group's projects, or every project.
pub async fn cli(project: Option<&str>, json: bool) -> Result<()> {
    let (projects, worktrees, agents) = crate::daemon::snapshot().await?;
    let chosen = choose(project, &projects, &worktrees, &agents)?;
    let base_name = crate::launch::base_branch();
    let agents: Vec<&Agent> = agents.iter().collect();
    let mut reports = Vec::new();
    for p in chosen {
        let mut checkouts: Vec<&Worktree> =
            worktrees.iter().filter(|w| w.project_id == p.id && live(w, &agents)).collect();
        checkouts.sort_by(|x, y| (!x.is_main, &x.branch).cmp(&(!y.is_main, &y.branch)));
        let mut set = tokio::task::JoinSet::new();
        for (i, w) in checkouts.iter().enumerate() {
            let (path, repo, is_main, base) = (w.path.clone(), p.repo_path.clone(), w.is_main, base_name.clone());
            set.spawn(async move { (i, scan(&path, &repo, is_main, base.as_deref()).await) });
        }
        let mut scans: Vec<Option<Result<Scan>>> = (0..checkouts.len()).map(|_| None).collect();
        while let Some(done) = set.join_next().await {
            let (i, result) = done.context("scanning a checkout")?;
            scans[i] = Some(result);
        }
        let empty = Scan::default();
        let entries: Vec<Entry> = checkouts
            .iter()
            .zip(&scans)
            .map(|(w, s)| Entry {
                project_id: p.id.as_str(),
                worktree_id: w.id.as_str(),
                branch: &w.branch,
                is_main: w.is_main,
                scan: match s {
                    Some(Ok(s)) => s,
                    _ => &empty,
                },
            })
            .collect();
        let report = ProjectReport {
            id: p.id.to_string(),
            name: p.name.clone(),
            overlaps: overlaps(&entries),
            base_moved: base_moved(&entries),
            checkouts: checkouts
                .iter()
                .zip(scans)
                .map(|(w, s)| {
                    let (scan, error) = match s {
                        Some(Ok(s)) => (s, None),
                        Some(Err(e)) => (Scan::default(), Some(format!("{e:#}"))),
                        None => (Scan::default(), Some("not read".into())),
                    };
                    CheckoutView {
                        worktree_id: w.id.to_string(),
                        branch: w.branch.clone(),
                        is_main: w.is_main,
                        base: scan.base,
                        files: scan.files,
                        error,
                    }
                })
                .collect(),
        };
        reports.push(report);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "projects": reports }))?);
    } else {
        print!("{}", render(&reports));
    }
    Ok(())
}

/// The projects a call is about.
fn choose<'a>(explicit: Option<&str>, projects: &'a [Project], worktrees: &[Worktree], agents: &[Agent]) -> Result<Vec<&'a Project>> {
    if let Some(name) = explicit {
        let p = projects
            .iter()
            .find(|p| p.id.as_str() == name)
            .or_else(|| projects.iter().find(|p| p.name.eq_ignore_ascii_case(name)))
            .with_context(|| format!("no project {name:?} (see `nebula orchestrator list`)"))?;
        return Ok(vec![p]);
    }
    let caller = nebula_core::env::non_empty(nebula_core::env::AGENT_ID)
        .and_then(|id| agents.iter().find(|a| a.id.as_str() == id));
    if caller.is_some_and(|a| a.role == AgentRole::Orchestrator) {
        if let Ok(group) = crate::groups::resolve(None) {
            let ids: HashSet<&str> = group.projects.iter().map(String::as_str).collect();
            return Ok(projects.iter().filter(|p| ids.contains(p.id.as_str())).collect());
        }
        return Ok(projects.iter().collect());
    }
    let of_caller = caller.and_then(|a| worktrees.iter().find(|w| w.id == a.worktree_id)).map(|w| w.project_id.clone());
    let of_cwd = || {
        let cwd = std::env::current_dir().ok()?;
        worktrees
            .iter()
            .filter(|w| cwd.starts_with(&w.path))
            .max_by_key(|w| w.path.components().count())
            .map(|w| w.project_id.clone())
    };
    match of_caller.or_else(of_cwd) {
        Some(id) => Ok(projects.iter().filter(|p| p.id == id).collect()),
        None => Ok(projects.iter().collect()),
    }
}

fn lines(l: Lines) -> String {
    format!("+{} −{}", l.added, l.removed)
}

fn name(branch: &str, is_main: bool) -> String {
    if is_main {
        format!("root ({branch})")
    } else {
        branch.to_string()
    }
}

/// Files listed per checkout in the text report.
const LISTED: usize = 12;

fn render(reports: &[ProjectReport]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let busy: Vec<&ProjectReport> = reports.iter().filter(|r| r.checkouts.iter().any(|c| !c.files.is_empty() || c.error.is_some())).collect();
    if busy.is_empty() {
        out.push_str("No changes in flight: nothing can overlap.\n");
        return out;
    }
    for r in busy {
        let _ = writeln!(out, "{} ({})", r.name, r.id);
        if r.overlaps.is_empty() {
            out.push_str("  no overlaps: no two checkouts change the same file\n");
        }
        for o in &r.overlaps {
            let _ = writeln!(
                out,
                "  OVERLAP {} ↔ {}: {} file{}",
                name(&o.a.branch, o.a.is_main),
                name(&o.b.branch, o.b.is_main),
                o.count,
                if o.count == 1 { "" } else { "s" }
            );
            for f in &o.files {
                let _ = writeln!(out, "    {}  {} | {}", f.path, lines(f.a), lines(f.b));
            }
        }
        for m in &r.base_moved {
            let _ = writeln!(out, "  {} changed since {} branched: {} file{}", m.base, m.branch, m.count, if m.count == 1 { "" } else { "s" });
            for f in &m.files {
                let _ = writeln!(out, "    {}  {} here | {} on {}", f.path, lines(f.a), lines(f.b), m.base);
            }
        }
        out.push_str("  in flight:\n");
        for c in &r.checkouts {
            if let Some(e) = &c.error {
                let _ = writeln!(out, "    {}: couldn't read ({e})", name(&c.branch, c.is_main));
                continue;
            }
            if c.files.is_empty() {
                continue;
            }
            let shown: Vec<&str> = c.files.keys().take(LISTED).map(String::as_str).collect();
            let more = c.files.len().saturating_sub(LISTED);
            let _ = writeln!(
                out,
                "    {} ({} file{} vs {}): {}{}",
                name(&c.branch, c.is_main),
                c.files.len(),
                if c.files.len() == 1 { "" } else { "s" },
                c.base,
                shown.join(", "),
                if more > 0 { format!(", +{more} more") } else { String::new() }
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[(&str, u32, u32)]) -> BTreeMap<String, Lines> {
        list.iter().map(|&(p, a, r)| (p.to_string(), Lines { added: a, removed: r })).collect()
    }

    #[test]
    fn reads_numstat() {
        let rows = numstat("3\t1\tsrc/a.rs\0-\t-\tlogo.png\0\0");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows["src/a.rs"], Lines { added: 3, removed: 1 });
        assert_eq!(rows["logo.png"], Lines::default());
    }

    #[test]
    fn pairs_checkouts_that_share_files() {
        let main = Scan { base: "HEAD".into(), files: files(&[("README.md", 1, 0)]), ..Default::default() };
        let a = Scan {
            base: "origin/main".into(),
            files: files(&[("api.rs", 10, 2), ("README.md", 3, 0), ("a.ts", 1, 1)]),
            base_moved: files(&[("api.rs", 4, 4), ("other.rs", 1, 0)]),
            ..Default::default()
        };
        let b = Scan { base: "origin/main".into(), files: files(&[("api.rs", 40, 8), ("b.ts", 2, 0)]), ..Default::default() };
        let elsewhere = Scan { files: files(&[("api.rs", 1, 1)]), ..Default::default() };
        let entries = [
            Entry { project_id: "p", worktree_id: "wb", branch: "b-branch", is_main: false, scan: &b },
            Entry { project_id: "p", worktree_id: "wa", branch: "a-branch", is_main: false, scan: &a },
            Entry { project_id: "p", worktree_id: "wm", branch: "main", is_main: true, scan: &main },
            Entry { project_id: "q", worktree_id: "wq", branch: "a-branch", is_main: false, scan: &elsewhere },
        ];
        let found = overlaps(&entries);
        assert_eq!(found.len(), 2, "{found:?}");
        // Main checkout first, then by branch.
        assert_eq!((found[0].a.worktree_id.as_str(), found[0].b.worktree_id.as_str()), ("wm", "wa"));
        assert_eq!(found[0].files[0].path, "README.md");
        assert_eq!((found[1].a.branch.as_str(), found[1].b.branch.as_str()), ("a-branch", "b-branch"));
        assert_eq!(found[1].count, 1);
        assert_eq!((found[1].files[0].a, found[1].files[0].b), (Lines { added: 10, removed: 2 }, Lines { added: 40, removed: 8 }));

        let moved = base_moved(&entries);
        assert_eq!(moved.len(), 1);
        assert_eq!((moved[0].branch.as_str(), moved[0].base.as_str(), moved[0].count), ("a-branch", "origin/main", 1));
        assert_eq!(moved[0].files[0].b, Lines { added: 4, removed: 4 });
    }

    fn sh(dir: &Path, script: &str) {
        let ok = std::process::Command::new("sh")
            .arg("-c")
            .arg(script)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .status()
            .unwrap()
            .success();
        assert!(ok, "{script}");
    }

    fn index_of(dir: &Path) -> (Vec<u8>, std::time::SystemTime) {
        let gitdir = std::process::Command::new("git").args(["rev-parse", "--absolute-git-dir"]).current_dir(dir).output().unwrap();
        let index = Path::new(String::from_utf8_lossy(&gitdir.stdout).trim()).join("index");
        (std::fs::read(&index).unwrap(), std::fs::metadata(&index).unwrap().modified().unwrap())
    }

    #[tokio::test]
    async fn scans_a_branch_without_touching_the_index() {
        let root = std::env::temp_dir().join(format!("overlaps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let repo = root.join("repo");
        let wt = root.join("wt");
        std::fs::create_dir_all(&repo).unwrap();
        sh(&repo, "git init -q -b main && printf 'a\\nb\\n' > a.txt && printf 's\\n' > same.txt && git add . && git commit -qm base");
        sh(&repo, &format!("git worktree add -q -b feature {} main", wt.display()));
        sh(&wt, "printf 'a\\nB\\n' > a.txt && git commit -qam change && printf 'x\\ny\\n' > new.txt");
        // Main moves on under the branch: a.txt, and a file it doesn't touch.
        sh(&repo, "printf 'A\\nb\\n' > a.txt && printf 'm\\n' > m.txt && git add . && git commit -qm main-moves");
        // A file rewritten with the same bytes, once the index is old enough
        // to trust its stat: porcelain `git diff` would refresh it and write
        // the index back.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        sh(&wt, "printf 's\\n' > same.txt");
        let before = index_of(&wt);

        let s = scan(&wt, &repo, false, Some("main")).await.unwrap();
        assert_eq!(s.base, "main");
        assert_eq!(s.files.keys().map(String::as_str).collect::<Vec<_>>(), ["a.txt", "new.txt"]);
        assert_eq!(s.files["a.txt"], Lines { added: 1, removed: 1 });
        assert_eq!(s.files["new.txt"], Lines { added: 2, removed: 0 });
        assert_eq!(s.base_moved.keys().map(String::as_str).collect::<Vec<_>>(), ["a.txt", "m.txt"]);
        assert_eq!(index_of(&wt), before, "scanning rewrote the index");

        let main = scan(&repo, &repo, true, None).await.unwrap();
        assert_eq!((main.base.as_str(), main.files.len(), main.base_moved.len()), ("HEAD", 0, 0));
        let _ = std::fs::remove_dir_all(&root);
    }
}
