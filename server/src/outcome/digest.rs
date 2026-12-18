//! Outcome cards as words for a notification: one line per finished session
//! ("PR #184 open, checks passing, 6 files +210 −14"), and one summary when
//! you're back at the PC after a while away, or first thing in the morning
//! ("6 finished, 3 PRs ready, 1 needs you"), in place of reading each.

use super::checks::{Kind, Verdict};
use crate::rules::hook::Verdict as Verdict_;
use super::{kind_word, now_ms, Outcome};
use crate::auth::Auth;
use crate::hub::Hub;
use crate::notify::{Notifier, Payload};
use crate::presence::Desk;
use nebula_core::{AgentRole, AgentStatus};
use std::sync::Arc;
use std::time::Duration;

/// How often the desk is looked at.
const POLL: Duration = Duration::from_secs(15);
/// Away for less than this (a coffee) isn't worth a summary.
const MIN_AWAY: Duration = Duration::from_secs(30 * 60);
/// How long the summary waits on the finished sessions' cards.
const CARDS_WAIT: Duration = Duration::from_secs(30);

/// The card on one line, for a notification.
pub fn facts(o: &Outcome) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(pr) = &o.pr {
        parts.push(match pr.state.as_str() {
            "draft" => format!("draft PR #{}", pr.number),
            state => format!("PR #{} {state}", pr.number),
        });
        if matches!(pr.state.as_str(), "open" | "draft") {
            let c = pr.checks;
            if c.failed > 0 {
                parts.push("checks failing".into());
            } else if c.pending > 0 {
                parts.push("checks running".into());
            } else if c.passed > 0 {
                parts.push("checks passing".into());
            }
            if pr.mergeable.as_deref() == Some("CONFLICTING") {
                parts.push("conflicts".into());
            }
            match pr.review.as_deref() {
                Some("APPROVED") => parts.push("approved".into()),
                Some("CHANGES_REQUESTED") => parts.push("changes requested".into()),
                _ => {}
            }
        }
    }
    if let Some(c) = &o.changed {
        if c.files > 0 {
            parts.push(format!("{} file{} +{} −{}", c.files, plural(c.files), c.added, c.removed));
        } else if o.pr.is_none() && c.commits == 0 {
            parts.push("no changes".into());
        }
        if c.uncommitted > 0 {
            parts.push(format!("{} uncommitted", c.uncommitted));
        }
        match c.unpushed {
            Some(n) if n > 0 => parts.push(format!("{n} unpushed")),
            None if c.commits > 0 && o.pr.is_none() => parts.push("not pushed".into()),
            _ => {}
        }
    }
    for kind in [Kind::Test, Kind::Build, Kind::Lint] {
        let runs: Vec<Verdict> = o.checks.iter().filter(|r| r.kind == kind).map(|r| r.verdict).collect();
        if runs.is_empty() {
            continue;
        }
        let mark = if runs.contains(&Verdict::Failed) {
            "✗"
        } else if runs.contains(&Verdict::Running) {
            "…"
        } else {
            "✓"
        };
        parts.push(format!("{} {mark}", kind_word(kind)));
    }
    if let Some(rules) = &o.rules {
        let failing = rules.results.iter().filter(|c| c.verdict == Verdict_::Fail).count();
        parts.push(match (rules.state, failing) {
            ("unchecked", _) => "rules not checked".into(),
            (_, 0) => "rules ✓".into(),
            (_, n) => format!("{n} rule{} not met", plural(n as u32)),
        });
    }
    parts.join(", ")
}

/// A finish notification's body: the question it ends on, or "Done" with
/// the card's facts and what it said. None: nothing beyond what it said.
pub fn finish_body(o: &Outcome) -> Option<String> {
    let line = |lead: &str, first: &str, second: Option<&str>| match second.filter(|s| !s.is_empty()) {
        Some(second) => format!("{lead} — {first}\n{second}"),
        None => format!("{lead} — {first}"),
    };
    match (&o.asks, o.digest.is_empty()) {
        (Some(question), _) => Some(line("Asks", question, Some(&o.digest))),
        (None, true) => None,
        (None, false) => Some(line("Done", &o.digest, o.said.as_deref())),
    }
}

/// What happened while you were away, in a few words.
#[derive(Debug, Default, PartialEq)]
pub struct Away {
    pub finished: u32,
    pub prs_ready: u32,
    /// Waiting on you now, or finished on a question.
    pub need_you: u32,
}

impl Away {
    pub fn summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.finished > 0 {
            parts.push(format!("{} finished", self.finished));
        }
        if self.prs_ready > 0 {
            parts.push(format!("{} PR{} ready", self.prs_ready, plural(self.prs_ready)));
        }
        if self.need_you > 0 {
            parts.push(format!("{} need{} you", self.need_you, if self.need_you == 1 { "s" } else { "" }));
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

/// When you come back to the PC after a while away (the desk tracking that
/// holds notifications), one notification sums up what happened meanwhile.
pub async fn watch(hub: Arc<Hub>, notifier: Arc<Notifier>, auth: Arc<Auth>) {
    let mut absence = Absence::default();
    loop {
        tokio::time::sleep(POLL).await;
        let desk = hub.desk().await;
        if let Some(since) = absence.step(desk, now_ms(), hub.prefs().away_after()) {
            let away_for = now_ms() - since;
            let away = tally(&hub, since).await;
            let Some(body) = away.summary() else { continue };
            tracing::info!(?away, minutes = away_for / 60_000, "back at the PC; sending what happened meanwhile");
            let payload = Payload {
                title: format!("While you were away ({})", span(away_for)),
                body,
                url: if away.finished > 0 { "/triage".into() } else { "/".into() },
                tag: "away".into(),
                urgent: false,
            };
            let paired: Vec<String> = auth.devices().into_iter().map(|d| d.id).collect();
            notifier.send(&payload, &paired, None).await;
        }
    }
}

/// Walking away and coming back, as the desk is polled.
#[derive(Default)]
struct Absence {
    since: Option<i64>,
}

impl Absence {
    /// When you've just come back from long enough away, when you left.
    fn step(&mut self, desk: Desk, now: i64, away_after: Duration) -> Option<i64> {
        match desk {
            // Away counts from the last input, `away_after` before it was seen.
            Desk::Away => {
                self.since.get_or_insert(now - away_after.as_millis() as i64);
                None
            }
            Desk::Unknown => {
                self.since = None;
                None
            }
            Desk::Here => self.since.take().filter(|since| now - since >= MIN_AWAY.as_millis() as i64),
        }
    }
}

/// Counts what finished since `since` (still unread) and what waits on you,
/// leaving out muted projects and orchestrators.
async fn tally(hub: &Arc<Hub>, since: i64) -> Away {
    let muted = hub.prefs().muted_projects;
    let mut away = Away::default();
    let mut cards = tokio::task::JoinSet::new();
    for agent in hub.agents() {
        if agent.archived || agent.role == AgentRole::Orchestrator {
            continue;
        }
        let project = hub.worktree(&agent.worktree_id).map(|w| w.project_id.to_string());
        if project.is_some_and(|p| muted.contains(&p)) {
            continue;
        }
        match agent.status {
            AgentStatus::NeedsFeedback => away.need_you += 1,
            AgentStatus::Finished if agent.unseen && agent.status_changed_at >= since => {
                away.finished += 1;
                let hub = hub.clone();
                // The cache keeps this to the cards whose branch moved.
                cards.spawn(async move { super::read(&hub, &agent.id).await.ok() });
            }
            _ => {}
        }
    }
    let read = async {
        while let Some(card) = cards.join_next().await {
            let Ok(Some(outcome)) = card else { continue };
            if outcome.pr.as_ref().is_some_and(|pr| pr.ready()) {
                away.prs_ready += 1;
            }
            if outcome.asks.is_some() {
                away.need_you += 1;
            }
        }
    };
    if tokio::time::timeout(CARDS_WAIT, read).await.is_err() {
        tracing::info!("some cards took too long; summing up without them");
    }
    away
}

fn span(ms: i64) -> String {
    let minutes = ms / 60_000;
    if minutes < 90 {
        format!("{minutes}m")
    } else {
        format!("{}h", (minutes + 30) / 60)
    }
}

fn plural(n: u32) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn comes_back_once_after_long_enough() {
        use super::{Absence, Desk};
        let min = 60_000;
        let after = std::time::Duration::from_secs(5 * 60);
        let mut a = Absence::default();
        assert_eq!(a.step(Desk::Here, 0, after), None);
        // Left at minute 0, noticed at 5; back at 20: too short.
        assert_eq!(a.step(Desk::Away, 5 * min, after), None);
        assert_eq!(a.step(Desk::Here, 20 * min, after), None);
        // Left at 25, noticed at 30, still out at 60; back at 70.
        assert_eq!(a.step(Desk::Away, 30 * min, after), None);
        assert_eq!(a.step(Desk::Away, 60 * min, after), None);
        assert_eq!(a.step(Desk::Here, 70 * min, after), Some(25 * min));
        assert_eq!(a.step(Desk::Here, 71 * min, after), None);
        // Losing sight of the desk forgets the absence.
        assert_eq!(a.step(Desk::Away, 100 * min, after), None);
        assert_eq!(a.step(Desk::Unknown, 200 * min, after), None);
        assert_eq!(a.step(Desk::Here, 201 * min, after), None);
    }

    use super::*;
    use crate::outcome::checks::Run;
    use crate::outcome::git::{Checks, Diffstat, Pr};

    fn outcome() -> Outcome {
        Outcome {
            said: Some("Fixed the flaky test.".into()),
            asks: None,
            checks: vec![
                Run { label: "cargo test".into(), kind: Kind::Test, verdict: Verdict::Passed, command: String::new(), at: None, item: 0 },
                Run { label: "cargo build".into(), kind: Kind::Build, verdict: Verdict::Failed, command: String::new(), at: None, item: 0 },
            ],
            checks_earlier: false,
            rules: None,
            changed: Some(Diffstat {
                base: "origin/main".into(),
                files: 6,
                added: 210,
                removed: 14,
                commits: 2,
                uncommitted: 0,
                unpushed: Some(0),
            }),
            changed_error: None,
            pr: Some(Pr {
                number: 184,
                title: "Fix".into(),
                url: String::new(),
                state: "open".into(),
                base: "main".into(),
                review: None,
                checks: Checks { passed: 3, failed: 0, pending: 0 },
                mergeable: Some("MERGEABLE".into()),
            }),
            pr_error: None,
            digest: String::new(),
            read_at: 0,
        }
    }

    #[test]
    fn a_card_on_one_line() {
        let mut o = outcome();
        assert_eq!(facts(&o), "PR #184 open, checks passing, 6 files +210 −14, tests ✓, build ✗");
        o.pr = None;
        o.checks.clear();
        o.changed.as_mut().unwrap().unpushed = None;
        o.changed.as_mut().unwrap().uncommitted = 2;
        assert_eq!(facts(&o), "6 files +210 −14, 2 uncommitted, not pushed");
    }

    #[test]
    fn the_rules_report_on_one_line() {
        use crate::rules::hook::{Card, Checked};
        let check = |verdict| Checked { id: "r1".into(), rule: "scale".into(), verdict, note: "x".into() };
        let mut o = outcome();
        o.pr = None;
        o.checks.clear();
        o.rules = Some(Card { state: "checked", results: vec![check(Verdict_::Pass), check(Verdict_::Na)], reported_at: Some(1) });
        assert_eq!(facts(&o), "6 files +210 −14, rules ✓");
        o.rules = Some(Card { state: "checked", results: vec![check(Verdict_::Fail), check(Verdict_::Pass)], reported_at: Some(1) });
        assert_eq!(facts(&o), "6 files +210 −14, 1 rule not met");
        o.rules = Some(Card { state: "unchecked", results: vec![], reported_at: None });
        assert_eq!(facts(&o), "6 files +210 −14, rules not checked");
    }

    #[test]
    fn a_finish_says_what_it_asks_first() {
        let mut o = outcome();
        o.digest = "PR #184 open".into();
        assert_eq!(finish_body(&o).as_deref(), Some("Done — PR #184 open\nFixed the flaky test."));
        o.asks = Some("Want me to merge it?".into());
        assert_eq!(finish_body(&o).as_deref(), Some("Asks — Want me to merge it?\nPR #184 open"));
        o.asks = None;
        o.digest.clear();
        assert_eq!(finish_body(&o), None);
    }

    #[test]
    fn sums_up_time_away() {
        assert_eq!(Away { finished: 6, prs_ready: 3, need_you: 1 }.summary().as_deref(), Some("6 finished, 3 PRs ready, 1 needs you"));
        assert_eq!(Away { finished: 1, prs_ready: 1, need_you: 2 }.summary().as_deref(), Some("1 finished, 1 PR ready, 2 need you"));
        assert_eq!(Away::default().summary(), None);
        assert_eq!(span(45 * 60_000), "45m");
        assert_eq!(span(9 * 3_600_000 + 10 * 60_000), "9h");
    }
}
