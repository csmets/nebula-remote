//! Other machines running nebula-remote, linked to this one so one page
//! shows every machine's sessions. This server follows each linked
//! machine's live tree and folds it into its own, every item tagged with the
//! machine it's on. A request about one of them (by an id in its path, an id
//! in its body, or `?machine=`) is forwarded there, terminals included, and
//! that machine's own server answers it from its own disk and daemon.
//!
//! Linking pairs with the other machine exactly as a phone does (a code from
//! `nebula-remote pair` there), so it's one of that machine's `devices` and
//! can be revoked there. Its certificate authority is pinned when it's
//! linked: only certificates it signed are trusted for it afterwards.

use crate::auth::COOKIE;
use crate::config::{data_dir, now_ms, write_private};
use crate::relay::Notice;
use crate::workers::{ForLink, LedHere};
use anyhow::{anyhow, bail, Context, Result};
use axum::body::Body;
use axum::extract::Request;
use axum::http::{header, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use parking_lot::{Mutex, RwLock};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// A forwarded request carries this, so it's never forwarded again.
pub const FORWARDED: &str = "x-nebula-remote-forwarded";
const DEFAULT_PORT: u16 = 8443;
/// The lists of a tree whose items each belong to one machine.
const LISTS: [&str; 8] = ["projects", "worktrees", "agents", "terminals", "archived", "groups", "overlaps", "base_moved"];
/// The lists whose ids say which machine a request is for.
const OWNED: [&str; 6] = ["projects", "worktrees", "agents", "terminals", "archived", "groups"];
/// The body fields whose ids say which machine a request is for.
const BODY_IDS: [&str; 4] = ["project_id", "worktree_id", "agent_id", "task"];
/// Fields of a linked machine's items holding ids the page puts in request
/// paths, and lists of them. Each must be a plain id ([`plain_id`]).
const ID_FIELDS: [&str; 5] = ["id", "project_id", "worktree_id", "orchestrator", "orchestrator_project"];
const ID_LISTS: [&str; 2] = ["projects", "workers"];
/// How a linked machine's answer may be served from this origin, which
/// holds this machine's own device cookie: never as a page that runs.
const SAFE_TYPES: [&str; 10] = [
    "application/json",
    "text/event-stream",
    "text/plain",
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/avif",
    "image/bmp",
    "image/x-icon",
];
/// This machine's own policy for files it serves; a linked machine's
/// answers get it too, whatever they say.
const FORWARDED_CSP: &str = "sandbox; default-src 'none'; img-src data:; style-src 'unsafe-inline'";
/// A stream this quiet is dead: the server's keep-alive comes every 15 s.
const QUIET: Duration = Duration::from_secs(45);
/// Starting a worktree runs its hook first, which nebula gives 90 s.
const FORWARD_TIMEOUT: Duration = Duration::from_secs(180);
/// The most read of one answer to this server or its commands.
const MAX_ANSWER: usize = 16 * 1024 * 1024;
const MAX_BODY: usize = crate::files::MAX_FILE_BYTES + 64 * 1024;
/// Request headers a forwarded request keeps; the rest are this hop's.
const REQUEST_HEADERS: [HeaderName; 5] = [
    header::CONTENT_TYPE,
    header::ACCEPT,
    header::IF_MATCH,
    header::IF_NONE_MATCH,
    header::RANGE,
];
const WEBSOCKET_HEADERS: [HeaderName; 4] = [
    header::SEC_WEBSOCKET_KEY,
    header::SEC_WEBSOCKET_VERSION,
    header::SEC_WEBSOCKET_PROTOCOL,
    header::SEC_WEBSOCKET_EXTENSIONS,
];
/// Response headers that come back. Never its cookies.
const RESPONSE_HEADERS: [HeaderName; 5] = [
    header::CONTENT_DISPOSITION,
    header::CONTENT_RANGE,
    header::ETAG,
    header::LAST_MODIFIED,
    header::CACHE_CONTROL,
];

/// A linked machine, as kept in `peers.json` (private: it holds the token).
#[derive(Clone, Serialize, Deserialize)]
struct Link {
    /// Ours for it: what the tree's items are tagged with.
    id: String,
    name: String,
    /// `https://host:port`.
    url: String,
    /// What it knows this server by: a device token, as a phone's cookie.
    token: String,
    /// This server's device id there (`nebula-remote revoke` on it).
    device_id: String,
    /// Its own instance id, so the same machine isn't linked twice.
    instance: String,
    /// Its certificate authority (PEM), pinned when linked.
    ca: String,
    linked_at: i64,
    /// Its notifications are sent to this machine's phones ([`crate::relay`]).
    #[serde(default)]
    relay: bool,
    /// Shared rule sets are kept the same there and here ([`crate::rules::sync`]).
    #[serde(default)]
    rules: bool,
    /// What its projects are outlined in, `#rrggbb`. Given to it when it's
    /// linked ([`free_color`]); empty in a file from before there was one,
    /// until it's loaded.
    #[serde(default)]
    color: String,
}

/// The colors a machine is given, in turn: the ones a session's status (red,
/// amber, blue, green) isn't shown in come first.
const MACHINE_COLORS: [&str; 10] = ["purple", "teal", "pink", "lime", "indigo", "brown", "cyan", "orange", "violet", "yellow"];

/// A color none of these machines has; when they're all used, the least used.
fn free_color(links: &[Link]) -> String {
    MACHINE_COLORS
        .iter()
        .filter_map(|name| crate::colors::parse(name).ok())
        .min_by_key(|hex| links.iter().filter(|l| l.color == *hex).count())
        .unwrap_or_default()
}

/// Gives every machine without a color (linked before they had one) its own.
/// `true` if any was.
fn color_links(links: &mut [Link]) -> bool {
    let mut given = false;
    for i in 0..links.len() {
        if links[i].color.is_empty() {
            links[i].color = free_color(links);
            given = true;
        }
    }
    given
}

/// A linked machine as the page shows it, in the tree's `machines`.
#[derive(Clone, Serialize)]
pub struct MachineView {
    pub id: String,
    pub name: String,
    pub url: String,
    /// Its tree is coming through.
    pub online: bool,
    /// nebula runs there (its server is cut off from its daemon otherwise).
    pub connected: bool,
    pub error: Option<String>,
    /// Its certificate authority's SHA-256, shortened: what `nebula-remote
    /// pair` prints there, to compare.
    pub fingerprint: String,
    pub device_id: String,
    pub linked_at: i64,
    /// Its notifications are sent to this machine's phones.
    pub relay: bool,
    /// It lists its notifications; an older nebula-remote doesn't.
    pub can_relay: bool,
    /// Shared rule sets are kept the same there and here.
    pub rules: bool,
    /// Why the last try at that failed.
    pub rules_error: Option<String>,
    /// Its projects that this machine's orchestrators may start workers in;
    /// `None` when it doesn't say, being older.
    pub open_projects: Option<Vec<String>>,
    /// What its projects are outlined in.
    pub color: String,
}

/// A worker on a linked machine, as its tree has it.
pub struct About {
    pub name: String,
    pub project: String,
    pub branch: String,
    pub machine: String,
    /// It's working, or waiting on the user.
    pub going: bool,
}

/// Why a linked machine didn't do what this one asked.
#[derive(Debug)]
pub enum Asked {
    Unlinked,
    Unreachable(String),
    Refused(StatusCode, String),
}

impl std::fmt::Display for Asked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unlinked => f.write_str("that machine isn't linked to this one any more"),
            Self::Unreachable(why) | Self::Refused(_, why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Asked {}

/// A linked machine whose notifications are sent on.
pub struct Relayed {
    pub link: String,
    pub name: String,
    /// The ones that still stand; `None` while it can't be reached.
    pub notices: Option<Vec<Notice>>,
}

#[derive(Default)]
struct Live {
    /// Its tree as last sent: its own items only.
    tree: Option<Value>,
    /// The notifications its tree listed, its own sessions' only; `None`
    /// when it lists none at all, being older.
    notices: Option<Vec<Notice>>,
    /// What's open to this machine's orchestrators there, and their workers;
    /// `None` when it doesn't say.
    link: Option<ForLink>,
    /// Why its shared rule sets couldn't be synced, last time.
    rules_error: Option<String>,
    online: bool,
    error: Option<String>,
    /// It answered, refusing this machine: not a matter of where it is.
    revoked: bool,
}

pub struct Peers {
    path: PathBuf,
    links: RwLock<Vec<Link>>,
    clients: RwLock<HashMap<String, reqwest::Client>>,
    live: RwLock<HashMap<String, Live>>,
    /// Every linked machine's ids, to the machine they're on.
    owners: RwLock<HashMap<String, String>>,
    followers: Mutex<HashMap<String, JoinHandle<()>>>,
    /// Where each machine running nebula-remote was found lately, by its
    /// server's id: newest last. Linked ones that can't be reached are
    /// tried there.
    seen: RwLock<HashMap<String, Vec<String>>>,
    changes: watch::Sender<u64>,
}

impl Peers {
    pub fn load() -> Arc<Self> {
        let path = data_dir().join("peers.json");
        let mut links: Vec<Link> = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let colored = color_links(&mut links);
        let mut clients = HashMap::new();
        let mut live = HashMap::new();
        for link in &links {
            match client_for(&link.ca, &link.instance) {
                Ok(c) => {
                    clients.insert(link.id.clone(), c);
                }
                Err(e) => {
                    live.insert(link.id.clone(), Live { error: Some(format!("{e:#}")), ..Default::default() });
                }
            }
        }
        let peers = Self {
            path,
            links: RwLock::new(links),
            clients: RwLock::new(clients),
            live: RwLock::new(live),
            owners: Default::default(),
            followers: Default::default(),
            seen: Default::default(),
            changes: watch::channel(0).0,
        };
        if colored {
            if let Err(e) = peers.save() {
                tracing::warn!(error = %format!("{e:#}"), "couldn't save the linked machines' colors");
            }
        }
        Arc::new(peers)
    }

    /// Follows every linked machine's tree.
    pub fn start(self: &Arc<Self>) {
        for link in self.links.read().iter() {
            self.follow(&link.id);
        }
    }

    /// Bumped whenever a linked machine's tree changes, or one comes or goes.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    fn changed(&self) {
        self.changes.send_modify(|n| *n = n.wrapping_add(1));
    }

    pub fn is_empty(&self) -> bool {
        self.links.read().is_empty()
    }

    pub fn machines(&self) -> Vec<MachineView> {
        let live = self.live.read();
        self.links
            .read()
            .iter()
            .map(|link| {
                let l = live.get(&link.id);
                MachineView {
                    id: link.id.clone(),
                    name: link.name.clone(),
                    url: link.url.clone(),
                    online: l.is_some_and(|l| l.online),
                    connected: l
                        .and_then(|l| l.tree.as_ref())
                        .and_then(|t| t.get("connected"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    error: l.and_then(|l| l.error.clone()),
                    fingerprint: fingerprint(&link.ca),
                    device_id: link.device_id.clone(),
                    linked_at: link.linked_at,
                    relay: link.relay,
                    can_relay: l.is_some_and(|l| l.notices.is_some()),
                    rules: link.rules,
                    rules_error: l.filter(|_| link.rules).and_then(|l| l.rules_error.clone()),
                    open_projects: l.and_then(|l| l.link.as_ref()).map(|l| l.open.clone()),
                    color: link.color.clone(),
                }
            })
            .collect()
    }

    /// The machines whose notifications are sent on, and what they list.
    pub fn relayed(&self) -> Vec<Relayed> {
        let live = self.live.read();
        self.links
            .read()
            .iter()
            .filter(|link| link.relay)
            .map(|link| Relayed {
                link: link.id.clone(),
                name: link.name.clone(),
                notices: live.get(&link.id).filter(|l| l.online).and_then(|l| l.notices.clone()),
            })
            .collect()
    }

    /// Each machine's id and name.
    pub fn names(&self) -> Vec<(String, String)> {
        self.links.read().iter().map(|l| (l.id.clone(), l.name.clone())).collect()
    }

    /// The workers each machine runs for this one's orchestrators. Only the
    /// machines that can be reached, and say.
    pub fn led(&self) -> HashMap<String, Vec<LedHere>> {
        let live = self.live.read();
        live.iter().filter(|(_, l)| l.online).filter_map(|(id, l)| Some((id.clone(), l.link.as_ref()?.led.clone()))).collect()
    }

    /// A session on a linked machine, and where it is there.
    pub fn about(&self, id: &str, session: &str) -> Option<About> {
        let machine = self.links.read().iter().find(|l| l.id == id)?.name.clone();
        let live = self.live.read();
        let tree = live.get(id)?.tree.as_ref()?;
        let agent = item(tree, "agents", session)?;
        let worktree = item(tree, "worktrees", text(agent, "worktree_id"))?;
        Some(About {
            name: text(agent, "name").to_string(),
            project: item(tree, "projects", text(worktree, "project_id")).map_or("", |p| text(p, "name")).to_string(),
            branch: text(worktree, "branch").to_string(),
            machine,
            going: matches!(text(agent, "status"), "running" | "needs_feedback"),
        })
    }

    /// The name of a linked machine's project, if this machine's
    /// orchestrators may start workers in it.
    pub fn open_project(&self, id: &str, project: &str) -> Result<String> {
        let name = self.links.read().iter().find(|l| l.id == id).map(plain_name).context("that machine isn't linked to this one")?;
        let live = self.live.read();
        let l = live.get(id).filter(|l| l.online).with_context(|| format!("{name} can't be reached right now"))?;
        let link = l.link.as_ref().with_context(|| format!("{name} runs an older nebula-remote: update it there"))?;
        if !link.open.iter().any(|p| p == project) {
            bail!("that project isn't open to this machine's orchestrators: turn it on on {name}, in Settings → Machines");
        }
        let found = l.tree.as_ref().and_then(|t| item(t, "projects", project)).map(|p| text(p, "name").to_string());
        found.context("no such project there")
    }

    // -- asking --

    /// Asks a linked machine for something, as this one, and reads its answer.
    pub async fn ask<T: serde::de::DeserializeOwned>(&self, id: &str, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<T, Asked> {
        let (link, answer) = self.call(id, method, path, body).await?;
        serde_json::from_slice(&answer).map_err(|_| Asked::Refused(StatusCode::BAD_GATEWAY, format!("{}'s answer didn't read: is it the same version?", plain_name(&link))))
    }

    /// [`Peers::ask`], for something that has no answer.
    pub async fn tell(&self, id: &str, path: &str, body: &Value) -> Result<(), Asked> {
        self.call(id, reqwest::Method::POST, path, Some(body)).await.map(|_| ())
    }

    async fn call(&self, id: &str, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<(Link, Vec<u8>), Asked> {
        let (link, client) = self.link(id).ok_or(Asked::Unlinked)?;
        let name = plain_name(&link);
        let lost = |e: &reqwest::Error| Asked::Unreachable(format!("{name} can't be reached: {}", root_cause(e)));
        let mut req = client
            .request(method, format!("{}/api{path}", link.url))
            .header(header::COOKIE, format!("{COOKIE}={}", link.token))
            .header(header::ORIGIN, &link.url)
            .header(FORWARDED, "1")
            .timeout(FORWARD_TIMEOUT);
        if let Some(body) = body {
            req = req.header(header::CONTENT_TYPE, "application/json").body(body.to_string());
        }
        let mut res = req.send().await.map_err(|e| lost(&e))?;
        let mut answer = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(|e| lost(&e))? {
            answer.extend_from_slice(&chunk);
            if answer.len() > MAX_ANSWER {
                return Err(Asked::Refused(StatusCode::BAD_GATEWAY, format!("{name} sent too much to read")));
            }
        }
        let status = res.status();
        if status.is_success() {
            return Ok((link, answer));
        }
        let said = crate::transcript::clip(&crate::screen::typable_line(&String::from_utf8_lossy(&answer)), 300);
        let why = match status {
            StatusCode::UNAUTHORIZED => "it unpaired this machine: link it again".to_string(),
            StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED if said.is_empty() => "it runs an older nebula-remote: update it there".to_string(),
            _ if said.is_empty() => format!("it answered {status}"),
            _ => said,
        };
        Err(Asked::Refused(status, format!("{name}: {why}")))
    }

    /// Turns sending a machine's notifications on or off; `false` when it
    /// isn't linked.
    pub fn set_relay(&self, id: &str, on: bool) -> Result<bool> {
        {
            let mut links = self.links.write();
            let Some(link) = links.iter_mut().find(|l| l.id == id) else { return Ok(false) };
            link.relay = on;
        }
        self.save()?;
        self.changed();
        Ok(true)
    }

    /// Turns keeping shared rule sets the same with a machine on or off;
    /// `false` when it isn't linked.
    pub fn set_rules(&self, id: &str, on: bool) -> Result<bool> {
        {
            let mut links = self.links.write();
            let Some(link) = links.iter_mut().find(|l| l.id == id) else { return Ok(false) };
            link.rules = on;
        }
        self.save()?;
        self.changed();
        Ok(true)
    }

    /// Changes what a machine's projects are outlined in (a color from
    /// [`crate::colors::parse`]); `false` when it isn't linked.
    pub fn set_color(&self, id: &str, color: String) -> Result<bool> {
        {
            let mut links = self.links.write();
            let Some(link) = links.iter_mut().find(|l| l.id == id) else { return Ok(false) };
            link.color = color;
        }
        self.save()?;
        self.changed();
        Ok(true)
    }

    /// The machines to keep shared rule sets the same with, of those that
    /// can be reached.
    pub fn sharing_rules(&self) -> Vec<String> {
        let live = self.live.read();
        self.links.read().iter().filter(|l| l.rules && live.get(&l.id).is_some_and(|l| l.online)).map(|l| l.id.clone()).collect()
    }

    /// Notes how syncing the rule sets with a machine went.
    pub fn rules_synced(&self, id: &str, error: Option<String>) {
        {
            let mut live = self.live.write();
            let Some(l) = live.get_mut(id).filter(|l| l.rules_error != error) else { return };
            if let Some(e) = &error {
                tracing::warn!(machine = %id, error = %e, "couldn't sync the shared rules");
            }
            l.rules_error = error;
        }
        self.changed();
    }

    /// This server's tree with every linked machine's folded in, each of
    /// their items tagged `machine`, and the machines themselves.
    pub fn merge(&self, mut view: Value) -> Value {
        let machines = self.machines();
        let Some(out) = view.as_object_mut() else { return view };
        // This machine's own ids are its own: a linked machine claiming one
        // isn't shown with it.
        let ours: HashSet<String> = OWNED
            .iter()
            .filter_map(|list| out.get(*list).and_then(Value::as_array))
            .flatten()
            .filter_map(|item| item.get("id").and_then(Value::as_str).map(str::to_string))
            .collect();
        let live = self.live.read();
        let owners = self.owners.read();
        for m in &machines {
            let Some(tree) = live.get(&m.id).and_then(|l| l.tree.as_ref()) else { continue };
            for list in LISTS {
                let Some(items) = tree.get(list).and_then(Value::as_array) else { continue };
                let Some(into) = out.entry(list).or_insert_with(|| Value::Array(Vec::new())).as_array_mut() else { continue };
                for item in items {
                    if OWNED.contains(&list) {
                        let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
                        if ours.contains(id) || owners.get(id) != Some(&m.id) {
                            continue;
                        }
                    }
                    let mut item = item.clone();
                    if let Some(fields) = item.as_object_mut() {
                        fields.insert("machine".into(), Value::String(m.id.clone()));
                    }
                    into.push(item);
                }
            }
        }
        // Newest first, across machines.
        if let Some(archived) = out.get_mut("archived").and_then(Value::as_array_mut) {
            archived.sort_by_key(|a| std::cmp::Reverse(a.get("archived_at").and_then(Value::as_i64).unwrap_or(0)));
        }
        out.insert("machines".into(), serde_json::to_value(&machines).unwrap_or_default());
        view
    }

    /// The id here of the machine whose server is `instance`, if it's linked.
    pub fn linked_instance(&self, instance: &str) -> Option<String> {
        self.links.read().iter().find(|l| l.instance == instance).map(|l| l.id.clone())
    }

    /// A machine was found at `url`. If it's linked and couldn't be reached
    /// where it was (DHCP gave it another address, or Tailscale's down), it's
    /// followed there now. Never while it can be reached: a laptop linked by
    /// its tailnet address stays on it, home or away.
    pub fn seen_at(self: &Arc<Self>, instance: &str, url: &str) {
        {
            let mut seen = self.seen.write();
            let urls = seen.entry(instance.to_string()).or_default();
            urls.retain(|u| u != url);
            urls.push(url.to_string());
            if urls.len() > 4 {
                urls.remove(0);
            }
        }
        let Some(id) = self.linked_instance(instance) else { return };
        let failed = self.live.read().get(&id).is_some_and(|l| !l.online && !l.revoked);
        if failed && self.move_to(&id, url) {
            self.follow(&id);
        }
    }

    /// Where else a linked machine was seen lately, to try when it can't be
    /// reached where it is.
    fn elsewhere(&self, link: &Link) -> Option<String> {
        let seen = self.seen.read();
        seen.get(&link.instance)?.iter().rev().find(|u| **u != link.url).cloned()
    }

    /// Points a link at another address; its pinned CA still has to vouch
    /// for whoever answers there. Kept only once it's reached there (see
    /// `take`), so an address announced falsely is forgotten on a restart.
    /// `false` if it was there already.
    fn move_to(&self, id: &str, url: &str) -> bool {
        {
            let mut links = self.links.write();
            let Some(link) = links.iter_mut().find(|l| l.id == id) else { return false };
            if link.url == url {
                return false;
            }
            tracing::info!(machine = %link.name, from = %link.url, to = %url, "trying a linked machine where it was seen");
            link.url = url.to_string();
        }
        self.changed();
        true
    }

    /// The linked machine an id is on; `None` for this one's own, or one no
    /// machine has.
    pub fn owner(&self, id: &str) -> Option<String> {
        self.owners.read().get(id).cloned()
    }

    /// Which linked machine a request is for, from `?machine=` or the id
    /// after its first path segment (`/agents/{id}/…`). `None`: this one.
    /// Which linked machine a request is for: `?machine=`, else the item
    /// id in its path, when its route (`matched`, as axum matched it) takes
    /// one there. `ours` says whether an id is this machine's own, which a
    /// linked machine can't take over.
    pub fn target(
        &self,
        path: &str,
        query: Option<&str>,
        matched: Option<&str>,
        ours: impl Fn(&str) -> bool,
    ) -> Result<Option<String>, (StatusCode, String)> {
        let first = path.trim_start_matches('/').split('/').next().unwrap_or_default();
        // Linking and unlinking are this machine's business, and so are the
        // workers other machines have here.
        if matches!(first, "machines" | "workers") {
            return Ok(None);
        }
        if let Some(id) = machine_param(query) {
            if id.is_empty() {
                return Ok(None);
            }
            if !self.links.read().iter().any(|l| l.id == id) {
                return Err((StatusCode::NOT_FOUND, "no such machine: it may have been unlinked".into()));
            }
            return Ok(Some(id));
        }
        let route = matched.map(|m| m.strip_prefix("/api").unwrap_or(m)).unwrap_or_default();
        // A shared rule set isn't in any tree, so no machine can say it has it.
        let takes_id = first != "rule-sets" && route.trim_start_matches('/').split('/').nth(1).is_some_and(|s| s.starts_with('{'));
        let id = path.trim_start_matches('/').split('/').nth(1).unwrap_or_default();
        Ok(if !takes_id || id.is_empty() || ours(id) { None } else { self.owner(id) })
    }

    /// Which linked machine a request is for, from the ids in its JSON body:
    /// a new session's project, a new group's projects. They must all be on
    /// one machine.
    pub fn target_of_body(&self, body: &Value, ours: impl Fn(&str) -> bool) -> Result<Option<String>, (StatusCode, String)> {
        let mut ids: Vec<&str> = BODY_IDS.iter().filter_map(|k| body.get(*k).and_then(Value::as_str)).collect();
        if let Some(projects) = body.get("projects").and_then(Value::as_array) {
            ids.extend(projects.iter().filter_map(Value::as_str));
        }
        let owners: Vec<Option<String>> = ids.iter().map(|id| if ours(id) { None } else { self.owner(id) }).collect();
        match owners.split_first() {
            None => Ok(None),
            Some((first, rest)) if rest.iter().all(|o| o == first) => Ok(first.clone()),
            Some(_) => Err((
                StatusCode::BAD_REQUEST,
                "those are on different machines: a session, group or task works on one machine".into(),
            )),
        }
    }

    fn link(&self, id: &str) -> Option<(Link, reqwest::Client)> {
        let link = self.links.read().iter().find(|l| l.id == id)?.clone();
        let client = self.clients.read().get(id)?.clone();
        Some((link, client))
    }

    fn save(&self) -> Result<()> {
        write_private(&self.path, &serde_json::to_vec_pretty(&*self.links.read())?)
    }

    // -- linking --

    /// Pairs with the nebula-remote at `address` using a code from it
    /// (Settings → Machines → Show a code, or `nebula-remote pair`), and
    /// starts following it. Linking a machine again replaces its old link.
    pub async fn link_machine(self: &Arc<Self>, address: &str, code: &str) -> Result<MachineView> {
        let url = base_url(address)?;
        let code = crate::auth::normalize_code(code);
        if code.len() != crate::auth::CODE_LEN + crate::auth::CHECK_LEN {
            bail!("enter the whole code, all three groups: XXXX-XXXX-XXXX");
        }
        let (secret, check) = code.split_at(crate::auth::CODE_LEN);
        // Its CA, fetched unchecked: whoever answers at that address could
        // send any. The code's check group says whether it's the CA of the
        // machine that made the code; only then does the code go anywhere,
        // and then only to a server that CA vouches for.
        let first = reqwest::Client::builder()
            .tls_danger_accept_invalid_certs(true)
            .timeout(Duration::from_secs(10))
            .build()?;
        let res = first
            .get(format!("{url}/ca.crt"))
            .send()
            .await
            .map_err(|e| anyhow!("couldn't reach {url}: {}", root_cause(&e)))?;
        if !res.status().is_success() {
            bail!("{url} doesn't look like nebula-remote ({})", res.status());
        }
        let ca = String::from_utf8(res.bytes().await?.to_vec()).context("its certificate isn't PEM")?;
        let ca_der = crate::auth::ca_der(ca.as_bytes()).ok_or_else(|| anyhow!("{url} sent no single CA certificate"))?;
        if crate::auth::code_check(secret, &ca_der) != check {
            bail!(
                "{url} didn't make that code. Check it's typed right. If it is, something else is answering at that address: the code wasn't sent to it."
            );
        }
        let hello = crate::discover::hello_at(&first, &url)
            .await
            .ok_or_else(|| anyhow!("{url} doesn't look like nebula-remote"))?;
        let client = client_for(&ca, &hello.instance)?;

        let res = client
            .post(format!("{url}/api/pair"))
            .header(header::ORIGIN, &url)
            .header(header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(&serde_json::json!({ "code": secret, "name": format!("{} (linked)", crate::config::machine_name()) }))?)
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .map_err(|e| anyhow!("couldn't pair with {url}: {}", root_cause(&e)))?;
        if !res.status().is_success() {
            bail!("{}", res.text().await.unwrap_or_default().trim());
        }
        let token = res
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|v| v.split(';').next()?.trim().strip_prefix(&format!("{COOKIE}=")).map(str::to_string))
            .ok_or_else(|| anyhow!("it paired, but sent no token"))?;
        let device: TheirDevice = serde_json::from_slice(&res.bytes().await?).context("it paired, but its answer didn't read")?;

        let them = whoami(&client, &url, &token).await;
        let them = match them {
            Ok(them) if them.instance == crate::config::instance_id() => {
                unpair(&client, &url, &token).await;
                bail!("that's this machine");
            }
            Ok(them) if them.instance != hello.instance => {
                unpair(&client, &url, &token).await;
                bail!("{url} said it was one machine, then another");
            }
            Ok(them) => them,
            Err(e) => {
                unpair(&client, &url, &token).await;
                return Err(e);
            }
        };

        let old = self.links.read().iter().find(|l| l.instance == them.instance).cloned();
        let link = Link {
            id: old.as_ref().map_or_else(new_id, |l| l.id.clone()),
            name: them.name,
            url: url.clone(),
            token,
            device_id: device.id,
            instance: them.instance,
            ca,
            linked_at: now_ms(),
            relay: old.as_ref().is_some_and(|l| l.relay),
            rules: old.as_ref().is_some_and(|l| l.rules),
            color: old.as_ref().map_or_else(|| free_color(&self.links.read()), |l| l.color.clone()),
        };
        if let Some(old) = &old {
            if let Some((_, c)) = self.link(&old.id) {
                unpair(&c, &old.url, &old.token).await;
            }
        }
        {
            let mut links = self.links.write();
            links.retain(|l| l.id != link.id);
            links.push(link.clone());
        }
        self.save()?;
        self.clients.write().insert(link.id.clone(), client);
        self.live.write().insert(link.id.clone(), Live::default());
        tracing::info!(machine = %link.name, url = %link.url, "linked a machine");
        self.follow(&link.id);
        self.changed();
        Ok(self.machines().into_iter().find(|m| m.id == link.id).expect("just linked"))
    }

    /// Stops following a machine, forgets it, and unpairs from it if it
    /// can be reached.
    pub async fn unlink(&self, id: &str) -> Result<()> {
        let found = self.link(id);
        let removed = {
            let mut links = self.links.write();
            let before = links.len();
            links.retain(|l| l.id != id);
            before != links.len()
        };
        if !removed {
            bail!("no such machine");
        }
        self.save()?;
        if let Some(follower) = self.followers.lock().remove(id) {
            follower.abort();
        }
        self.clients.write().remove(id);
        self.live.write().remove(id);
        self.owners.write().retain(|_, m| m != id);
        self.changed();
        if let Some((link, client)) = found {
            tracing::info!(machine = %link.name, "unlinked a machine");
            unpair(&client, &link.url, &link.token).await;
        }
        Ok(())
    }

    // -- following --

    fn follow(self: &Arc<Self>, id: &str) {
        let task = tokio::spawn(self.clone().run(id.to_string()));
        if let Some(old) = self.followers.lock().insert(id.to_string(), task) {
            old.abort();
        }
    }

    async fn run(self: Arc<Self>, id: String) {
        let mut wait = Duration::from_secs(1);
        loop {
            let Some((link, client)) = self.link(&id) else { return };
            let (got, error) = match self.stream(&link, &client).await {
                Ok(()) => (true, None),
                Err(Stopped { got, error }) => (got, Some(error)),
            };
            if got {
                wait = Duration::from_secs(1);
            }
            let revoked = matches!(error, Some(Ended::Revoked));
            let text = match error {
                None => format!("{} closed the connection", link.name),
                Some(Ended::Revoked) => format!("{} unpaired this machine: link it again", link.name),
                Some(Ended::Failed(e)) => e,
            };
            if got || self.live.read().get(&id).is_none_or(|l| l.online || l.error.as_deref() != Some(&text)) {
                tracing::info!(machine = %link.name, error = %text, "lost a linked machine");
            }
            self.offline(&id, text, revoked);
            // Unreachable where it was: somewhere else it was seen, maybe.
            if !revoked && !got {
                if let Some(url) = self.elsewhere(&link) {
                    self.move_to(&id, &url);
                }
            }
            tokio::time::sleep(if revoked { Duration::from_secs(60) } else { wait }).await;
            wait = (wait * 2).min(Duration::from_secs(30));
        }
    }

    /// Reads a machine's event stream until it ends, taking each tree.
    async fn stream(&self, link: &Link, client: &reqwest::Client) -> Result<(), Stopped> {
        let mut got = false;
        let fail = |got: bool, error: Ended| Stopped { got, error };
        let res = client
            .get(format!("{}/api/events?local=1", link.url))
            .header(header::COOKIE, format!("{COOKIE}={}", link.token))
            .header(header::ACCEPT, "text/event-stream")
            .header(FORWARDED, "1")
            .timeout(Duration::from_secs(86400 * 365))
            .send();
        let mut res = match tokio::time::timeout(QUIET, res).await {
            Err(_) => return Err(fail(false, Ended::Failed(format!("{} didn't answer", link.name)))),
            Ok(Err(e)) => return Err(fail(false, Ended::Failed(format!("{} isn't reachable: {}", link.name, root_cause(&e))))),
            Ok(Ok(res)) => res,
        };
        if res.status() == StatusCode::UNAUTHORIZED {
            return Err(fail(false, Ended::Revoked));
        }
        if !res.status().is_success() {
            return Err(fail(false, Ended::Failed(format!("{} answered {}", link.name, res.status()))));
        }
        let mut buf: Vec<u8> = Vec::new();
        loop {
            let chunk = match tokio::time::timeout(QUIET, res.chunk()).await {
                Err(_) => return Err(fail(got, Ended::Failed(format!("{} went quiet", link.name)))),
                Ok(Err(e)) => {
                    tracing::debug!(machine = %link.name, error = %root_cause(&e), "its stream broke");
                    return Err(fail(got, Ended::Failed(format!("{} dropped the connection", link.name))));
                }
                Ok(Ok(None)) => return if got { Ok(()) } else { Err(fail(false, Ended::Failed(format!("{} closed the stream", link.name)))) },
                Ok(Ok(Some(chunk))) => chunk,
            };
            buf.extend_from_slice(&chunk);
            while let Some(end) = buf.windows(2).position(|w| w == b"\n\n") {
                let event: Vec<u8> = buf.drain(..end + 2).collect();
                if let Some(tree) = state_event(&event) {
                    got = true;
                    self.take(link, tree);
                }
            }
            if buf.len() > 64 * 1024 * 1024 {
                return Err(fail(got, Ended::Failed(format!("{} sent an event too big to read", link.name))));
            }
        }
    }

    fn take(&self, link: &Link, mut tree: Value) {
        let id = link.id.as_str();
        let dropped = keep_plain_ids(&mut tree);
        if dropped > 0 {
            tracing::warn!(machine = %link.name, dropped, "a linked machine sent items with ids that aren't plain ids: left out");
        }
        {
            let mut owners = self.owners.write();
            owners.retain(|_, m| m != id);
            for list in OWNED {
                for item in tree.get(list).and_then(Value::as_array).into_iter().flatten() {
                    if let Some(item_id) = item.get("id").and_then(Value::as_str) {
                        // Another linked machine's first: no taking its ids over.
                        owners.entry(item_id.to_string()).or_insert_with(|| id.to_string());
                    }
                }
            }
        }
        let notices = self.take_notices(id, &mut tree);
        let for_link = self.take_link(id, &mut tree);
        let mut live = self.live.write();
        let came = !live.get(id).is_some_and(|l| l.online);
        let rules_error = live.get(id).and_then(|l| l.rules_error.clone());
        live.insert(id.to_string(), Live { tree: Some(tree), notices, link: for_link, rules_error, online: true, error: None, revoked: false });
        drop(live);
        if came {
            tracing::info!(machine = %link.name, "following a linked machine");
            // Reached: if it moved, this is its address now.
            if let Err(e) = self.save() {
                tracing::warn!(error = %e, "couldn't keep a linked machine's address");
            }
        }
        self.changed();
    }

    /// Takes the notifications out of a machine's tree: only ones about its
    /// own sessions, whose ids make the address a tap opens, and one for each,
    /// the newest.
    fn take_notices(&self, id: &str, tree: &mut Value) -> Option<Vec<Notice>> {
        let Some(Value::Array(listed)) = tree.as_object_mut()?.remove("notices") else { return None };
        let owners = self.owners.read();
        let mut newest: HashMap<String, Notice> = HashMap::new();
        for notice in listed.into_iter().filter_map(|n| serde_json::from_value::<Notice>(n).ok()) {
            let theirs = plain_id(&notice.agent) && owners.get(&notice.agent).is_some_and(|m| m == id);
            if theirs && newest.get(&notice.agent).is_none_or(|n| n.at < notice.at) {
                newest.insert(notice.agent.clone(), notice);
            }
        }
        Some(newest.into_values().collect())
    }

    /// Takes out of a machine's tree what it says about this one: only its
    /// own projects and sessions, and only ids that can name a file here.
    fn take_link(&self, id: &str, tree: &mut Value) -> Option<ForLink> {
        let said: ForLink = serde_json::from_value(tree.as_object_mut()?.remove("link")?).ok()?;
        let owners = self.owners.read();
        let theirs = |item: &str| plain_id(item) && owners.get(item).is_some_and(|m| m == id);
        Some(ForLink {
            open: said.open.into_iter().filter(|p| theirs(p)).collect(),
            led: said.led.into_iter().filter(|l| theirs(&l.session) && plain_id(&l.task)).collect(),
        })
    }

    /// Marks a machine unreachable. Its tree stays, greyed out, unless it
    /// unpaired this one: then there's nothing to show.
    fn offline(&self, id: &str, error: String, forget: bool) {
        let mut live = self.live.write();
        let l = live.entry(id.to_string()).or_default();
        let same = !l.online && l.error.as_deref() == Some(&error) && (!forget || l.tree.is_none());
        l.online = false;
        l.error = Some(error);
        l.revoked = forget;
        if forget {
            l.tree = None;
            l.notices = None;
            l.link = None;
        }
        drop(live);
        if forget {
            self.owners.write().retain(|_, m| m != id);
        }
        if !same {
            self.changed();
        }
    }

    // -- forwarding --

    /// Sends a request on to the machine it's for, and its answer back.
    /// `path` is under `/api`. A WebSocket (a terminal) is joined end to end.
    pub async fn forward(&self, id: &str, req: Request) -> Response {
        let Some((link, client)) = self.link(id) else {
            return (StatusCode::NOT_FOUND, "no such machine: it may have been unlinked").into_response();
        };
        match forward(&link, &client, req).await {
            Ok(res) => res,
            Err(e) => (StatusCode::BAD_GATEWAY, format!("{}: {e:#}", link.name)).into_response(),
        }
    }
}

enum Ended {
    Revoked,
    Failed(String),
}

struct Stopped {
    /// It sent at least one tree first.
    got: bool,
    error: Ended,
}

async fn forward(link: &Link, client: &reqwest::Client, mut req: Request) -> Result<Response> {
    let url = format!("{}/api{}{}", link.url, req.uri().path(), without_machine(req.uri().query()));
    let mut out = client
        .request(req.method().clone(), &url)
        .header(header::COOKIE, format!("{COOKIE}={}", link.token))
        .header(header::ORIGIN, &link.url)
        .header(FORWARDED, "1");
    for name in &REQUEST_HEADERS {
        for value in req.headers().get_all(name) {
            out = out.header(name, value);
        }
    }

    if is_websocket(req.headers()) {
        for name in &WEBSOCKET_HEADERS {
            if let Some(value) = req.headers().get(name) {
                out = out.header(name, value);
            }
        }
        let ours = hyper::upgrade::on(&mut req);
        let res = out
            .header(header::CONNECTION, "upgrade")
            .header(header::UPGRADE, "websocket")
            .timeout(Duration::from_secs(86400 * 365))
            .send()
            .await
            .map_err(|e| anyhow!("isn't reachable: {}", root_cause(&e)))?;
        if res.status() != StatusCode::SWITCHING_PROTOCOLS {
            return passthrough(res).await;
        }
        let mut reply = Response::builder()
            .status(StatusCode::SWITCHING_PROTOCOLS)
            .header(header::CONNECTION, "upgrade")
            .header(header::UPGRADE, "websocket");
        for name in [header::SEC_WEBSOCKET_ACCEPT, header::SEC_WEBSOCKET_PROTOCOL, header::SEC_WEBSOCKET_EXTENSIONS] {
            if let Some(value) = res.headers().get(&name) {
                reply = reply.header(name, value);
            }
        }
        let name = link.name.clone();
        tokio::spawn(async move {
            match tokio::join!(res.upgrade(), ours) {
                (Ok(mut theirs), Ok(ours)) => {
                    let mut ours = hyper_util::rt::TokioIo::new(ours);
                    let _ = tokio::io::copy_bidirectional(&mut ours, &mut theirs).await;
                }
                (Err(e), _) => tracing::warn!(machine = %name, error = %e, "couldn't open a terminal there"),
                (_, Err(e)) => tracing::warn!(machine = %name, error = %e, "the browser's terminal didn't open"),
            }
        });
        return Ok(reply.body(Body::empty())?);
    }

    let body = axum::body::to_bytes(std::mem::take(req.body_mut()), MAX_BODY).await?;
    if !body.is_empty() {
        out = out.body(body);
    }
    let res = tokio::time::timeout(FORWARD_TIMEOUT, out.send())
        .await
        .map_err(|_| anyhow!("no answer in {} s", FORWARD_TIMEOUT.as_secs()))?
        .map_err(|e| anyhow!("isn't reachable: {}", root_cause(&e)))?;
    passthrough(res).await
}

/// A linked machine's answer, served from this origin. It holds this
/// machine's device cookie, so whatever the answer says it is, it never
/// runs here as a page: JSON, text and pictures keep their type, anything
/// else is a download, and all of it gets this machine's own sandbox.
async fn passthrough(res: reqwest::Response) -> Result<Response> {
    let mut out = Response::builder().status(res.status());
    for name in &RESPONSE_HEADERS {
        if let Some(value) = res.headers().get(name) {
            out = out.header(name, value);
        }
    }
    let (content_type, download) = served_as(res.headers().get(header::CONTENT_TYPE));
    out = out
        .header(header::CONTENT_TYPE, content_type)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_SECURITY_POLICY, FORWARDED_CSP);
    if download {
        if let Some(headers) = out.headers_mut() {
            headers.insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("attachment"));
        }
    }
    let body = res.bytes().await?;
    Ok(out.body(Body::from(body))?)
}

/// The type a linked machine's answer is served as, and whether it must be
/// a download. An SVG keeps its type, so it still shows in an `<img>`, but
/// opened on its own it downloads: it could carry script.
fn served_as(content_type: Option<&HeaderValue>) -> (HeaderValue, bool) {
    let octet = || (HeaderValue::from_static("application/octet-stream"), true);
    let Some(value) = content_type else { return octet() };
    let Ok(text) = value.to_str() else { return octet() };
    let essence = text.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    if SAFE_TYPES.contains(&essence.as_str()) {
        (value.clone(), false)
    } else if essence == "image/svg+xml" {
        (value.clone(), true)
    } else {
        octet()
    }
}

/// An id a page can put in a request path as it is: letters, digits, `-`
/// and `_`. Nothing that walks out of it (`..`, `/`, `#`, `?`).
fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Leaves out of a linked machine's tree every item holding an id that
/// isn't plain ([`ID_FIELDS`], [`ID_LISTS`], nested ones too), and says how
/// many.
fn keep_plain_ids(tree: &mut Value) -> usize {
    fn plain(v: &Value) -> bool {
        match v {
            Value::Object(fields) => fields.iter().all(|(k, v)| {
                if ID_FIELDS.contains(&k.as_str()) {
                    v.as_str().is_none_or(plain_id)
                } else if ID_LISTS.contains(&k.as_str()) {
                    v.as_array().is_some_and(|ids| ids.iter().all(|id| id.as_str().is_some_and(plain_id)))
                } else {
                    plain(v)
                }
            }),
            Value::Array(items) => items.iter().all(plain),
            _ => true,
        }
    }
    let mut dropped = 0;
    for list in LISTS {
        if let Some(items) = tree.get_mut(list).and_then(Value::as_array_mut) {
            let before = items.len();
            items.retain(plain);
            dropped += before - items.len();
        }
    }
    dropped
}

fn is_websocket(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
}

/// The `machine` a request names, if it names one.
fn machine_param(query: Option<&str>) -> Option<String> {
    query?.split('&').find_map(|pair| pair.strip_prefix("machine=").map(str::to_string))
}

/// The query, as `?…`, without `machine`: the other machine is itself.
fn without_machine(query: Option<&str>) -> String {
    let rest: Vec<&str> = query
        .unwrap_or_default()
        .split('&')
        .filter(|p| !p.is_empty() && !p.starts_with("machine="))
        .collect();
    if rest.is_empty() {
        String::new()
    } else {
        format!("?{}", rest.join("&"))
    }
}

/// A machine's name, which it picked, for a line of text.
fn plain_name(link: &Link) -> String {
    crate::transcript::clip(&crate::screen::typable_line(&link.name), 60)
}

/// The item with this id in one of a tree's lists.
fn item<'a>(tree: &'a Value, list: &str, id: &str) -> Option<&'a Value> {
    tree.get(list)?.as_array()?.iter().find(|i| text(i, "id") == id)
}

fn text<'a>(item: &'a Value, field: &str) -> &'a str {
    item.get(field).and_then(Value::as_str).unwrap_or_default()
}

/// The tree in one server-sent event, if it's a `state` event.
fn state_event(event: &[u8]) -> Option<Value> {
    let text = std::str::from_utf8(event).ok()?;
    let mut name = "message";
    let mut data = String::new();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("event:") {
            name = v.trim();
        } else if let Some(v) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(v.strip_prefix(' ').unwrap_or(v));
        }
    }
    (name == "state").then(|| serde_json::from_str(&data).ok()).flatten()
}

/// `https://host:port` from what was typed: `192.168.1.50`, `mac.local:8443`,
/// `https://mac.local:8443/`.
fn base_url(address: &str) -> Result<String> {
    let typed = address.trim().trim_end_matches('/');
    if typed.is_empty() {
        bail!("type the other machine's address");
    }
    let with_scheme = if typed.contains("://") { typed.to_string() } else { format!("https://{typed}") };
    let mut url = reqwest::Url::parse(&with_scheme).map_err(|_| anyhow!("{typed:?} isn't an address"))?;
    if url.scheme() != "https" {
        bail!("nebula-remote is only reached over https");
    }
    if url.host_str().is_none_or(str::is_empty) {
        bail!("{typed:?} isn't an address");
    }
    if url.port().is_none() {
        url.set_port(Some(DEFAULT_PORT)).map_err(|_| anyhow!("{typed:?} isn't an address"))?;
    }
    Ok(url.origin().ascii_serialization())
}

fn new_id() -> String {
    let mut bytes = [0u8; 4];
    rand::fill(&mut bytes);
    format!("m{}", hex::encode(bytes))
}

/// The SHA-256 of a PEM's first certificate, as four groups of four.
fn fingerprint(pem: &str) -> String {
    let Some(Ok(der)) = CertificateDer::pem_slice_iter(pem.as_bytes()).next() else { return String::new() };
    fingerprint_der(&der)
}

pub fn fingerprint_der(der: &[u8]) -> String {
    let hex = hex::encode_upper(Sha256::digest(der));
    hex.as_bytes()[..16].chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" ")
}

/// This machine's CA fingerprint, as a linked machine shows it.
pub fn own_fingerprint(root_ca: &[u8]) -> String {
    match std::str::from_utf8(root_ca) {
        Ok(pem) => fingerprint(pem),
        Err(_) => fingerprint_der(root_ca),
    }
}

/// The innermost error, which says what actually went wrong (refused,
/// timed out, a bad certificate) where reqwest's own message doesn't.
fn root_cause(e: &(dyn std::error::Error + 'static)) -> String {
    let mut inner = e;
    while let Some(next) = inner.source() {
        inner = next;
    }
    inner.to_string()
}

#[derive(Deserialize)]
struct TheirDevice {
    id: String,
}

#[derive(Deserialize)]
struct TheirMe {
    machine: Option<TheirMachine>,
}

#[derive(Deserialize)]
struct TheirMachine {
    name: String,
    instance: String,
}

async fn whoami(client: &reqwest::Client, url: &str, token: &str) -> Result<TheirMachine> {
    let res = client
        .get(format!("{url}/api/me"))
        .header(header::COOKIE, format!("{COOKIE}={token}"))
        .timeout(Duration::from_secs(10))
        .send()
        .await?
        .error_for_status()?;
    let me: TheirMe = serde_json::from_slice(&res.bytes().await?).context("its answer didn't read")?;
    me.machine.ok_or_else(|| anyhow!("it runs an older nebula-remote: update it there first"))
}

/// Asks the other machine to forget this one's token. Best effort: an
/// unreachable machine keeps it until `nebula-remote revoke` there.
async fn unpair(client: &reqwest::Client, url: &str, token: &str) {
    let res = client
        .post(format!("{url}/api/me/unpair"))
        .header(header::COOKIE, format!("{COOKIE}={token}"))
        .header(header::ORIGIN, url)
        .header(FORWARDED, "1")
        .timeout(Duration::from_secs(5))
        .send()
        .await;
    if let Err(e) = res.and_then(reqwest::Response::error_for_status) {
        tracing::warn!(url, error = %e, "couldn't unpair there: run `nebula-remote devices` and `revoke` on it");
    }
}

/// A client that trusts only certificates the machine's own CA signed.
/// HTTP/1.1 only, so a terminal's WebSocket can be upgraded on it.
/// The name a server's own certificate carries for its instance id: what a
/// machine linked to it checks, wherever it's reached.
pub fn cert_name(instance: &str) -> String {
    format!("{instance}.nebula-remote.invalid")
}

fn client_for(ca_pem: &str, instance: &str) -> Result<reqwest::Client> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let ca = crate::auth::ca_der(ca_pem.as_bytes()).ok_or_else(|| anyhow!("it sent no single CA certificate"))?;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(ca)).context("reading its certificate")?;
    if instance.is_empty() || instance.len() > 64 || !instance.bytes().all(|b| b.is_ascii_alphanumeric()) {
        bail!("its id doesn't read");
    }
    let name = ServerName::try_from(cert_name(instance)).context("its id doesn't read")?;
    let inner = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone()).build()?;
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedCa { inner, name }))
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .http1_only()
        .connect_timeout(Duration::from_secs(10))
        .build()?)
}

/// Its pinned CA must have signed a certificate for its instance id
/// ([`cert_name`]), whatever address it was reached at (`mac.local`, a
/// tailnet name, a new DHCP lease). mkcert's CA signs every dev certificate
/// made on that machine too; none of those carries that name.
#[derive(Debug)]
struct PinnedCa {
    inner: Arc<WebPkiServerVerifier>,
    name: ServerName<'static>,
}

impl ServerCertVerifier for PinnedCa {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _dialed: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        self.inner.verify_server_cert(end_entity, intermediates, &self.name, ocsp_response, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(base_url("192.168.1.50").unwrap(), "https://192.168.1.50:8443");
        assert_eq!(base_url(" mac.local:9000/ ").unwrap(), "https://mac.local:9000");
        assert_eq!(base_url("https://mac.local:8443/api").unwrap(), "https://mac.local:8443");
        assert!(base_url("http://mac.local").is_err());
        assert!(base_url("").is_err());
    }

    #[test]
    fn queries() {
        assert_eq!(machine_param(Some("scope=branch&machine=m1")), Some("m1".into()));
        assert_eq!(machine_param(Some("scope=branch")), None);
        assert_eq!(without_machine(Some("machine=m1&scope=branch")), "?scope=branch");
        assert_eq!(without_machine(Some("machine=m1")), "");
        assert_eq!(without_machine(None), "");
    }

    #[test]
    fn events() {
        let tree = state_event(b"event: state\ndata: {\"connected\":true}\n\n").unwrap();
        assert_eq!(tree["connected"], true);
        assert!(state_event(b": keep-alive\n\n").is_none());
    }

    fn peers_with(tree: Value) -> Peers {
        let peers = Peers {
            path: PathBuf::new(),
            links: RwLock::new(vec![Link {
                id: "m1".into(),
                name: "Mac".into(),
                url: "https://mac:8443".into(),
                token: String::new(),
                device_id: String::new(),
                instance: "i1".into(),
                ca: String::new(),
                linked_at: 0,
                relay: true,
                rules: false,
                color: String::new(),
            }]),
            clients: Default::default(),
            live: Default::default(),
            owners: Default::default(),
            followers: Default::default(),
            seen: Default::default(),
            changes: watch::channel(0).0,
        };
        let link = peers.links.read()[0].clone();
        peers.take(&link, tree);
        peers
    }

    #[test]
    fn machines_get_colors_of_their_own() {
        let one = peers_with(serde_json::json!({})).links.read()[0].clone();
        let mut links = vec![one; MACHINE_COLORS.len()];
        // One picked already keeps its color, and no other is given it.
        links[3].color = crate::colors::parse("purple").unwrap();
        assert!(color_links(&mut links));
        assert_eq!(links[3].color, crate::colors::parse("purple").unwrap());
        assert_eq!(links.iter().map(|l| l.color.as_str()).collect::<HashSet<_>>().len(), links.len());
        assert!(!color_links(&mut links));
        // Every one is used: one of them again, not none.
        assert!(!free_color(&links).is_empty());
    }

    #[test]
    fn links_from_before_colors_still_load() {
        let mut saved = serde_json::to_value(&*peers_with(serde_json::json!({})).links.read()).unwrap();
        saved[0].as_object_mut().unwrap().remove("color");
        let mut links: Vec<Link> = serde_json::from_value(saved).unwrap();
        assert!(color_links(&mut links));
        assert!(!links[0].color.is_empty());
    }

    #[tokio::test]
    async fn follows_a_machine_that_moved() {
        let peers = Arc::new(peers_with(serde_json::json!({ "connected": true })));
        let url = || peers.links.read()[0].url.clone();
        // Reachable where it was linked: it stays there, wherever else it's seen.
        peers.seen_at("i1", "https://10.0.0.9:8443");
        assert_eq!(url(), "https://mac:8443");
        // It answered, refusing: where it is isn't the matter.
        peers.offline("m1", "unpaired".into(), true);
        peers.seen_at("i1", "https://10.0.0.9:8443");
        assert_eq!(url(), "https://mac:8443");
        // Unreachable: tried where it was seen.
        peers.offline("m1", "isn't reachable".into(), false);
        assert_eq!(peers.elsewhere(&peers.links.read()[0].clone()).as_deref(), Some("https://10.0.0.9:8443"));
        peers.seen_at("i1", "https://10.0.0.9:8443");
        assert_eq!(url(), "https://10.0.0.9:8443");
        // Some other machine turning up moves nothing.
        peers.seen_at("i2", "https://10.0.0.7:8443");
        assert_eq!(url(), "https://10.0.0.9:8443");
        for (_, task) in peers.followers.lock().drain() {
            task.abort();
        }
    }

    #[test]
    fn merges_and_routes() {
        let peers = peers_with(serde_json::json!({
            "connected": true,
            "projects": [{ "id": "P2", "name": "app" }],
            "agents": [{ "id": "A2" }],
            "archived": [{ "id": "X2", "archived_at": 5 }],
        }));
        let merged = peers.merge(serde_json::json!({
            "connected": true,
            "projects": [{ "id": "P1", "name": "api" }],
            "agents": [],
            "archived": [{ "id": "X1", "archived_at": 1 }, { "id": "X0", "archived_at": 9 }],
        }));
        assert_eq!(merged["projects"][0].get("machine"), None);
        assert_eq!(merged["projects"][1]["machine"], "m1");
        assert_eq!(merged["agents"][0]["id"], "A2");
        let archived: Vec<&str> = merged["archived"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect();
        assert_eq!(archived, ["X0", "X2", "X1"]);
        assert_eq!(merged["machines"][0]["online"], true);

        let ours = |id: &str| id == "P1";
        let send = Some("/api/agents/{id}/send");
        assert_eq!(peers.target("/agents/A2/send", None, send, ours).unwrap(), Some("m1".into()));
        assert_eq!(peers.target("/agents/A1/send", None, send, ours).unwrap(), None);
        assert_eq!(peers.target("/launch", Some("machine=m1"), Some("/api/launch"), ours).unwrap(), Some("m1".into()));
        assert!(peers.target("/launch", Some("machine=nope"), Some("/api/launch"), ours).is_err());
        assert_eq!(peers.target_of_body(&serde_json::json!({ "project_id": "P2" }), ours).unwrap(), Some("m1".into()));
        assert_eq!(peers.target_of_body(&serde_json::json!({ "projects": [] }), ours).unwrap(), None);
        assert!(peers.target_of_body(&serde_json::json!({ "projects": ["P1", "P2"] }), ours).is_err());
    }

    #[test]
    fn a_linked_machine_cant_take_over_routes() {
        let peers = peers_with(serde_json::json!({
            "projects": [{ "id": "P2" }, { "id": "P1" }, { "id": "layout" }, { "id": "nearby" }],
            "agents": [{ "id": "../me/unpair#", "worktree_id": "W2" }, { "id": "A3", "worktree_id": "../x" }, { "id": "A2", "worktree_id": "W2" }],
            "groups": [{ "id": "G2", "projects": ["P2", "a/b"] }],
        }));
        let ours = |id: &str| id == "P1";
        // Only a route that takes an id there routes by it.
        assert_eq!(peers.target("/map/layout", None, Some("/api/map/layout"), ours).unwrap(), None);
        assert_eq!(peers.target("/machines/nearby", None, Some("/api/machines/nearby"), ours).unwrap(), None);
        assert_eq!(peers.target("/machines/P2/unlink", None, Some("/api/machines/{id}/unlink"), ours).unwrap(), None);
        assert_eq!(peers.target("/machines/nearby", Some("machine=m1"), Some("/api/machines/nearby"), ours).unwrap(), None);
        assert_eq!(peers.target("/projects/P2/notes", None, Some("/api/projects/{id}/notes"), ours).unwrap(), Some("m1".into()));
        // This machine's own ids stay its own.
        assert_eq!(peers.target("/projects/P1/notes", None, Some("/api/projects/{id}/notes"), ours).unwrap(), None);
        let merged = peers.merge(serde_json::json!({ "projects": [{ "id": "P1" }], "agents": [], "groups": [] }));
        let projects: Vec<&str> = merged["projects"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
        assert_eq!(projects, ["P1", "P2", "layout", "nearby"]);
        // Ids that walk out of a request path never get in.
        let agents: Vec<&str> = merged["agents"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect();
        assert_eq!(agents, ["A2"]);
        assert_eq!(merged["groups"].as_array().unwrap().len(), 0);
        assert_eq!(peers.owner("../me/unpair#"), None);
    }

    #[test]
    fn takes_a_machines_notifications_about_its_own_sessions() {
        let at = |agent: &str, at: i64| serde_json::json!({ "agent": agent, "at": at, "waiting": true, "title": "t", "body": "b" });
        let notice = |agent: &str| at(agent, 1);
        let peers = peers_with(serde_json::json!({
            "agents": [{ "id": "A2" }],
            "notices": [at("A2", 2), at("A2", 3), notice("A2"), notice("A1"), notice("../settings"), { "agent": "A2" }, 7],
        }));
        let listed = |peers: &Peers| peers.relayed()[0].notices.as_ref().map(|n| n.iter().map(|n| n.agent.clone()).collect::<Vec<_>>());
        assert_eq!(listed(&peers), Some(vec!["A2".to_string()]));
        assert_eq!(peers.relayed()[0].notices.as_ref().unwrap()[0].at, 3);
        assert!(peers.machines()[0].can_relay);
        // They're for this server, not its pages.
        assert_eq!(peers.merge(serde_json::json!({ "agents": [] })).get("notices"), None);
        // Unreachable isn't the same as nothing standing.
        peers.offline("m1", "isn't reachable".into(), false);
        assert_eq!(listed(&peers), None);
        // Nor is a machine too old to list any.
        let older = peers_with(serde_json::json!({ "agents": [{ "id": "A2" }] }));
        assert_eq!(listed(&older), None);
        assert!(!older.machines()[0].can_relay);
    }

    #[test]
    fn takes_what_a_machine_says_is_open_and_led_only_of_its_own() {
        let led = |session: &str, task: &str| serde_json::json!({ "session": session, "task": task, "news": null });
        let peers = peers_with(serde_json::json!({
            "projects": [{ "id": "P2", "name": "api" }],
            "worktrees": [{ "id": "W2", "project_id": "P2", "branch": "login" }],
            "agents": [{ "id": "A2", "worktree_id": "W2", "name": "Login", "status": "running" }],
            "link": { "open": ["P2", "P1", "../x"], "led": [led("A2", "t1"), led("A1", "t1"), led("A2", "../t")] },
        }));
        assert_eq!(peers.machines()[0].open_projects, Some(vec!["P2".to_string()]));
        assert_eq!(peers.led()["m1"].iter().map(|l| (l.session.as_str(), l.task.as_str())).collect::<Vec<_>>(), [("A2", "t1")]);
        let about = peers.about("m1", "A2").unwrap();
        assert_eq!((about.name.as_str(), about.project.as_str(), about.branch.as_str(), about.going), ("Login", "api", "login", true));
        assert!(peers.about("m1", "A1").is_none());
        assert_eq!(peers.open_project("m1", "P2").unwrap(), "api");
        assert!(peers.open_project("m1", "P1").is_err());
        // It's not for the page, and out of reach it says nothing.
        assert_eq!(peers.merge(serde_json::json!({ "agents": [] })).get("link"), None);
        peers.offline("m1", "isn't reachable".into(), false);
        assert!(peers.led().is_empty() && peers.open_project("m1", "P2").is_err());
        // An older one doesn't say, which isn't the same as nothing open.
        assert_eq!(peers_with(serde_json::json!({ "agents": [] })).machines()[0].open_projects, None);
    }

    #[test]
    fn a_link_from_before_relays_nothing() {
        let link: Link = serde_json::from_value(serde_json::json!({
            "id": "m1", "name": "Mac", "url": "https://mac:8443", "token": "", "device_id": "", "instance": "i1", "ca": "", "linked_at": 0
        }))
        .unwrap();
        assert!(!link.relay && !link.rules);
    }

    #[test]
    fn answers_never_run_as_pages_here() {
        let served = |t: &str| {
            let (ct, download) = served_as(Some(&HeaderValue::from_str(t).unwrap()));
            (ct.to_str().unwrap().to_string(), download)
        };
        assert_eq!(served("application/json"), ("application/json".into(), false));
        assert_eq!(served("text/plain; charset=utf-8"), ("text/plain; charset=utf-8".into(), false));
        assert_eq!(served("image/png"), ("image/png".into(), false));
        assert_eq!(served("image/svg+xml"), ("image/svg+xml".into(), true));
        assert_eq!(served("text/html; charset=utf-8"), ("application/octet-stream".into(), true));
        assert_eq!(served("TEXT/HTML"), ("application/octet-stream".into(), true));
        assert_eq!(served("application/xhtml+xml"), ("application/octet-stream".into(), true));
        assert!(served_as(None).1);
    }

    #[test]
    fn a_code_says_which_machine_made_it() {
        let pem = |b64: &str| format!("-----BEGIN CERTIFICATE-----\n{b64}\n-----END CERTIFICATE-----\n");
        let ours = crate::auth::ca_der(pem("AAECAwQF").as_bytes()).unwrap();
        let theirs = crate::auth::ca_der(pem("BgcICQoL").as_bytes()).unwrap();
        let check = crate::auth::code_check("ABCDEFGH", &ours);
        assert_eq!(check.len(), crate::auth::CHECK_LEN);
        assert_eq!(check, crate::auth::code_check("ABCDEFGH", &ours));
        assert_ne!(check, crate::auth::code_check("ABCDEFGH", &theirs));
        assert_ne!(check, crate::auth::code_check("ABCDEFGJ", &ours));
        // Exactly one CA: a second one beside it would be trusted too.
        assert!(crate::auth::ca_der(format!("{}{}", pem("AAECAwQF"), pem("BgcICQoL")).as_bytes()).is_none());
        assert!(crate::auth::ca_der(b"not a certificate").is_none());
        assert_eq!(crate::auth::normalize_code("abcd-efgh-jk2m"), "ABCDEFGHJK2M");
    }
}
