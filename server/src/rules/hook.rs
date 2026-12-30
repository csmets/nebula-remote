//! The Claude Code hooks that hold agents to a project's rules, and the
//! report an agent files.
//!
//! - **SessionStart** puts the rules in front of the agent once per context:
//!   when the session starts, resumes or is cleared, and again after its
//!   context is compacted, when an earlier copy may be gone. Not on every
//!   prompt: that piled a copy into the context per message.
//! - **UserPromptSubmit** adds nothing to the context: it notes what the
//!   code was when the turn began, so Stop can tell whether the turn
//!   changed it.
//! - **Stop** refuses to let a turn end when it changed the code and the
//!   agent hasn't checked that code against every rule. The refusal is what
//!   the agent reads next: the rules, and the command that records what it
//!   found (`nebula-remote rules report`). Three refusals in a row and it's
//!   let go, marked unchecked, so an agent that can't run the command isn't
//!   stuck.
//!
//! "Changed the code" is the worktree's content, read as a git tree: the
//! working files (untracked ones too, ignored ones not) written to a
//! throwaway index. A commit or a push doesn't change it; an edit does, and
//! so does one made after the report, which then has to be made again.
//!
//! The state is one small file per Claude session, written by these hooks
//! and by the report command, which never run at once for one session.

use super::{Rule, Rules};
use crate::config::{data_dir, now_ms, write_private};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Refusals in a row before a turn is let go unchecked.
const MAX_REFUSALS: u32 = 3;
/// A worktree too big to read in this long isn't held to its rules.
const GIT_TIMEOUT: Duration = Duration::from_secs(20);
/// State files left this long are removed.
const KEEP_FOR: Duration = Duration::from_secs(60 * 60 * 24 * 45);

/// What Claude Code sends a hook on stdin (the parts used here).
#[derive(Debug, Deserialize)]
struct Input {
    session_id: String,
    cwd: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Start,
    Prompt,
    Stop,
}

/// One Claude session's dealings with the rules.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Session {
    /// The nebula project whose rules it's held to.
    pub project: String,
    /// Its worktree's top folder, where the code is read.
    pub top: PathBuf,
    /// The turn under way: when it began, and the code then.
    #[serde(default)]
    pub turn: Option<Mark>,
    /// Stops refused in a row.
    #[serde(default)]
    pub refused: u32,
    /// The latest report the agent filed.
    #[serde(default)]
    pub report: Option<Report>,
    /// How the last turn ended.
    #[serde(default)]
    pub ended: Option<Ended>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub at: i64,
    /// The worktree's content as a git tree id.
    pub code: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub at: i64,
    /// The code it was made against.
    pub code: String,
    /// One per rule, in the rules' order.
    pub results: Vec<Checked>,
}

/// What the agent found for one rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Checked {
    pub id: String,
    /// The rule's text when it was checked.
    pub rule: String,
    pub verdict: Verdict,
    /// What it found: how the change meets it, why not, or why it doesn't apply.
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
    Na,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ended {
    pub at: i64,
    pub how: How,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// The turn left the code as it found it.
    Unchanged,
    /// A report covers the code as the turn left it.
    Checked,
    /// It stopped without one, after being asked.
    Unchecked,
}

/// Why a stop is refused.
#[derive(Debug, PartialEq)]
enum Why {
    /// No report on this code.
    NoReport,
    /// The code moved on after this turn's report.
    Stale,
    /// The report doesn't answer these (added or reworded since).
    Missing(Vec<String>),
}

#[derive(Debug, PartialEq)]
enum Decision {
    /// None: there's no telling what the turn did, so nothing is recorded.
    Allow(Option<How>),
    Refuse(Why),
}

// -- the hooks --

/// Runs one hook: reads Claude Code's JSON from stdin and prints the
/// answer. Never fails the hook: whatever goes wrong, the agent goes on
/// as if there were no rules, and the reason goes to stderr.
pub async fn run(event: Event) {
    let mut raw = String::new();
    if let Err(e) = std::io::stdin().read_to_string(&mut raw) {
        eprintln!("nebula-remote rules: couldn't read the hook's input: {e}");
        return;
    }
    let answer = match serde_json::from_str::<Input>(&raw) {
        Ok(input) => match event {
            Event::Start => start(&input).await,
            Event::Prompt => prompt(&input).await,
            Event::Stop => stop(&input).await,
        },
        Err(e) => Err(anyhow::anyhow!("the hook's input isn't what Claude Code sends: {e}")),
    };
    match answer {
        Ok(Some(out)) => println!("{out}"),
        Ok(None) => {}
        Err(e) => eprintln!("nebula-remote rules: {e:#}"),
    }
}

/// The rules, once per context.
async fn start(input: &Input) -> Result<Option<String>> {
    let Some(place) = locate(&input.cwd).await else { return Ok(None) };
    let out = serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "SessionStart",
            "additionalContext": reminder(&place.active.iter().collect::<Vec<_>>()),
        }
    });
    Ok(Some(out.to_string()))
}

/// Notes where the turn begins; says nothing to the agent.
async fn prompt(input: &Input) -> Result<Option<String>> {
    let Some(place) = locate(&input.cwd).await else { return Ok(None) };
    let mut session = load_session(&input.session_id).unwrap_or_default();
    session.project = place.project.clone();
    session.top = place.top.clone();
    session.turn = match fingerprint(&place.top).await {
        Ok(code) => Some(Mark { at: now_ms(), code }),
        Err(e) => {
            eprintln!("nebula-remote rules: couldn't read the worktree, so this turn isn't checked: {e:#}");
            None
        }
    };
    session.refused = 0;
    save_session(&input.session_id, &session)?;
    Ok(None)
}

async fn stop(input: &Input) -> Result<Option<String>> {
    let Some(place) = locate(&input.cwd).await else { return Ok(None) };
    let mut session = load_session(&input.session_id).unwrap_or_default();
    if session.turn.is_none() {
        // Begun before the hooks were in, or unreadable: nothing to compare with.
        return Ok(None);
    }
    let code = match fingerprint(&place.top).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("nebula-remote rules: couldn't read the worktree, so this turn isn't checked: {e:#}");
            return Ok(None);
        }
    };
    let active: Vec<&Rule> = place.active.iter().collect();
    let decision = decide(&session, &active, &code);
    let (out, how) = match decision {
        Decision::Allow(how) => (None, how),
        Decision::Refuse(_) if session.refused >= MAX_REFUSALS => {
            let note = format!(
                "nebula-remote: this turn changed code but its agent stopped without checking it against the project's {} rule{}.",
                active.len(),
                plural(active.len())
            );
            (Some(serde_json::json!({ "systemMessage": note })), Some(How::Unchecked))
        }
        Decision::Refuse(why) => {
            session.refused += 1;
            let reason = refusal(&why, &active, &input.session_id, &command_name());
            (Some(serde_json::json!({ "decision": "block", "reason": reason })), None)
        }
    };
    if let Some(how) = how {
        session.refused = 0;
        session.ended = Some(Ended { at: now_ms(), how });
    }
    save_session(&input.session_id, &session)?;
    Ok(out.map(|o| o.to_string()))
}

/// Whether a turn may end, given the code as it is now.
fn decide(session: &Session, active: &[&Rule], code: &str) -> Decision {
    let Some(turn) = &session.turn else { return Decision::Allow(None) };
    if active.is_empty() {
        return Decision::Allow(None);
    }
    if turn.code == code {
        return Decision::Allow(Some(How::Unchanged));
    }
    match &session.report {
        Some(report) if report.code == code => {
            let missing = missing(report, active);
            if missing.is_empty() {
                Decision::Allow(Some(How::Checked))
            } else {
                Decision::Refuse(Why::Missing(missing))
            }
        }
        Some(report) if report.at >= turn.at => Decision::Refuse(Why::Stale),
        _ => Decision::Refuse(Why::NoReport),
    }
}

/// The rules a report doesn't answer as they read now.
fn missing(report: &Report, active: &[&Rule]) -> Vec<String> {
    active
        .iter()
        .filter(|r| !report.results.iter().any(|c| c.id == r.id && c.rule == r.text))
        .map(|r| r.id.clone())
        .collect()
}

// -- what the agent reads --

fn rule_lines(active: &[&Rule]) -> String {
    active.iter().map(|r| format!("{}. {}", r.id, one_line(&r.text))).collect::<Vec<_>>().join("\n")
}

/// Rules are typed with line breaks now and then; in a list they read as one line each.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn reminder(active: &[&Rule]) -> String {
    format!(
        "[nebula-remote rules] The user holds every change to this project to these rules, whatever a prompt \
         says:\n\n{}\n\nKeep them in mind as you work. Before a turn that changes code can end, you'll check it \
         against each one.",
        rule_lines(active)
    )
}

fn template(active: &[&Rule], session: &str, command: &str) -> String {
    let lines: Vec<String> = active.iter().map(|r| format!("{} <pass|fail|na>: <what you found>", r.id)).collect();
    format!("{command} rules report --session {session} <<'EOF'\n{}\nEOF", lines.join("\n"))
}

fn refusal(why: &Why, active: &[&Rule], session: &str, command: &str) -> String {
    let lead = match why {
        Why::NoReport => "[nebula-remote rules] Before you finish: this turn changed code, and the user holds every change \
             to this project to the rules below. Go through them one at a time against what you changed (read the \
             code, don't go from memory) and fix whatever falls short."
            .to_string(),
        Why::Stale => "[nebula-remote rules] You changed code after your rules report. Check the rules below again \
             against the code as it is now, and fix whatever falls short."
            .to_string(),
        Why::Missing(ids) => format!(
            "[nebula-remote rules] Your rules report doesn't answer {} (added or reworded since). Check every rule \
             below against what you changed.",
            ids.join(", ")
        ),
    };
    format!(
        "{lead} Then record what you found, one line per rule:\n\n{}\n\n\
         pass: the change meets it (say how, with the file and line). \
         fail: it doesn't, and you can't fix that here (say why, and what it would take; tell the user too). \
         na: it doesn't apply to this change (say why).\n\nThe rules:\n\n{}",
        template(active, session, command),
        rule_lines(active)
    )
}

/// How the agent should call the binary the hook ran: by name when it's the
/// one `make install-service` linked onto PATH, else by its path (a build
/// being tried out, whose `rules report` the installed one may not have).
fn command_name() -> String {
    let Ok(exe) = std::env::current_exe() else { return "nebula-remote".into() };
    let exe = PathBuf::from(exe.to_string_lossy().trim_end_matches(" (deleted)"));
    let installed = installed_binary().and_then(|p| p.canonicalize().ok());
    if installed.is_some_and(|i| i == exe) {
        "nebula-remote".into()
    } else {
        exe.display().to_string()
    }
}

/// `~/.local/bin/nebula-remote`, where `make install-service` links the
/// binary, if it's there.
pub fn installed_binary() -> Option<PathBuf> {
    let path = nebula_core::env::home_dir()?.join(".local/bin/nebula-remote");
    path.exists().then_some(path)
}

// -- the report --

/// `nebula-remote rules report`: what the agent found, one line per rule,
/// from the arguments or stdin. Refused unless it answers every rule.
pub async fn report_cli(session_id: &str, lines: &[String]) -> Result<()> {
    let text = if lines.is_empty() {
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text).context("reading the report from stdin")?;
        text
    } else {
        lines.join("\n")
    };
    let mut session = match load_session(session_id) {
        Some(s) => s,
        None => {
            // Reported before the hooks saw this session: find it from here.
            let cwd = std::env::current_dir()?;
            let place = locate(&cwd).await.context("this folder's project has no rules")?;
            Session { project: place.project, top: place.top, ..Session::default() }
        }
    };
    let rules = super::load(&session.project)?;
    let on = super::active_in(&super::dir(), &rules);
    let active: Vec<&Rule> = on.iter().collect();
    if active.is_empty() {
        println!("This project has no rules on now: there's nothing to report.");
        return Ok(());
    }
    let results = match parse(&text, &active) {
        Ok(results) => results,
        Err(problems) => {
            eprintln!("Not recorded:\n");
            for p in &problems {
                eprintln!("- {p}");
            }
            eprintln!("\nAnswer every rule, one line each:\n\n{}\n\nThe rules:\n\n{}", template(&active, session_id, &command_name()), rule_lines(&active));
            std::process::exit(1);
        }
    };
    let code = fingerprint(&session.top).await.context("reading the worktree's code")?;
    let count = |v: Verdict| results.iter().filter(|c| c.verdict == v).count();
    let (met, na) = (count(Verdict::Pass), count(Verdict::Na));
    let failing: Vec<String> = results.iter().filter(|c| c.verdict == Verdict::Fail).map(|c| c.id.clone()).collect();
    session.report = Some(Report { at: now_ms(), code, results });
    save_session(session_id, &session)?;

    let mut summary = vec![format!("{met} met")];
    if !failing.is_empty() {
        summary.push(format!("{} not met", failing.len()));
    }
    if na > 0 {
        summary.push(format!("{na} not applicable"));
    }
    println!("Recorded against the code as it is now: {}.", summary.join(", "));
    if !failing.is_empty() {
        println!(
            "{} {} not met: tell the user in your reply why, and what it would take.",
            failing.join(", "),
            if failing.len() == 1 { "is" } else { "are" }
        );
    }
    println!("If you change code again this turn, you'll be asked to check again.");
    Ok(())
}

/// A report's lines: `r1 pass: what was found`. A line that doesn't start
/// with a rule's id carries on the one before.
fn parse(text: &str, active: &[&Rule]) -> std::result::Result<Vec<Checked>, Vec<String>> {
    let mut found: Vec<(String, std::result::Result<Verdict, String>, String)> = Vec::new();
    let mut problems = Vec::new();
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches(['-', '*', '•']).trim();
        if line.is_empty() {
            continue;
        }
        match split_line(line) {
            Some((id, verdict, note)) => found.push((id, verdict, note)),
            None => match found.last_mut() {
                Some((_, _, note)) => {
                    note.push('\n');
                    note.push_str(line);
                }
                None => problems.push(format!("“{}” doesn't start with a rule's id (like r1)", clip(line))),
            },
        }
    }
    let mut results = Vec::new();
    for rule in active {
        let answers: Vec<_> = found.iter().filter(|(id, ..)| *id == rule.id).collect();
        match answers.as_slice() {
            [] => problems.push(format!("{} isn't answered", rule.id)),
            [(id, verdict, note)] => match verdict {
                Err(word) => problems.push(format!("{id}: “{word}” isn't pass, fail or na")),
                Ok(_) if note.trim().is_empty() => problems.push(format!("{id} gives a verdict but not what you found")),
                Ok(verdict) => results.push(Checked { id: id.clone(), rule: rule.text.clone(), verdict: *verdict, note: note.trim().to_string() }),
            },
            _ => problems.push(format!("{} is answered more than once", rule.id)),
        }
    }
    for (id, ..) in &found {
        if !active.iter().any(|r| &r.id == id) {
            problems.push(format!("{id} isn't one of this project's rules"));
        }
    }
    problems.dedup();
    if problems.is_empty() {
        Ok(results)
    } else {
        Err(problems)
    }
}

/// `r1 pass: note`, `r1: na - note`, `R2 not met — note` → (id, verdict, note).
/// A shared rule's id is `sr1`. None when the line doesn't start with a rule's id.
fn split_line(line: &str) -> Option<(String, std::result::Result<Verdict, String>, String)> {
    let (kind, digits) = match line.get(..2) {
        Some(sr) if sr.eq_ignore_ascii_case("sr") => ("sr", &line[2..]),
        _ => ("r", line.strip_prefix(['r', 'R'])?),
    };
    let len = digits.chars().take_while(char::is_ascii_digit).count();
    if len == 0 {
        return None;
    }
    let id = format!("{kind}{}", &digits[..len]);
    let rest = digits[len..].trim_start_matches(['.', ':', ')', ']']).trim();
    if !digits[len..].is_empty() && !digits[len..].starts_with(['.', ':', ')', ']', ' ', '\t']) {
        return None; // "r2d2", not a rule
    }
    // The verdict ends at the first separator; with none, at the first space.
    let separator = [":", "—", "–", " - "].into_iter().filter_map(|s| rest.find(s).map(|at| (at, s.len()))).min();
    let (word, note) = match separator {
        Some((at, len)) => (rest[..at].trim(), rest[at + len..].trim()),
        None => match rest.split_once(char::is_whitespace) {
            Some((word, note)) => (word, note.trim()),
            None => (rest, ""),
        },
    };
    let verdict = match word.to_lowercase().trim_matches(['*', '`', '"', '\'']) {
        "pass" | "passed" | "passes" | "met" | "ok" | "yes" | "✓" | "✅" => Ok(Verdict::Pass),
        "fail" | "failed" | "fails" | "not met" | "not-met" | "unmet" | "no" | "✗" | "❌" => Ok(Verdict::Fail),
        "na" | "n/a" | "n.a." | "not applicable" | "doesn't apply" | "skip" => Ok(Verdict::Na),
        other => Err(other.to_string()),
    };
    Some((id, verdict, note.to_string()))
}

fn clip(text: &str) -> String {
    let mut out: String = text.chars().take(60).collect();
    if out.len() < text.len() {
        out.push('…');
    }
    out
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// `nebula-remote rules show`: the rules for the project this runs in.
pub async fn show_cli(json: bool) -> Result<()> {
    let cwd = std::env::current_dir()?;
    let place = locate(&cwd).await;
    if json {
        let rules = place.as_ref().map(|p| &p.rules.rules);
        let shared = place.as_ref().map(|p| super::shared::used_by(&p.rules));
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "project": place.as_ref().map(|p| &p.project), "rules": rules, "shared": shared }))?);
        return Ok(());
    }
    match place {
        None => println!("No rules here: none of nebula-remote's projects with rules holds this folder."),
        Some(place) => {
            let show = |rule: &Rule| {
                let off = if rule.enabled { "" } else { " (off)" };
                println!("{}{off}. {}", rule.id, one_line(&rule.text));
            };
            place.rules.rules.iter().for_each(show);
            for set in super::shared::used_by(&place.rules) {
                println!("\nShared: {}", set.name);
                set.rules.iter().for_each(show);
            }
        }
    }
    Ok(())
}

// -- where a session is --

struct Place {
    project: String,
    rules: Rules,
    /// The ones that are on, shared ones too.
    active: Vec<Rule>,
    /// The worktree's top folder.
    top: PathBuf,
}

/// The project whose checkout (or one of its worktrees) holds `cwd`, when
/// it has a rule on. Cheap when no project has rules: no git then.
async fn locate(cwd: &Path) -> Option<Place> {
    if !super::any() {
        return None;
    }
    locate_in(&super::dir(), cwd).await
}

/// Each project's rules are its own: a session gets the rules of the one
/// project its checkout belongs to, matched by exact path, or none.
async fn locate_in(dir: &Path, cwd: &Path) -> Option<Place> {
    let out = git(cwd, &["rev-parse", "--path-format=absolute", "--show-toplevel", "--git-common-dir"], None).await.ok()?;
    let mut lines = out.lines();
    let top = PathBuf::from(lines.next()?);
    let common = PathBuf::from(lines.next()?);
    // A worktree's common dir is the main checkout's `.git`.
    let repo = if common.file_name().is_some_and(|n| n == ".git") { common.parent()?.to_path_buf() } else { top.clone() };
    let same = |a: &Path, b: &Path| a == b || a.canonicalize().ok().is_some_and(|a| b.canonicalize().is_ok_and(|b| a == b));
    // A checkout that is a project of its own goes by its own rules (or
    // none), even when git shares it with another project's repo. Only a
    // plain worktree goes by the repo it was cut from.
    let projects = super::listed_in(dir);
    let (project, rules) = projects
        .iter()
        .find(|(_, r)| same(&r.root, &top))
        .or_else(|| projects.iter().find(|(_, r)| same(&r.root, &repo)))
        .cloned()?;
    let active = super::active_in(dir, &rules);
    if active.is_empty() {
        return None;
    }
    Some(Place { project, rules, active, top })
}

/// The worktree's content as a git tree id: its working files, untracked
/// ones included and ignored ones not, staged into a copy of its index.
/// The real index and HEAD are never touched.
pub(crate) async fn fingerprint(top: &Path) -> Result<String> {
    let index = git(top, &["rev-parse", "--path-format=absolute", "--git-path", "index"], None).await?;
    let mut bytes = [0u8; 6];
    rand::fill(&mut bytes);
    let scratch = std::env::temp_dir().join(format!("nebula-remote-rules-{}.index", hex::encode(bytes)));
    // A copy keeps git's stat cache: only files that changed are read.
    if let Err(e) = std::fs::copy(index.trim(), &scratch) {
        if e.kind() != std::io::ErrorKind::NotFound {
            tracing::debug!(error = %e, "couldn't copy the index; reading every file");
        }
    }
    let tree = async {
        git(top, &["add", "--all", "--", "."], Some(&scratch)).await?;
        git(top, &["write-tree"], Some(&scratch)).await
    }
    .await;
    let _ = std::fs::remove_file(&scratch);
    let _ = std::fs::remove_file(scratch.with_extension("index.lock"));
    let tree = tree?.trim().to_string();
    if tree.is_empty() {
        bail!("git wrote no tree");
    }
    Ok(tree)
}

async fn git(dir: &Path, args: &[&str], index: Option<&Path>) -> Result<String> {
    let mut command = tokio::process::Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let out = tokio::time::timeout(GIT_TIMEOUT, command.output()).await.context("git took too long")?.context("running git")?;
    if !out.status.success() {
        bail!("git {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

// -- state --

fn sessions_dir() -> PathBuf {
    data_dir().join("rule-checks")
}

fn session_path(id: &str) -> Option<PathBuf> {
    let ok = !id.is_empty() && id.len() <= 100 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ok.then(|| sessions_dir().join(format!("{id}.json")))
}

/// What a Claude session has done about the rules, by its session id.
pub fn load_session(id: &str) -> Option<Session> {
    let bytes = std::fs::read(session_path(id)?).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn save_session(id: &str, session: &Session) -> Result<()> {
    let path = session_path(id).context("that isn't a Claude session id")?;
    write_private(&path, &serde_json::to_vec(session)?)
}

/// Removes the state of sessions untouched for weeks.
pub fn prune() {
    let Ok(entries) = std::fs::read_dir(sessions_dir()) else { return };
    for entry in entries.flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > KEEP_FOR);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The rules part of a session's outcome card.
#[derive(Debug, Clone, Serialize)]
pub struct Card {
    /// "checked": a report covers the code as the session left it.
    /// "unchecked": it stopped without one though it changed code; the
    /// results, if any, are from an earlier report.
    pub state: &'static str,
    pub results: Vec<Checked>,
    pub reported_at: Option<i64>,
}

/// What the session's last turn did about the rules, for its card. None
/// when there's nothing to show: no rules, or no code changed yet.
pub fn card(session_id: &str) -> Option<Card> {
    let session = load_session(session_id)?;
    let unchecked = session.ended.is_some_and(|e| e.how == How::Unchecked);
    let report = session.report;
    if !unchecked && report.is_none() {
        return None;
    }
    Some(Card {
        state: if unchecked { "unchecked" } else { "checked" },
        reported_at: report.as_ref().map(|r| r.at),
        results: report.map(|r| r.results).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str, text: &str) -> Rule {
        Rule { id: id.into(), text: text.into(), enabled: true, created_at: 0, updated_at: 0, switched_at: 0, uid: String::new() }
    }

    fn checked(id: &str, text: &str) -> Checked {
        Checked { id: id.into(), rule: text.into(), verdict: Verdict::Pass, note: "yes".into() }
    }

    fn session(turn_code: &str, report: Option<(&str, i64, Vec<Checked>)>) -> Session {
        Session {
            turn: Some(Mark { at: 100, code: turn_code.into() }),
            report: report.map(|(code, at, results)| Report { at, code: code.into(), results }),
            ..Session::default()
        }
    }

    #[test]
    fn a_turn_that_changed_nothing_ends() {
        let rules = [rule("r1", "scale")];
        let active: Vec<&Rule> = rules.iter().collect();
        assert_eq!(decide(&session("a", None), &active, "a"), Decision::Allow(Some(How::Unchanged)));
    }

    #[test]
    fn a_turn_that_changed_code_needs_a_report_on_that_code() {
        let rules = [rule("r1", "scale")];
        let active: Vec<&Rule> = rules.iter().collect();
        assert_eq!(decide(&session("a", None), &active, "b"), Decision::Refuse(Why::NoReport));
        let reported = session("a", Some(("b", 200, vec![checked("r1", "scale")])));
        assert_eq!(decide(&reported, &active, "b"), Decision::Allow(Some(How::Checked)));
        // Edited again after reporting.
        assert_eq!(decide(&reported, &active, "c"), Decision::Refuse(Why::Stale));
        // A report from an earlier turn on other code doesn't count.
        let earlier = session("a", Some(("z", 50, vec![checked("r1", "scale")])));
        assert_eq!(decide(&earlier, &active, "b"), Decision::Refuse(Why::NoReport));
    }

    #[test]
    fn a_report_must_answer_every_rule_as_it_reads_now() {
        let rules = [rule("r1", "scale"), rule("r2", "no new deps")];
        let active: Vec<&Rule> = rules.iter().collect();
        let partial = session("a", Some(("b", 200, vec![checked("r1", "scale")])));
        assert_eq!(decide(&partial, &active, "b"), Decision::Refuse(Why::Missing(vec!["r2".into()])));
        let reworded = session("a", Some(("b", 200, vec![checked("r1", "scale up"), checked("r2", "no new deps")])));
        assert_eq!(decide(&reworded, &active, "b"), Decision::Refuse(Why::Missing(vec!["r1".into()])));
    }

    #[test]
    fn without_a_turn_or_rules_nothing_is_held() {
        let rules = [rule("r1", "scale")];
        let active: Vec<&Rule> = rules.iter().collect();
        assert_eq!(decide(&Session::default(), &active, "b"), Decision::Allow(None));
        assert_eq!(decide(&session("a", None), &[], "b"), Decision::Allow(None));
    }

    #[test]
    fn reads_report_lines_in_their_usual_shapes() {
        let rules = [rule("r1", "scale"), rule("r2", "deps"), rule("r3", "docs"), rule("r10", "tests")];
        let active: Vec<&Rule> = rules.iter().collect();
        let text = "- r1 pass: list endpoint paginates (api.rs:120)\n  and the query has an index\n\
                    R2: not met — adds serde_yaml; the user should decide\n\
                    r3. na - no public API changed\n\
                    r10 ✅ tests in rules.rs\n";
        let results = parse(text, &active).unwrap();
        let got: Vec<(&str, Verdict, &str)> = results.iter().map(|c| (c.id.as_str(), c.verdict, c.note.as_str())).collect();
        assert_eq!(
            got,
            [
                ("r1", Verdict::Pass, "list endpoint paginates (api.rs:120)\nand the query has an index"),
                ("r2", Verdict::Fail, "adds serde_yaml; the user should decide"),
                ("r3", Verdict::Na, "no public API changed"),
                ("r10", Verdict::Pass, "tests in rules.rs"),
            ]
        );
        assert_eq!(results[0].rule, "scale");
    }

    #[test]
    fn shared_rules_are_answered_by_their_own_ids() {
        let rules = [rule("r1", "own"), rule("sr1", "shared")];
        let active: Vec<&Rule> = rules.iter().collect();
        let results = parse("r1 pass: uploads go to\nS3 through the queue\nSR1: fail - no time", &active).unwrap();
        assert_eq!(results[0].note, "uploads go to\nS3 through the queue");
        assert_eq!((results[1].id.as_str(), results[1].verdict), ("sr1", Verdict::Fail));
        assert_eq!(parse("r1 pass: ok", &active).unwrap_err(), ["sr1 isn't answered"]);
        assert!(parse("é", &active).is_err());
    }

    #[test]
    fn an_incomplete_or_muddled_report_is_refused() {
        let rules = [rule("r1", "scale"), rule("r2", "deps")];
        let active: Vec<&Rule> = rules.iter().collect();
        let problems = parse("r1 maybe: hm\nr1 pass: twice\nr7 pass: what\nr2 pass", &active).unwrap_err();
        assert!(problems.iter().any(|p| p.contains("r1 is answered more than once")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("r7 isn't one")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("r2 gives a verdict but not what you found")), "{problems:?}");
        let problems = parse("r1 perhaps: hm\nr2 na: n/a", &active).unwrap_err();
        assert_eq!(problems, ["r1: “perhaps” isn't pass, fail or na"]);
        let problems = parse("all good\nr1 pass: ok", &active).unwrap_err();
        assert!(problems.iter().any(|p| p.contains("doesn't start with a rule's id")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("r2 isn't answered")), "{problems:?}");
    }

    #[test]
    fn the_refusal_lists_every_rule_and_the_command() {
        let rules = [rule("r1", "Account for\nthousands of users."), rule("r2", "No new deps.")];
        let active: Vec<&Rule> = rules.iter().collect();
        let text = refusal(&Why::NoReport, &active, "abc-123", "nebula-remote");
        assert!(text.contains("nebula-remote rules report --session abc-123 <<'EOF'\nr1 <pass|fail|na>: <what you found>\nr2 <pass|fail|na>: <what you found>\nEOF"));
        assert!(text.contains("r1. Account for thousands of users."));
        assert!(text.contains("r2. No new deps."));
    }

    fn sh(dir: &Path, script: &str) {
        let ok = std::process::Command::new("sh").arg("-c").arg(script).current_dir(dir).status().unwrap().success();
        assert!(ok, "{script}");
    }

    #[tokio::test]
    async fn each_project_gets_its_own_rules_and_no_other() {
        let base = super::super::tests::temp("rules-projects");
        let data = base.join("rules");
        let (a, b, solo) = (base.join("api"), base.join("web"), base.join("scratch"));
        for repo in [&a, &b, &solo] {
            std::fs::create_dir_all(repo).unwrap();
            sh(repo, "git init -q && git config user.email t@t && git config user.name t && echo x > f && git add -A && git commit -qm x");
        }
        // A worktree of api, a repo nested inside api, and a project that is a
        // worktree of api but a project of its own.
        sh(&a, &format!("git worktree add -q {} -b feature", base.join("api-feature").display()));
        sh(&a, &format!("git worktree add -q {} -b other", base.join("api-as-project").display()));
        sh(&a, "mkdir -p vendor/lib && cd vendor/lib && git init -q");
        super::super::add_in(&data, "pApi", &a, "Account for thousands of users.").unwrap();
        super::super::add_in(&data, "pWeb", &b, "Every page works on a phone.").unwrap();
        super::super::add_in(&data, "pOwn", &base.join("api-as-project"), "Its own rule.").unwrap();

        let rules_at = |dir: PathBuf| {
            let data = data.clone();
            async move { locate_in(&data, &dir).await.map(|p| (p.project, p.active.iter().map(|r| r.text.clone()).collect::<Vec<_>>())) }
        };
        assert_eq!(rules_at(a.clone()).await, Some(("pApi".into(), vec!["Account for thousands of users.".into()])));
        assert_eq!(rules_at(a.join("vendor")).await.unwrap().0, "pApi", "a folder inside the project");
        assert_eq!(rules_at(base.join("api-feature")).await.unwrap().0, "pApi", "a worktree of the project");
        assert_eq!(rules_at(b.clone()).await, Some(("pWeb".into(), vec!["Every page works on a phone.".into()])));
        assert_eq!(rules_at(base.join("api-as-project")).await.unwrap().0, "pOwn", "a project of its own, though git shares api's repo");
        assert_eq!(rules_at(a.join("vendor/lib")).await, None, "a repo nested inside a project isn't that project");
        assert_eq!(rules_at(solo.clone()).await, None, "a repo that isn't a project with rules");

        // A project whose rules are all off gets none, not another's.
        super::super::edit_in(&data, "pOwn", &base.join("api-as-project"), "r1", super::super::Edit { enabled: Some(false), ..Default::default() }).unwrap();
        assert_eq!(rules_at(base.join("api-as-project")).await, None);

        // A project with only a shared rule is held to it, worktrees too.
        let set = super::super::shared::Set { id: "s1".into(), name: "Web".into(), named_at: 0, rules: vec![rule("sr1", "Shared.")] };
        super::super::write_private(&data.join("shared/sets.json"), &serde_json::to_vec(&serde_json::json!({ "sets": [set] })).unwrap()).unwrap();
        super::super::modify_in(&data, "pSolo", &solo, |r| Ok(r.sets.push("s1".into()))).unwrap();
        assert_eq!(rules_at(solo.clone()).await, Some(("pSolo".into(), vec!["Shared.".into()])));
        assert_eq!(rules_at(b.clone()).await.unwrap().1, ["Every page works on a phone."], "and no other project is");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[tokio::test]
    async fn the_fingerprint_follows_content_not_commits() {
        let dir = super::super::tests::temp("rules-git");
        sh(&dir, "git init -q && git config user.email t@t && git config user.name t && echo 'target/' > .gitignore && echo one > a.txt && git add -A && git commit -qm one");
        let clean = fingerprint(&dir).await.unwrap();
        assert_eq!(fingerprint(&dir).await.unwrap(), clean, "reading it changes nothing");

        sh(&dir, "echo two > a.txt");
        let edited = fingerprint(&dir).await.unwrap();
        assert_ne!(edited, clean);
        sh(&dir, "git commit -qam two");
        assert_eq!(fingerprint(&dir).await.unwrap(), edited, "a commit isn't a change of code");

        sh(&dir, "echo new > b.txt");
        let untracked = fingerprint(&dir).await.unwrap();
        assert_ne!(untracked, edited, "a new file is");
        sh(&dir, "mkdir -p target && echo built > target/out");
        assert_eq!(fingerprint(&dir).await.unwrap(), untracked, "an ignored file isn't");

        // The real index wasn't touched: b.txt is still untracked.
        let status = std::process::Command::new("git").args(["status", "--porcelain"]).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&status.stdout), "?? b.txt\n");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
