//! What a worktree has changed, to review from the phone: its uncommitted
//! edits, or everything its branch holds that the base lacks; and the pull
//! request open for its branch, from `gh`.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

/// Lines of one file's patch the phone gets; the rest is cut.
const FILE_LINES: usize = 2000;
/// Patch bytes in one answer; files past it come without a patch.
const TOTAL_BYTES: usize = 1_500_000;
/// Untracked files listed, and the size past which one is listed only.
const UNTRACKED_FILES: usize = 200;
const UNTRACKED_BYTES: u64 = 512 * 1024;
const COMMITS: usize = 100;
const GIT_TIMEOUT: Duration = Duration::from_secs(20);
const GH_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Edits since the last commit, untracked files included.
    Uncommitted,
    /// Everything since the branch left its base: commits and edits.
    Branch,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Uncommitted => "uncommitted",
            Scope::Branch => "branch",
        }
    }
}

#[derive(Serialize)]
pub struct Changes {
    /// What the files are compared with: `HEAD`, or the base the branch
    /// left (`origin/main`).
    pub base: String,
    /// The commit the files are compared with (empty: nothing to compare
    /// with yet), to read a file's earlier version by.
    pub from: String,
    /// The branch's commits the base lacks, newest first (branch scope).
    pub commits: Vec<Commit>,
    pub files: Vec<FileDiff>,
    /// What these changes hold, hashed: a diagram drawn from them is known
    /// to be out of date once it differs.
    pub fingerprint: String,
}

#[derive(Serialize)]
pub struct Commit {
    pub sha: String,
    pub subject: String,
    /// Epoch ms.
    pub at: i64,
}

#[derive(Debug, Default, Serialize)]
pub struct FileDiff {
    pub path: String,
    pub old_path: Option<String>,
    /// added, modified, deleted, renamed or untracked.
    pub status: &'static str,
    pub added: u32,
    pub removed: u32,
    pub binary: bool,
    /// Hunks only, from the first `@@`: what the phone renders.
    pub patch: String,
    /// The patch was cut short, or left out for size.
    pub truncated: bool,
    /// What the file holds on disk now, hashed (empty when it's gone, or
    /// for a pull request's diff): how a file marked reviewed is known to
    /// have changed since.
    pub hash: String,
}

/// `git -C dir`, without the optional index lock: a refreshed stat cache
/// written back under an agent's own `git commit` makes it fail (nebula
/// runs its git the same way).
pub(crate) async fn git(dir: &Path, args: &[&str]) -> Result<std::process::Output> {
    let run = tokio::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "core.quotePath=false"])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    tokio::time::timeout(GIT_TIMEOUT, run)
        .await
        .context("git took too long")?
        .context("running git")
}

async fn git_text(dir: &Path, args: &[&str]) -> Result<String> {
    let out = git(dir, args).await?;
    if !out.status.success() {
        bail!("git {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

async fn git_line(dir: &Path, args: &[&str]) -> Option<String> {
    let text = git_text(dir, args).await.ok()?;
    let line = text.trim();
    (!line.is_empty()).then(|| line.to_string())
}

/// What a branch is measured against, as nebula's delete check does it:
/// the worktree base branch setting (origin's copy first), else origin's
/// default branch, else the main checkout's branch. Local refs only.
pub(crate) async fn comparison_base(repo: &Path, configured: Option<&str>) -> Option<String> {
    if let Some(name) = configured {
        let name = name.strip_prefix("origin/").unwrap_or(name);
        for candidate in [format!("origin/{name}"), name.to_string()] {
            let verify = format!("{candidate}^{{commit}}");
            if git_line(repo, &["rev-parse", "--verify", "-q", &verify]).await.is_some() {
                return Some(candidate);
            }
        }
    }
    if let Some(head) = git_line(repo, &["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"]).await {
        return Some(head);
    }
    git_line(repo, &["symbolic-ref", "-q", "--short", "HEAD"]).await
}

/// `worktree`'s changes. `repo` is the project's main checkout, where the
/// base is looked up.
pub async fn read(worktree: &Path, repo: &Path, scope: Scope, configured_base: Option<&str>) -> Result<Changes> {
    let head = git_line(worktree, &["rev-parse", "--verify", "-q", "HEAD"]).await;
    let (base, from, commits) = match scope {
        Scope::Uncommitted => {
            let from = match &head {
                Some(sha) => sha.clone(),
                // No commit yet: everything is new.
                None => git_line(worktree, &["hash-object", "-t", "tree", "/dev/null"])
                    .await
                    .context("finding git's empty tree")?,
            };
            ("HEAD".to_string(), from, Vec::new())
        }
        Scope::Branch => {
            if head.is_none() {
                bail!("this checkout has no commits yet");
            }
            let base = comparison_base(repo, configured_base)
                .await
                .context("found no base branch to compare with")?;
            let from = git_line(worktree, &["merge-base", "HEAD", &base])
                .await
                .with_context(|| format!("this branch shares no history with {base}"))?;
            let commits = commits(worktree, &from).await?;
            (base, from, commits)
        }
    };

    let tracked = git_text(
        worktree,
        &["diff", &from, "-M", "--no-color", "--no-ext-diff", "--src-prefix=a/", "--dst-prefix=b/"],
    )
    .await?;
    let mut files = parse_patch(&tracked);
    files.extend(untracked(worktree).await?);
    fit(&mut files);
    for file in &mut files {
        file.hash = content_hash(&worktree.join(&file.path)).await;
    }
    // The empty tree has no files to read back.
    let from = if head.is_none() && matches!(scope, Scope::Uncommitted) { String::new() } else { from };
    let fingerprint = fingerprint(&base, &from, &files);
    Ok(Changes { base, from, commits, files, fingerprint })
}

fn fingerprint(base: &str, from: &str, files: &[FileDiff]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for part in [base, from] {
        h.update(part.as_bytes());
        h.update([0]);
    }
    for f in files {
        for part in [f.path.as_str(), f.status, f.hash.as_str(), f.patch.as_str()] {
            h.update(part.as_bytes());
            h.update([0]);
        }
    }
    hex::encode(&h.finalize()[..8])
}

/// A short hash of a file's bytes; empty when it can't be read.
async fn content_hash(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    match tokio::fs::read(path).await {
        Ok(bytes) => hex::encode(&Sha256::digest(&bytes)[..8]),
        Err(_) => String::new(),
    }
}

/// Keeps one answer's patches under [`TOTAL_BYTES`]: files past it come
/// without one.
pub(crate) fn fit(files: &mut [FileDiff]) {
    let mut budget = TOTAL_BYTES;
    for file in files {
        if file.patch.len() > budget {
            file.patch.clear();
            file.truncated = true;
        } else {
            budget -= file.patch.len();
        }
    }
}

async fn commits(worktree: &Path, from: &str) -> Result<Vec<Commit>> {
    let range = format!("{from}..HEAD");
    let limit = format!("-n{COMMITS}");
    let text = git_text(worktree, &["log", "--format=%h%x00%s%x00%ct", &limit, &range]).await?;
    Ok(text
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\0');
            let sha = parts.next()?.to_string();
            let subject = parts.next()?.to_string();
            let at = parts.next()?.parse::<i64>().ok()? * 1000;
            Some(Commit { sha, subject, at })
        })
        .collect())
}

/// New files git doesn't track yet, shown whole.
async fn untracked(worktree: &Path) -> Result<Vec<FileDiff>> {
    let list = git_text(worktree, &["ls-files", "--others", "--exclude-standard", "-z"]).await?;
    let mut files = Vec::new();
    for path in list.split('\0').filter(|p| !p.is_empty()).take(UNTRACKED_FILES) {
        let size = std::fs::metadata(worktree.join(path)).map(|m| m.len()).unwrap_or(0);
        let mut file = if size > UNTRACKED_BYTES {
            FileDiff { truncated: true, ..Default::default() }
        } else {
            // --no-index exits 1 when the files differ, as these always do.
            let out = git(worktree, &["diff", "--no-index", "--no-color", "--no-ext-diff", "--", "/dev/null", path]).await?;
            parse_patch(&String::from_utf8_lossy(&out.stdout)).pop().unwrap_or_default()
        };
        file.path = path.to_string();
        file.old_path = None;
        file.status = "untracked";
        files.push(file);
    }
    Ok(files)
}

/// Splits `git diff` output into files, counting lines and keeping hunks.
pub fn parse_patch(text: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut in_hunks = false;
    let mut lines_kept = 0;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            files.push(FileDiff { path: header_path(rest), status: "modified", ..Default::default() });
            in_hunks = false;
            lines_kept = 0;
            continue;
        }
        let Some(file) = files.last_mut() else { continue };
        if !in_hunks {
            if line.starts_with("@@") {
                in_hunks = true;
            } else {
                if let Some(path) = line.strip_prefix("--- ") {
                    if path == "/dev/null" {
                        file.status = "added";
                    }
                } else if let Some(path) = line.strip_prefix("+++ ") {
                    match path.strip_prefix("b/") {
                        Some(path) => file.path = path.to_string(),
                        None => file.status = "deleted",
                    }
                } else if line.starts_with("new file mode") {
                    file.status = "added";
                } else if line.starts_with("deleted file mode") {
                    file.status = "deleted";
                } else if let Some(path) = line.strip_prefix("rename from ") {
                    file.old_path = Some(path.to_string());
                    file.status = "renamed";
                } else if let Some(path) = line.strip_prefix("rename to ") {
                    file.path = path.to_string();
                } else if line.starts_with("Binary files") {
                    file.binary = true;
                }
                continue;
            }
        } else {
            match line.as_bytes().first() {
                Some(b'+') => file.added += 1,
                Some(b'-') => file.removed += 1,
                _ => {}
            }
        }
        if lines_kept < FILE_LINES {
            file.patch.push_str(line);
            file.patch.push('\n');
            lines_kept += 1;
        } else {
            file.truncated = true;
        }
    }
    files
}

/// The path in `a/<path> b/<path>`, which repeats it.
fn header_path(rest: &str) -> String {
    let n = rest.len().saturating_sub(5) / 2;
    match (rest.get(..2), rest.get(2 + n..5 + n), rest.get(5 + n..)) {
        (Some("a/"), Some(" b/"), Some(path)) => path.to_string(),
        _ => rest.to_string(),
    }
}

#[derive(Serialize)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub url: String,
    /// open, draft, merged or closed.
    pub state: String,
    pub base: String,
    /// APPROVED, CHANGES_REQUESTED or REVIEW_REQUIRED, when set.
    pub review: Option<String>,
    pub checks: Checks,
}

#[derive(Default, Serialize)]
pub struct Checks {
    pub passed: u32,
    pub failed: u32,
    pub pending: u32,
}

/// The pull request for the branch checked out in `worktree`, if any.
pub async fn pull_request(worktree: &Path) -> Result<Option<PullRequest>> {
    let run = tokio::process::Command::new("gh")
        .args(["pr", "view", "--json", "number,title,url,state,isDraft,baseRefName,reviewDecision,statusCheckRollup"])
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
        // No PR for this branch, or a repo that isn't on GitHub at all.
        let none = ["no pull requests found", "no git remotes found", "known GitHub host"];
        if none.iter().any(|n| err.contains(n)) {
            return Ok(None);
        }
        bail!("{}", err.trim());
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).context("reading gh's answer")?;
    Ok(Some(parse_pr(&v)))
}

pub(crate) fn parse_pr(v: &serde_json::Value) -> PullRequest {
    let text = |key: &str| v[key].as_str().unwrap_or_default().to_string();
    let state = match (text("state").as_str(), v["isDraft"].as_bool().unwrap_or(false)) {
        ("OPEN", true) => "draft".to_string(),
        (state, _) => state.to_lowercase(),
    };
    let mut checks = Checks::default();
    for check in v["statusCheckRollup"].as_array().into_iter().flatten() {
        let field = |key: &str| check[key].as_str().unwrap_or_default();
        // A CheckRun has a status and, once completed, a conclusion; a
        // commit status (StatusContext) has a state.
        let outcome = if check["__typename"] == "StatusContext" {
            field("state")
        } else if field("status") != "COMPLETED" {
            "PENDING"
        } else {
            field("conclusion")
        };
        match outcome {
            "SUCCESS" | "NEUTRAL" | "SKIPPED" => checks.passed += 1,
            "PENDING" | "EXPECTED" | "" => checks.pending += 1,
            _ => checks.failed += 1,
        }
    }
    PullRequest {
        number: v["number"].as_u64().unwrap_or_default(),
        title: text("title"),
        url: text("url"),
        state,
        base: text("baseRefName"),
        review: Some(text("reviewDecision")).filter(|r| !r.is_empty()),
        checks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_patch_into_files() {
        let text = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 fn a() {}
-fn b() {}
+fn c() {}
--- not a header inside a hunk
diff --git a/old name.txt b/new name.txt
similarity index 90%
rename from old name.txt
rename to new name.txt
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
--- a/gone.txt
+++ /dev/null
@@ -1 +0,0 @@
-bye
diff --git a/logo.png b/logo.png
new file mode 100644
Binary files /dev/null and b/logo.png differ
";
        let files = parse_patch(text);
        assert_eq!(files.len(), 4);
        assert_eq!((files[0].path.as_str(), files[0].status), ("src/lib.rs", "modified"));
        assert_eq!((files[0].added, files[0].removed), (1, 2));
        assert!(files[0].patch.starts_with("@@ -1,3"));
        assert_eq!(files[1].path, "new name.txt");
        assert_eq!(files[1].old_path.as_deref(), Some("old name.txt"));
        assert_eq!(files[1].status, "renamed");
        assert_eq!((files[2].path.as_str(), files[2].status, files[2].removed), ("gone.txt", "deleted", 1));
        assert_eq!((files[3].path.as_str(), files[3].status, files[3].binary), ("logo.png", "added", true));
    }

    #[test]
    fn reads_a_pull_request() {
        let v = serde_json::json!({
            "number": 7, "title": "Add main", "url": "https://github.com/o/r/pull/7",
            "state": "OPEN", "isDraft": true, "baseRefName": "main", "reviewDecision": "",
            "statusCheckRollup": [
                { "__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SUCCESS" },
                { "__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SKIPPED" },
                { "__typename": "CheckRun", "status": "COMPLETED", "conclusion": "FAILURE" },
                { "__typename": "CheckRun", "status": "IN_PROGRESS", "conclusion": "" },
                { "__typename": "StatusContext", "state": "PENDING" },
                { "__typename": "StatusContext", "state": "ERROR" },
            ],
        });
        let pr = parse_pr(&v);
        assert_eq!((pr.number, pr.state.as_str(), pr.review), (7, "draft", None));
        assert_eq!((pr.checks.passed, pr.checks.failed, pr.checks.pending), (2, 2, 2));
        let merged = parse_pr(&serde_json::json!({ "state": "MERGED", "isDraft": false, "reviewDecision": "APPROVED" }));
        assert_eq!((merged.state.as_str(), merged.review.as_deref()), ("merged", Some("APPROVED")));
    }

    #[test]
    fn cuts_long_patches() {
        let body: String = (0..FILE_LINES + 50).map(|i| format!("+line {i}\n")).collect();
        let text = format!("diff --git a/big b/big\n--- a/big\n+++ b/big\n@@ -0,0 +1 @@\n{body}");
        let file = &parse_patch(&text)[0];
        assert!(file.truncated);
        assert_eq!(file.added as usize, FILE_LINES + 50);
        assert_eq!(file.patch.lines().count(), FILE_LINES);
    }
}
