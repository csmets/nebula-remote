//! Open issues on a project's GitHub repo, to read from the phone and put a
//! session on: the list, and one issue with its conversation. Like the pull
//! requests, everything comes from `gh` in the project's main checkout, so
//! it sees the same repo and login nebula's own ISSUES MODAL does.
//!
//! A session started for an issue is nebula's ISSUE SESSION: the daemon
//! keeps the issue's URL on the session and tells the agent which issue it
//! is for on every spawn. The URL is asked of GitHub ([`url`]), never taken
//! from the phone.

use crate::prs::{graphql, text};
use crate::screen::Conflict;
use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

/// One page, as nebula's own list caps it.
const LIST_LIMIT: u32 = 100;
/// The comments one issue's page shows, newest kept.
const COMMENTS: u32 = 100;

/// What a row shows, asked of each issue. The body rides along, as
/// nebula's list has it, so an issue opens at once; the comments are a
/// count until one is opened.
const FIELDS: &str = "number url title body createdAt updatedAt author { login } \
    labels(first: 20) { nodes { name color } } assignees(first: 10) { nodes { login } } \
    comments { totalCount }";

#[derive(Debug, Serialize)]
pub struct Issue {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    /// Markdown, as written.
    pub body: String,
    /// RFC 3339.
    pub created_at: String,
    pub updated_at: String,
    pub labels: Vec<Label>,
    pub assignees: Vec<String>,
    pub comments: u64,
    /// Assigned to you.
    pub assigned: bool,
    /// You opened it.
    pub mine: bool,
}

#[derive(Debug, Serialize)]
pub struct Label {
    pub name: String,
    /// Hex, without the `#`.
    pub color: String,
}

#[derive(Serialize)]
pub struct IssueList {
    /// Your GitHub login.
    pub viewer: String,
    /// Open issues in all, past the page shown.
    pub total: u64,
    /// Newest first.
    pub issues: Vec<Issue>,
}

#[derive(Debug, Serialize)]
pub struct IssueDetail {
    #[serde(flatten)]
    pub issue: Issue,
    /// open or closed.
    pub state: String,
    /// Oldest first; the newest [`COMMENTS`] of them.
    pub thread: Vec<Comment>,
}

#[derive(Debug, Serialize)]
pub struct Comment {
    pub author: String,
    /// RFC 3339.
    pub at: String,
    /// Markdown, as written.
    pub body: String,
}

/// Every open issue on `repo`'s GitHub repo, newest first. Pull requests
/// are not in it.
pub async fn list(repo: &Path) -> Result<IssueList> {
    let query = format!(
        "query($owner: String!, $repo: String!, $limit: Int!) {{ viewer {{ login }} \
         repository(owner: $owner, name: $repo) {{ \
         issues(states: OPEN, first: $limit, orderBy: {{field: CREATED_AT, direction: DESC}}) {{ \
         totalCount nodes {{ {FIELDS} }} }} }} }}"
    );
    parse_list(&graphql(repo, &query, &[("limit", LIST_LIMIT.to_string())]).await?)
}

fn parse_list(answer: &Value) -> Result<IssueList> {
    let data = &answer["data"];
    let viewer = text(&data["viewer"], "login");
    let page = &data["repository"]["issues"];
    let rows = page["nodes"].as_array().context("GitHub sent no list of issues")?;
    let issues = rows.iter().filter(|v| v["number"].is_u64()).map(|v| parse_issue(v, &viewer)).collect();
    Ok(IssueList { total: page["totalCount"].as_u64().unwrap_or_default(), viewer, issues })
}

/// One issue, open or closed, with its conversation.
pub async fn detail(repo: &Path, number: u64) -> Result<IssueDetail> {
    let query = format!(
        "query($owner: String!, $repo: String!, $number: Int!, $comments: Int!) {{ viewer {{ login }} \
         repository(owner: $owner, name: $repo) {{ issue(number: $number) {{ {FIELDS} state \
         thread: comments(last: $comments) {{ nodes {{ author {{ login }} createdAt body }} }} }} }} }}"
    );
    let fields = [("number", number.to_string()), ("comments", COMMENTS.to_string())];
    parse_detail(&graphql(repo, &query, &fields).await?)
}

fn parse_detail(answer: &Value) -> Result<IssueDetail> {
    let data = &answer["data"];
    let v = &data["repository"]["issue"];
    if !v["number"].is_u64() {
        return Err(Conflict("No such issue on this repo.".into()).into());
    }
    let viewer = text(&data["viewer"], "login");
    let thread = nodes(&v["thread"])
        .iter()
        .map(|c| Comment { author: text(&c["author"], "login"), at: text(c, "createdAt"), body: text(c, "body") })
        .collect();
    Ok(IssueDetail { issue: parse_issue(v, &viewer), state: text(v, "state").to_lowercase(), thread })
}

/// The address nebula keeps on an ISSUE SESSION: GitHub's, for an issue
/// that is there and still open.
pub async fn url(repo: &Path, number: u64) -> Result<String> {
    let query = "query($owner: String!, $repo: String!, $number: Int!) { \
        repository(owner: $owner, name: $repo) { issue(number: $number) { url state } } }";
    let answer = graphql(repo, query, &[("number", number.to_string())]).await?;
    let issue = &answer["data"]["repository"]["issue"];
    let url = text(issue, "url");
    if url.is_empty() {
        return Err(Conflict("No such issue on this repo.".into()).into());
    }
    if text(issue, "state") != "OPEN" {
        return Err(Conflict(format!("Issue #{number} is closed.")).into());
    }
    Ok(url)
}

/// A connection's nodes, as GitHub lists them.
fn nodes(v: &Value) -> &[Value] {
    v["nodes"].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn parse_issue(v: &Value, viewer: &str) -> Issue {
    let author = text(&v["author"], "login");
    let assignees: Vec<String> = nodes(&v["assignees"]).iter().map(|a| text(a, "login")).filter(|a| !a.is_empty()).collect();
    Issue {
        number: v["number"].as_u64().unwrap_or_default(),
        title: text(v, "title"),
        url: text(v, "url"),
        body: text(v, "body"),
        created_at: text(v, "createdAt"),
        updated_at: text(v, "updatedAt"),
        labels: nodes(&v["labels"])
            .iter()
            .map(|l| Label { name: text(l, "name"), color: text(l, "color") })
            .filter(|l| !l.name.is_empty())
            .collect(),
        assigned: !viewer.is_empty() && assignees.iter().any(|a| a == viewer),
        mine: !viewer.is_empty() && author == viewer,
        assignees,
        author,
        comments: v["comments"]["totalCount"].as_u64().unwrap_or_default(),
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
            "repository": { "issues": { "totalCount": 140, "nodes": [
                { "number": 15, "title": "Login redirect loops", "url": "https://github.com/o/r/issues/15",
                  "body": "Steps.", "createdAt": "2026-12-01T10:00:00Z", "updatedAt": "2026-12-13T19:15:31Z",
                  "author": { "login": "dana" },
                  "labels": { "nodes": [{ "name": "bug", "color": "d73a4a" }, { "name": "" }] },
                  "assignees": { "nodes": [{ "login": "me" }] },
                  "comments": { "totalCount": 3 } },
                { "number": 14, "title": "Mine", "author": { "login": "me" }, "labels": { "nodes": [] } },
                { "number": 13, "title": "Ghost", "author": null },
                { "title": "no number: dropped" },
            ] } },
        } });
        let list = parse_list(&answer).unwrap();
        assert_eq!((list.viewer.as_str(), list.total, list.issues.len()), ("me", 140, 3));
        let [bug, mine, ghost] = &list.issues[..] else { unreachable!() };
        assert_eq!((bug.number, bug.comments, bug.assigned, bug.mine), (15, 3, true, false));
        assert_eq!(bug.labels.iter().map(|l| (l.name.as_str(), l.color.as_str())).collect::<Vec<_>>(), [("bug", "d73a4a")]);
        assert_eq!((mine.assigned, mine.mine, mine.comments), (false, true, 0));
        assert_eq!((ghost.author.as_str(), ghost.mine), ("", false));
    }

    #[test]
    fn reads_one_issue() {
        let answer = json!({ "data": {
            "viewer": { "login": "me" },
            "repository": { "issue": {
                "number": 5, "title": "Crash", "state": "CLOSED", "body": "Why.",
                "comments": { "totalCount": 1 },
                "thread": { "nodes": [{ "author": { "login": "dana" }, "createdAt": "2026-12-01T10:00:00Z", "body": "Same here." }] },
            } },
        } });
        let issue = parse_detail(&answer).unwrap();
        assert_eq!((issue.state.as_str(), issue.issue.body.as_str(), issue.thread.len()), ("closed", "Why.", 1));
        assert_eq!((issue.thread[0].author.as_str(), issue.thread[0].body.as_str()), ("dana", "Same here."));
        let missing = json!({ "data": { "viewer": { "login": "me" }, "repository": { "issue": null } } });
        assert!(parse_detail(&missing).unwrap_err().downcast_ref::<Conflict>().is_some());
    }
}
