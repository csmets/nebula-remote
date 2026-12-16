//! An outcome card's git and GitHub facts: how much the branch changed
//! (counts only, no patches), what isn't committed or pushed, and its pull
//! request. Plus a stamp of the checkout's git state read from file times
//! alone, so a card whose branch hasn't moved costs no git at all.

use crate::changes::{self, git, PullRequest};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;
use tokio::sync::Semaphore;

const GH_TIMEOUT: Duration = Duration::from_secs(20);
/// `gh` calls at once: an inbox of cold cards shouldn't start twenty.
static GH_SLOTS: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(4));
/// Untracked files counted, and the size past which one's lines aren't.
const UNTRACKED_FILES: usize = 500;
const UNTRACKED_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Diffstat {
    /// What the branch is measured against: `origin/main`, or `HEAD` for a
    /// project's main checkout.
    pub base: String,
    /// Files changed, untracked ones included, and their lines.
    pub files: u32,
    pub added: u32,
    pub removed: u32,
    /// Commits the base lacks.
    pub commits: u32,
    /// Files with edits not yet committed.
    pub uncommitted: u32,
    /// Commits not on the remote yet; None when the branch was never pushed.
    pub unpushed: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Pr {
    pub number: u64,
    pub title: String,
    pub url: String,
    /// open, draft, merged or closed.
    pub state: String,
    pub base: String,
    /// APPROVED, CHANGES_REQUESTED or REVIEW_REQUIRED, when set.
    pub review: Option<String>,
    pub checks: Checks,
    /// MERGEABLE, CONFLICTING or UNKNOWN (GitHub hasn't worked it out yet).
    pub mergeable: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Checks {
    pub passed: u32,
    pub failed: u32,
    pub pending: u32,
}

impl Pr {
    fn from(pr: PullRequest, mergeable: Option<String>) -> Self {
        Self {
            number: pr.number,
            title: pr.title,
            url: pr.url,
            state: pr.state,
            base: pr.base,
            review: pr.review,
            checks: Checks { passed: pr.checks.passed, failed: pr.checks.failed, pending: pr.checks.pending },
            mergeable,
        }
    }

    /// Open, CI green, no conflicts, nobody asking for changes: one tap from
    /// merging.
    pub fn ready(&self) -> bool {
        self.state == "open"
            && self.checks.failed == 0
            && self.checks.pending == 0
            && self.mergeable.as_deref() == Some("MERGEABLE")
            && self.review.as_deref() != Some("CHANGES_REQUESTED")
    }

    /// Still settling on GitHub: checks running, or mergeability not known.
    pub fn settling(&self) -> bool {
        matches!(self.state.as_str(), "open" | "draft")
            && (self.checks.pending > 0 || self.mergeable.as_deref().is_none_or(|m| m == "UNKNOWN"))
    }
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

async fn count(dir: &Path, range: &str) -> Option<u32> {
    line(dir, &["rev-list", "--count", range]).await?.parse().ok()
}

/// What a checkout's branch holds against `base_name` (nebula's base, or a
/// pull request's), its main checkout against HEAD.
pub async fn diffstat(worktree: &Path, repo: &Path, is_main: bool, base_name: Option<&str>) -> Result<Diffstat> {
    let head = line(worktree, &["rev-parse", "--verify", "-q", "HEAD"]).await;
    let (base, from, commits) = match (&head, is_main) {
        (None, _) => ("HEAD".to_string(), None, 0),
        (Some(head), true) => ("HEAD".to_string(), Some(head.clone()), 0),
        (Some(_), false) => {
            let base = changes::comparison_base(repo, base_name).await.context("found no base branch to compare with")?;
            let from = line(worktree, &["merge-base", "HEAD", &base])
                .await
                .with_context(|| format!("this branch shares no history with {base}"))?;
            let commits = count(worktree, &format!("{from}..HEAD")).await.unwrap_or(0);
            (base, Some(from), commits)
        }
    };

    let mut stat = Diffstat { base, files: 0, added: 0, removed: 0, commits, uncommitted: 0, unpushed: None };
    if let Some(from) = &from {
        let numstat = text(worktree, &["diff", "--numstat", "-M", "--no-ext-diff", from]).await?;
        for row in numstat.lines() {
            let mut parts = row.splitn(3, '\t');
            let (Some(added), Some(removed)) = (parts.next(), parts.next()) else {
                continue;
            };
            stat.files += 1;
            // Binary files count as a file, without lines.
            stat.added += added.parse::<u32>().unwrap_or(0);
            stat.removed += removed.parse::<u32>().unwrap_or(0);
        }
    }
    let untracked = text(worktree, &["ls-files", "--others", "--exclude-standard", "-z"]).await?;
    let untracked: Vec<&str> = untracked.split('\0').filter(|p| !p.is_empty()).collect();
    stat.files += untracked.len() as u32;
    for path in untracked.iter().take(UNTRACKED_FILES) {
        stat.added += lines_in(&worktree.join(path));
    }
    if from.is_none() {
        // No commits yet: every tracked file is new too.
        let tracked = text(worktree, &["ls-files", "-z"]).await.unwrap_or_default();
        for path in tracked.split('\0').filter(|p| !p.is_empty()) {
            stat.files += 1;
            stat.added += lines_in(&worktree.join(path));
        }
    }
    let status = text(worktree, &["status", "--porcelain", "--untracked-files=all"]).await?;
    stat.uncommitted = status.lines().filter(|l| !l.trim().is_empty()).count() as u32;
    if head.is_some() {
        stat.unpushed = unpushed(worktree).await;
    }
    Ok(stat)
}

/// Commits on HEAD its remote branch lacks: against the upstream when one is
/// set, else origin's branch of the same name. None: never pushed.
async fn unpushed(worktree: &Path) -> Option<u32> {
    if line(worktree, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}"]).await.is_some() {
        return count(worktree, "@{upstream}..HEAD").await;
    }
    let branch = line(worktree, &["symbolic-ref", "-q", "--short", "HEAD"]).await?;
    let remote = format!("refs/remotes/origin/{branch}");
    line(worktree, &["rev-parse", "--verify", "-q", &remote]).await?;
    count(worktree, &format!("{remote}..HEAD")).await
}

/// Lines in a small text file; 0 for a big or binary one.
pub(crate) fn lines_in(path: &Path) -> u32 {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() && m.len() <= UNTRACKED_BYTES => {}
        _ => return 0,
    }
    let Ok(bytes) = std::fs::read(path) else {
        return 0;
    };
    if bytes.contains(&0) {
        return 0;
    }
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count();
    (newlines + usize::from(!bytes.is_empty() && !bytes.ends_with(b"\n"))) as u32
}

/// The pull request for the checkout's branch, with whether it merges
/// cleanly; None when there's none (or no GitHub remote).
pub async fn pull_request(worktree: &Path) -> Result<Option<Pr>> {
    let _slot = GH_SLOTS.acquire().await.context("gh slots closed")?;
    let fields = "number,title,url,state,isDraft,baseRefName,reviewDecision,statusCheckRollup,mergeable";
    let run = tokio::process::Command::new("gh")
        .args(["pr", "view", "--json", fields])
        .current_dir(worktree)
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(GH_TIMEOUT, run)
        .await
        .context("GitHub took too long to answer")?
        .context("running gh (is the GitHub CLI installed?)")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        // No PR for this branch, no branch (a detached HEAD), or no GitHub repo.
        let none = ["no pull requests found", "not on any branch", "no git remotes found", "known GitHub host", "not a git repository"];
        if none.iter().any(|n| err.contains(n)) {
            return Ok(None);
        }
        bail!("{}", err.trim());
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).context("reading gh's answer")?;
    let mergeable = v["mergeable"].as_str().filter(|m| !m.is_empty()).map(str::to_string);
    Ok(Some(Pr::from(changes::parse_pr(&v), mergeable)))
}

/// A hash of the checkout's git state from file times and sizes alone, no
/// git run: HEAD, the index, the reflog, the branch's ref and origin's copy
/// of it. Commits, checkouts, staging, pushes and fetches all move it; an
/// edit not yet staged doesn't (the session's own turns are caught by its
/// status changing).
pub fn stamp(worktree: &Path) -> u64 {
    let mut h = DefaultHasher::new();
    let dotgit = worktree.join(".git");
    let gitdir = match std::fs::read_to_string(&dotgit) {
        Ok(text) => match text.trim().strip_prefix("gitdir:") {
            Some(path) => worktree.join(path.trim()),
            None => dotgit,
        },
        Err(_) => dotgit,
    };
    let common = match std::fs::read_to_string(gitdir.join("commondir")) {
        Ok(path) => gitdir.join(path.trim()),
        Err(_) => gitdir.clone(),
    };
    let head = std::fs::read_to_string(gitdir.join("HEAD")).unwrap_or_default();
    head.hash(&mut h);
    let mut files: Vec<PathBuf> = vec![gitdir.join("HEAD"), gitdir.join("index"), gitdir.join("logs/HEAD"), common.join("packed-refs")];
    if let Some(reference) = head.trim().strip_prefix("ref: ") {
        files.push(common.join(reference));
        if let Some(branch) = reference.strip_prefix("refs/heads/") {
            files.push(common.join("refs/remotes/origin").join(branch));
        }
    }
    for file in files {
        match std::fs::metadata(&file) {
            Ok(m) => {
                m.len().hash(&mut h);
                m.modified().ok().hash(&mut h);
            }
            Err(_) => 0u8.hash(&mut h),
        }
    }
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[tokio::test]
    async fn counts_a_branch_against_its_base() {
        let root = std::env::temp_dir().join(format!("outcome-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let repo = root.join("repo");
        let wt = root.join("wt");
        std::fs::create_dir_all(&repo).unwrap();
        sh(&repo, "git init -q -b main && printf 'a\\nb\\n' > a.txt && git add . && git commit -qm base");
        sh(&repo, &format!("git worktree add -q -b feature {} main", wt.display()));
        let before = stamp(&wt);
        sh(&wt, "printf 'a\\nB\\nc\\n' > a.txt && git commit -qam change && printf 'x\\n' > new.txt && printf 'z\\n' >> a.txt");
        assert_ne!(before, stamp(&wt), "a commit moves the stamp");

        let stat = diffstat(&wt, &repo, false, Some("main")).await.unwrap();
        assert_eq!(stat.base, "main");
        assert_eq!((stat.files, stat.commits, stat.uncommitted, stat.unpushed), (2, 1, 2, None));
        // a.txt: b → B, + c, + z; new.txt: + x.
        assert_eq!((stat.added, stat.removed), (4, 1));

        let main = diffstat(&repo, &repo, true, None).await.unwrap();
        assert_eq!((main.base.as_str(), main.files, main.commits), ("HEAD", 0, 0));
        let _ = std::fs::remove_dir_all(&root);
    }
}
