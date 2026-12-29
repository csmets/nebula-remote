//! Linked machines' notifications, sent to the phones paired with this one.
//!
//! A machine's stream lists the notifications it has sent that still stand:
//! a session still waiting, a finish still unread. Its own rules came first
//! (a muted project, your being at that PC), so what it lists is what a phone
//! paired with it would have got. The ones not sent from here yet are, unless
//! you're at this PC: then they wait, and whatever you deal with meanwhile
//! drops off the list and is never sent.
//!
//! Off for a link until it's turned on in Settings: a phone paired with both
//! machines would get everything twice.

use crate::auth::Auth;
use crate::config::{data_dir, write_private};
use crate::hub::Hub;
use crate::notify::{Notifier, Payload};
use crate::peers::Peers;
use crate::presence::Desk;
use crate::screen::typable_line;
use crate::transcript::clip;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// How often what waits for you to leave this PC is looked at again.
const CHECK: Duration = Duration::from_secs(10);
/// The most sent for one machine in [`BURST_OVER`]: the rest wait. Far more
/// than sessions make, and a machine gone wrong can't bury the phone.
const BURST: usize = 20;
const BURST_OVER: Duration = Duration::from_secs(60);
/// The other machine's words, clipped: a push holds 4 KB.
const MAX_TITLE: usize = 120;
const MAX_BODY: usize = 400;

/// A notification that still stands, as its machine lists it. The session is
/// all that says where a tap goes: the page's address is made here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub agent: String,
    /// When it was sent, by that machine's clock: another one for the same
    /// session has another time.
    pub at: i64,
    /// The session needs you; else it finished.
    pub waiting: bool,
    pub title: String,
    pub body: String,
}

/// What's been sent for each link that's turned on: each session's last
/// notice, by its time. Kept on disk, so a restart sends nothing twice.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
struct Sent(HashMap<String, HashMap<String, i64>>);

impl Sent {
    fn path() -> PathBuf {
        data_dir().join("relayed.json")
    }

    fn load() -> Self {
        std::fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save(&self) {
        let saved = serde_json::to_vec(self).map_err(anyhow::Error::from).and_then(|b| write_private(&Self::path(), &b));
        if let Err(e) = saved {
            tracing::warn!(error = %e, "couldn't keep which notifications were sent on");
        }
    }

    /// Takes a link's list: forgets sessions that are off it, and answers
    /// what hasn't been sent, oldest first. A link's first list since it was
    /// turned on is old news: noted as sent.
    fn due(&mut self, link: &str, standing: Vec<Notice>) -> Vec<Notice> {
        let Some(sent) = self.0.get_mut(link) else {
            self.0.insert(link.to_string(), standing.into_iter().map(|n| (n.agent, n.at)).collect());
            return Vec::new();
        };
        let listed: HashSet<&str> = standing.iter().map(|n| n.agent.as_str()).collect();
        sent.retain(|agent, _| listed.contains(agent.as_str()));
        let mut due: Vec<Notice> = standing.into_iter().filter(|n| sent.get(&n.agent) != Some(&n.at)).collect();
        due.sort_by_key(|n| n.at);
        due
    }

    fn mark(&mut self, link: &str, notice: &Notice) {
        self.0.entry(link.to_string()).or_default().insert(notice.agent.clone(), notice.at);
    }
}

/// When each machine's last few things went out, to keep to so many over
/// some time.
pub(crate) struct Bursts {
    most: usize,
    over: Duration,
    times: HashMap<String, VecDeque<Instant>>,
}

impl Bursts {
    pub(crate) fn new(most: usize, over: Duration) -> Self {
        Self { most, over, times: HashMap::new() }
    }

    pub(crate) fn allow(&mut self, link: &str, now: Instant) -> bool {
        let times = self.times.entry(link.to_string()).or_default();
        while times.front().is_some_and(|t| now.duration_since(*t) >= self.over) {
            times.pop_front();
        }
        let room = times.len() < self.most;
        if room {
            times.push_back(now);
        }
        room
    }
}

/// One line of the other machine's words: no control characters, nor the ones
/// that turn text around, which could disguise whose notification it is.
fn plain(line: &str) -> String {
    typable_line(line)
        .replace(['\u{061c}', '\u{200e}', '\u{200f}'], "")
        .replace(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'), "")
}

/// What the phone shows. The words are the other machine's, plain text; the
/// address isn't.
fn payload(machine: &str, notice: &Notice) -> Payload {
    Payload {
        title: format!("{} on {}", clip(&plain(&notice.title), MAX_TITLE), clip(&plain(machine), 40)),
        body: clip(&notice.body.lines().map(plain).collect::<Vec<_>>().join("\n"), MAX_BODY),
        url: format!("/s/{}", notice.agent),
        tag: notice.agent.clone(),
        urgent: notice.waiting,
    }
}

/// Sends linked machines' notifications on, as their lists change.
pub async fn run(hub: Arc<Hub>, peers: Arc<Peers>, notifier: Arc<Notifier>, auth: Arc<Auth>) {
    let mut sent = Sent::load();
    let mut bursts = Bursts::new(BURST, BURST_OVER);
    let mut changes = peers.changes();
    loop {
        let relayed = peers.relayed();
        let before = sent.clone();
        // Turned off or unlinked: turned on again, it starts afresh.
        sent.0.retain(|link, _| relayed.iter().any(|r| &r.link == link));
        let mut due = Vec::new();
        for r in relayed {
            // Unreachable: its list is what it was, so it's left alone.
            let Some(notices) = r.notices else { continue };
            for notice in sent.due(&r.link, notices) {
                // A tap would open this machine's session, not theirs.
                if !hub.owns(&notice.agent) {
                    due.push((r.link.clone(), r.name.clone(), notice));
                }
            }
        }
        let prefs = hub.prefs();
        let wait = !due.is_empty() && prefs.quiet_at_desk && hub.desk().await == Desk::Here;
        let mut sending = Vec::new();
        if !wait {
            for (link, name, notice) in due {
                if bursts.allow(&link, Instant::now()) {
                    sent.mark(&link, &notice);
                    sending.push(payload(&name, &notice));
                }
            }
        }
        // Kept before anything is sent: once too few beats twice.
        if sent != before {
            sent.save();
        }
        for payload in sending {
            tracing::info!(agent = %payload.tag, waiting = payload.urgent, "sending on a linked machine's notification");
            let paired: Vec<String> = auth.devices().into_iter().map(|d| d.id).collect();
            notifier.send(&payload, &paired, None).await;
        }
        if wait {
            // Not at every change meanwhile: asking whether you're there
            // runs a command.
            tokio::time::sleep(CHECK).await;
            continue;
        }
        tokio::select! {
            changed = changes.changed() => if changed.is_err() { return },
            _ = tokio::time::sleep(CHECK) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(agent: &str, at: i64) -> Notice {
        Notice { agent: agent.into(), at, waiting: false, title: "fix · api".into(), body: "Done".into() }
    }

    fn ids(due: &[Notice]) -> Vec<(&str, i64)> {
        due.iter().map(|n| (n.agent.as_str(), n.at)).collect()
    }

    #[test]
    fn sends_each_notice_once() {
        let mut sent = Sent::default();
        // Turned on: what already stood isn't news.
        assert!(sent.due("m1", vec![notice("A", 5)]).is_empty());
        assert!(sent.due("m1", vec![notice("A", 5)]).is_empty());
        // News, oldest first, and again until it's marked: it may be waiting
        // for you to leave the PC.
        for _ in 0..2 {
            let due = sent.due("m1", vec![notice("A", 9), notice("B", 7)]);
            assert_eq!(ids(&due), [("B", 7), ("A", 9)]);
        }
        sent.mark("m1", &notice("A", 9));
        assert_eq!(ids(&sent.due("m1", vec![notice("A", 9), notice("B", 7)])), [("B", 7)]);
        // Dealt with before it was sent: never sent.
        assert!(sent.due("m1", vec![notice("A", 9)]).is_empty());
        // The same session again, by a clock that was set back.
        assert_eq!(ids(&sent.due("m1", vec![notice("A", 3)])), [("A", 3)]);
        // Another machine's lists are its own.
        assert!(sent.due("m2", vec![notice("A", 1)]).is_empty());
        assert_eq!(ids(&sent.due("m2", vec![notice("A", 2)])), [("A", 2)]);
    }

    #[test]
    fn a_restart_sends_nothing_twice() {
        let mut sent = Sent::default();
        sent.due("m1", vec![]);
        sent.mark("m1", &notice("A", 9));
        let mut again: Sent = serde_json::from_slice(&serde_json::to_vec(&sent).unwrap()).unwrap();
        assert_eq!(ids(&again.due("m1", vec![notice("A", 9), notice("B", 10)])), [("B", 10)]);
    }

    #[test]
    fn a_machine_cant_bury_the_phone() {
        let mut bursts = Bursts::new(BURST, BURST_OVER);
        let now = Instant::now();
        assert!((0..BURST).all(|_| bursts.allow("m1", now)));
        assert!(!bursts.allow("m1", now));
        assert!(bursts.allow("m2", now));
        assert!(bursts.allow("m1", now + BURST_OVER));
    }

    #[test]
    fn the_words_are_theirs_and_the_address_isnt() {
        let mut n = notice("01ABC", 1);
        n.waiting = true;
        n.title = format!("a\x1b[31m\nb\u{202e}{}", "x".repeat(500));
        n.body = format!("Asks — ok?\nsecond\x07 line{}", "é".repeat(2000));
        let p = payload("Mac\nBook", &n);
        assert!(p.title.starts_with("a[31m bxx") && p.title.ends_with("… on Mac Book"), "{}", p.title);
        assert!(p.body.starts_with("Asks — ok?\nsecond lineé"), "{}", p.body);
        assert_eq!((p.url.as_str(), p.tag.as_str(), p.urgent), ("/s/01ABC", "01ABC", true));
        assert!(serde_json::to_vec(&p).unwrap().len() < 3000);
    }
}
