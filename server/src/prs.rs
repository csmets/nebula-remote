//! Pull requests open on a project's GitHub repo, to review from the phone:
//! the list, one pull request's description, commits and diff, and the
//! branch its PR SESSION's worktree is checked out on. Everything comes
//! from `gh`, run in the project's main checkout, so it sees the same repo
//! and login nebula's own OPEN PRS group does.

use crate::changes::{self, FileDiff};
use crate::screen::Conflict;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

const GH_TIMEOUT: Duration = Duration::from_secs(30);
/// One page, as nebula's own list caps it: GraphQL gives no more in one
/// request.
const LIST_LIMIT: u32 = 100;
/// The commits one pull request's page lists, newest last.
const COMMITS: u32 = 100;

/// What a row shows, asked of each pull request. Reviews are left out:
/// `latestReviews` on a hundred rows took GitHub five seconds, and
/// `viewerLatestReview` says what matters here in no time. The checks are
/// the rollup's one word, never the contexts (those time out on a busy
/// repo, as nebula found).
const FIELDS: &str = "number url title isDraft state headRefName baseRefName isCrossRepository \
    headRepositoryOwner { login } author { login } createdAt updatedAt additions deletions \
    changedFiles reviewDecision viewerLatestReview { state } \
    commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }";

/// Who's asked to review what. `review-requested` counts the teams you're
/// in; `user-review-requested` only you by name. GitHub drops a request
/// once it's answered, so these are the reviews still owed.
const SEARCHES: &str = "requested: search(query: $requested, type: ISSUE, first: 100) { nodes { ... on PullRequest { number } } } \
    direct: search(query: $direct, type: ISSUE, first: 100) { nodes { ... on PullRequest { number } } }";

#[derive(Debug, Serialize)]
pub struct OpenPr {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    /// open, draft, merged or closed.
    pub state: String,
    /// The branch its checkout is on ([`checkout_branch`]).
    pub head: String,
    pub base: String,
    /// RFC 3339.
    pub created_at: String,
    pub updated_at: String,
    pub additions: u64,
    pub deletions: u64,
    pub changed_files: u64,
    /// passing, failing or pending; None when it has no checks.
    pub checks: Option<&'static str>,
    /// APPROVED, CHANGES_REQUESTED or REVIEW_REQUIRED, when set.
    pub review: Option<String>,
    /// Your review is still asked for: `you` by name, or `team` through a
    /// team you're in.
    pub requested: Option<&'static str>,
    /// Your latest review: APPROVED, CHANGES_REQUESTED, COMMENTED,
    /// DISMISSED or PENDING (started, not sent).
    pub reviewed: Option<String>,
    /// You opened it.
    pub mine: bool,
}

#[derive(Serialize)]
pub struct PrList {
    /// Your GitHub login.
    pub viewer: String,
    /// Open pull requests in all, past the page shown.
    pub total: u64,
    /// Most recently active first.
    pub prs: Vec<OpenPr>,
}

#[derive(Debug, Serialize)]
pub struct PrDetail {
    #[serde(flatten)]
    pub pr: OpenPr,
    /// Markdown, as written.
    pub body: String,
    /// Oldest first.
    pub commits: Vec<PrCommit>,
    pub commit_count: u64,
}

#[derive(Debug, Serialize)]
pub struct PrCommit {
    pub sha: String,
    pub subject: String,
    /// RFC 3339.
    pub at: String,
}

/// Brings origin's copy of a pull request's base up to date, so the
/// worktree's branch diff meets it where GitHub does: a stale `origin/main`
/// shows main's own newer commits as the branch's.
pub async fn fetch_base(repo: &Path, base: &str) -> Result<()> {
    if base.is_empty() || base.starts_with('-') {
        bail!("no base branch to fetch");
    }
    let out = changes::git(repo, &["fetch", "--quiet", "origin", base]).await?;
    if !out.status.success() {
        bail!("git fetch: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// Where a PR SESSION runs: nebula wants the pull request's URL and the
/// branch to check it out on.
pub struct Target {
    pub url: String,
    pub head: String,
    /// The branch it merges into.
    pub base: String,
}

async fn gh(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let run = tokio::process::Command::new("gh")
        .args(args)
        .current_dir(repo)
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(GH_TIMEOUT, run)
        .await
        .context("GitHub took too long to answer")?
        .context("running gh (is the GitHub CLI installed?)")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let err = err.trim();
        if ["no git remotes found", "known GitHub host"].iter().any(|n| err.contains(n)) {
            return Err(Conflict("This project's repo isn't on GitHub.".into()).into());
        }
        if err.contains("Could not resolve to a PullRequest") || err.contains("no pull requests found") {
            return Err(Conflict("No such pull request on this repo.".into()).into());
        }
        if err.contains("gh auth login") {
            return Err(Conflict("The GitHub CLI isn't logged in on your PC: run `gh auth login` there.".into()).into());
        }
        bail!("{err}");
    }
    Ok(out.stdout)
}

/// A GraphQL query against the checkout's own repo: `gh` fills `{owner}`
/// and `{repo}` in from its remote, inside any field.
async fn graphql(repo: &Path, query: &str, fields: &[(&str, String)]) -> Result<Value> {
    let mut args: Vec<String> = ["api", "graphql", "-F", "owner={owner}", "-F", "repo={repo}"].map(String::from).to_vec();
    for (key, value) in fields {
        args.push("-F".into());
        args.push(format!("{key}={value}"));
    }
    args.push("-f".into());
    args.push(format!("query={query}"));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = gh(repo, &args).await?;
    let answer: Value = serde_json::from_slice(&out).context("reading GitHub's answer")?;
    if let Some(message) = answer.pointer("/errors/0/message").and_then(Value::as_str) {
        bail!("GitHub: {message}");
    }
    Ok(answer)
}

fn searches() -> [(&'static str, String); 2] {
    [
        ("requested", "repo:{owner}/{repo} is:pr is:open review-requested:@me".into()),
        ("direct", "repo:{owner}/{repo} is:pr is:open user-review-requested:@me".into()),
    ]
}

/// Every open pull request on `repo`'s GitHub repo, most recently active
/// first. Drafts are in it.
pub async fn list(repo: &Path) -> Result<PrList> {
    let query = format!(
        "query($owner: String!, $repo: String!, $limit: Int!, $requested: String!, $direct: String!) {{ \
         viewer {{ login }} repository(owner: $owner, name: $repo) {{ \
         pullRequests(states: OPEN, first: $limit, orderBy: {{field: UPDATED_AT, direction: DESC}}) {{ \
         totalCount nodes {{ {FIELDS} }} }} }} {SEARCHES} }}"
    );
    let mut fields = vec![("limit", LIST_LIMIT.to_string())];
    fields.extend(searches());
    parse_list(&graphql(repo, &query, &fields).await?)
}

fn parse_list(answer: &Value) -> Result<PrList> {
    let data = &answer["data"];
    let viewer = text(&data["viewer"], "login");
    let asked = Asked::of(data);
    let page = &data["repository"]["pullRequests"];
    let rows = page["nodes"].as_array().context("GitHub sent no list of pull requests")?;
    let prs = rows.iter().filter(|v| v["number"].is_u64()).map(|v| parse_pr(v, &viewer, &asked)).collect();
    Ok(PrList { total: page["totalCount"].as_u64().unwrap_or_default(), viewer, prs })
}

/// One pull request, with its description and commits.
pub async fn detail(repo: &Path, number: u64) -> Result<PrDetail> {
    let query = format!(
        "query($owner: String!, $repo: String!, $number: Int!, $commits: Int!, $requested: String!, $direct: String!) {{ \
         viewer {{ login }} repository(owner: $owner, name: $repo) {{ pullRequest(number: $number) {{ {FIELDS} body \
         history: commits(last: $commits) {{ totalCount nodes {{ commit {{ abbreviatedOid messageHeadline committedDate }} }} }} \
         }} }} {SEARCHES} }}"
    );
    let mut fields = vec![("number", number.to_string()), ("commits", COMMITS.to_string())];
    fields.extend(searches());
    parse_detail(&graphql(repo, &query, &fields).await?)
}

fn parse_detail(answer: &Value) -> Result<PrDetail> {
    let data = &answer["data"];
    let v = &data["repository"]["pullRequest"];
    if !v["number"].is_u64() {
        return Err(Conflict("No such pull request on this repo.".into()).into());
    }
    let viewer = text(&data["viewer"], "login");
    let history = &v["history"];
    let commits = history["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|n| PrCommit {
            sha: text(&n["commit"], "abbreviatedOid"),
            subject: text(&n["commit"], "messageHeadline"),
            at: text(&n["commit"], "committedDate"),
        })
        .collect();
    Ok(PrDetail {
        pr: parse_pr(v, &viewer, &Asked::of(data)),
        body: text(v, "body"),
        commits,
        commit_count: history["totalCount"].as_u64().unwrap_or_default(),
    })
}

/// The pull request's changes as one patch, split into files the way the
/// worktree view splits `git diff`.
pub async fn diff(repo: &Path, number: u64) -> Result<Vec<FileDiff>> {
    let number = number.to_string();
    let out = gh(repo, &["pr", "diff", &number, "--color=never"]).await?;
    let mut files = changes::parse_patch(&String::from_utf8_lossy(&out));
    changes::fit(&mut files);
    Ok(files)
}

/// The URL and checkout branch nebula needs to start a PR SESSION, asked
/// of GitHub rather than taken from the phone.
pub async fn target(repo: &Path, number: u64) -> Result<Target> {
    let number = number.to_string();
    let out = gh(repo, &["pr", "view", &number, "--json", "number,url,headRefName,baseRefName,isCrossRepository,headRepositoryOwner"]).await?;
    let v: Value = serde_json::from_slice(&out).context("reading GitHub's answer")?;
    let head = checkout_branch(&v);
    if head.is_empty() {
        bail!("GitHub didn't say which branch #{number} is on");
    }
    Ok(Target { url: text(&v, "url"), head, base: text(&v, "baseRefName") })
}

/// The pull requests whose review is asked of you.
struct Asked {
    any: HashSet<u64>,
    direct: HashSet<u64>,
}

impl Asked {
    fn of(data: &Value) -> Self {
        let numbers = |key: &str| {
            data[key]["nodes"].as_array().into_iter().flatten().filter_map(|n| n["number"].as_u64()).collect()
        };
        Self { any: numbers("requested"), direct: numbers("direct") }
    }
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_string()
}

fn parse_pr(v: &Value, viewer: &str, asked: &Asked) -> OpenPr {
    let number = v["number"].as_u64().unwrap_or_default();
    let author = text(&v["author"], "login");
    let state = match (text(v, "state").as_str(), v["isDraft"].as_bool().unwrap_or(false)) {
        ("OPEN", true) => "draft".to_string(),
        (state, _) => state.to_lowercase(),
    };
    let rollup = v.pointer("/commits/nodes/0/commit/statusCheckRollup/state").and_then(Value::as_str);
    let checks = rollup.map(|state| match state {
        "SUCCESS" => "passing",
        "FAILURE" | "ERROR" => "failing",
        _ => "pending",
    });
    let requested = if asked.direct.contains(&number) {
        Some("you")
    } else if asked.any.contains(&number) {
        Some("team")
    } else {
        None
    };
    OpenPr {
        number,
        title: text(v, "title"),
        url: text(v, "url"),
        mine: !viewer.is_empty() && author == viewer,
        author,
        state,
        head: checkout_branch(v),
        base: text(v, "baseRefName"),
        created_at: text(v, "createdAt"),
        updated_at: text(v, "updatedAt"),
        additions: v["additions"].as_u64().unwrap_or_default(),
        deletions: v["deletions"].as_u64().unwrap_or_default(),
        changed_files: v["changedFiles"].as_u64().unwrap_or_default(),
        checks,
        review: Some(text(v, "reviewDecision")).filter(|r| !r.is_empty()),
        requested,
        reviewed: Some(text(&v["viewerLatestReview"], "state")).filter(|r| !r.is_empty()),
    }
}

/// The local branch a pull request's checkout is on, as nebula names it:
/// a same-repo pull request's head branch, and `<owner>/<head>` for a
/// fork's, whose `main` is not ours (`pr-<number>/<head>` once the fork is
/// gone). nebula fetches the branch from origin, or seeds a fork's from
/// `refs/pull/N/head`.
fn checkout_branch(v: &Value) -> String {
    let head = text(v, "headRefName");
    if head.is_empty() || !v["isCrossRepository"].as_bool().unwrap_or(false) {
        return head;
    }
    match v["headRepositoryOwner"]["login"].as_str().filter(|login| !login.is_empty()) {
        Some(owner) => format!("{owner}/{head}"),
        None => format!("pr-{}/{head}", v["number"].as_u64().unwrap_or_default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_the_list() {
        let answer = json!({ "data": {
            "viewer": { "login": "me" },
            "repository": { "pullRequests": { "totalCount": 40, "nodes": [
                { "number": 9, "title": "Fix it", "url": "https://github.com/o/r/pull/9", "isDraft": false, "state": "OPEN",
                  "headRefName": "fix-it", "baseRefName": "main", "isCrossRepository": false,
                  "headRepositoryOwner": { "login": "o" }, "author": { "login": "dana" },
                  "createdAt": "2026-12-01T10:00:00Z", "updatedAt": "2026-12-13T19:15:31Z",
                  "additions": 12, "deletions": 3, "changedFiles": 2, "reviewDecision": "REVIEW_REQUIRED",
                  "viewerLatestReview": null,
                  "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "FAILURE" } } }] } },
                { "number": 8, "title": "Mine", "url": "https://github.com/o/r/pull/8", "isDraft": true, "state": "OPEN",
                  "headRefName": "main", "baseRefName": "main", "isCrossRepository": true,
                  "headRepositoryOwner": { "login": "fan" }, "author": { "login": "me" },
                  "reviewDecision": null, "viewerLatestReview": { "state": "COMMENTED" },
                  "commits": { "nodes": [{ "commit": { "statusCheckRollup": null } }] } },
                { "number": 7, "title": "Team", "isDraft": false, "state": "OPEN", "headRefName": "t",
                  "author": null, "commits": { "nodes": [] } },
                { "title": "no number: dropped" },
            ] } },
            "requested": { "nodes": [{ "number": 9 }, { "number": 7 }] },
            "direct": { "nodes": [{ "number": 9 }] },
        } });
        let list = parse_list(&answer).unwrap();
        assert_eq!((list.viewer.as_str(), list.total, list.prs.len()), ("me", 40, 3));
        let [fix, mine, team] = &list.prs[..] else { unreachable!() };
        assert_eq!((fix.state.as_str(), fix.head.as_str(), fix.checks, fix.requested), ("open", "fix-it", Some("failing"), Some("you")));
        assert_eq!((fix.author.as_str(), fix.mine, fix.review.as_deref()), ("dana", false, Some("REVIEW_REQUIRED")));
        assert_eq!((mine.state.as_str(), mine.head.as_str(), mine.mine), ("draft", "fan/main", true));
        assert_eq!((mine.checks, mine.reviewed.as_deref(), mine.review.as_deref()), (None, Some("COMMENTED"), None));
        assert_eq!((team.requested, team.author.as_str(), team.mine), (Some("team"), "", false));
    }

    #[test]
    fn reads_one_pull_request() {
        let answer = json!({ "data": {
            "viewer": { "login": "me" },
            "repository": { "pullRequest": {
                "number": 5, "title": "Add", "state": "MERGED", "isDraft": false, "headRefName": "add", "body": "Why.",
                "history": { "totalCount": 120, "nodes": [
                    { "commit": { "abbreviatedOid": "abc1234", "messageHeadline": "First", "committedDate": "2026-12-01T10:00:00Z" } },
                ] },
            } },
            "requested": { "nodes": [] }, "direct": { "nodes": [] },
        } });
        let pr = parse_detail(&answer).unwrap();
        assert_eq!((pr.pr.state.as_str(), pr.body.as_str(), pr.commit_count), ("merged", "Why.", 120));
        assert_eq!((pr.commits[0].sha.as_str(), pr.commits[0].subject.as_str()), ("abc1234", "First"));
        let missing = json!({ "data": { "viewer": { "login": "me" }, "repository": { "pullRequest": null } } });
        assert!(parse_detail(&missing).unwrap_err().downcast_ref::<Conflict>().is_some());
    }

    #[test]
    fn a_forks_branch_carries_its_owner() {
        let same = json!({ "number": 1, "headRefName": "feat", "isCrossRepository": false });
        let fork = json!({ "number": 2, "headRefName": "main", "isCrossRepository": true, "headRepositoryOwner": { "login": "fan" } });
        let gone = json!({ "number": 3, "headRefName": "main", "isCrossRepository": true, "headRepositoryOwner": null });
        assert_eq!(checkout_branch(&same), "feat");
        assert_eq!(checkout_branch(&fork), "fan/main");
        assert_eq!(checkout_branch(&gone), "pr-3/main");
    }
}
