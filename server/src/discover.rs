//! Finding other machines running nebula-remote, so linking one is a tap
//! and a code instead of typing its address. On the LAN each server
//! announces itself over mDNS (`_nebula-remote._tcp`), on its LAN address
//! only, and listens for the others. Tailscale carries no multicast, so the
//! tailnet's computers are asked directly (`/api/hello` on 8443), when the
//! page asks and at most once a minute.
//!
//! Finding a machine grants nothing: linking it still takes a pairing code
//! from it. A linked machine that turns up at a new address (DHCP gave it
//! another) is followed there; its pinned CA says it's the same one.

use crate::peers::Peers;
use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent, ServiceInfo};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const SERVICE: &str = "_nebula-remote._tcp.local.";
const DEFAULT_PORT: u16 = 8443;
/// How long the tailnet's answers are kept before it's asked again.
const TAILNET_FRESH: Duration = Duration::from_secs(60);
/// How long a tailnet computer gets to answer.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Another machine running nebula-remote, as found.
#[derive(Clone, Debug, Serialize)]
pub struct Nearby {
    /// Its server's own id.
    pub instance: String,
    pub name: String,
    /// What to link it by: `https://ip:port`.
    pub url: String,
    pub via: Via,
    /// What it says its CA's fingerprint is, to compare.
    pub fingerprint: String,
    /// Its id here, when it's linked already.
    pub linked: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    Lan,
    Tailnet,
}

/// What `/api/hello` says, to anyone: enough to list a machine, nothing
/// that gets in.
#[derive(Clone, Serialize, Deserialize)]
pub struct Hello {
    pub app: String,
    pub name: String,
    pub instance: String,
    pub fingerprint: String,
}

impl Hello {
    pub fn of_this_machine(root_ca: &[u8]) -> Self {
        Self {
            app: "nebula-remote".into(),
            name: crate::config::machine_name(),
            instance: crate::config::instance_id(),
            fingerprint: crate::peers::own_fingerprint(root_ca),
        }
    }
}

pub struct Discovery {
    peers: Arc<Peers>,
    /// This server on the LAN: `https://ip:port`.
    pub url: String,
    instance: String,
    /// What mDNS found, by its full service name.
    lan: RwLock<HashMap<String, Nearby>>,
    /// What the tailnet answered, and when it was asked.
    tailnet: Mutex<(Option<Instant>, Vec<Nearby>)>,
    asking: tokio::sync::Mutex<()>,
    /// The announcement, and its full name to take it back with.
    mdns: Option<(ServiceDaemon, String)>,
}

impl Discovery {
    /// Announces this server on the LAN and starts listening for others.
    /// Without mDNS (no multicast), it carries on with the tailnet only.
    pub fn start(ip: IpAddr, port: u16, hello: &Hello, peers: Arc<Peers>) -> Arc<Self> {
        // Listening everywhere (`--host 0.0.0.0`): it's found by its LAN address.
        let ip = match ip.is_unspecified() {
            true => crate::config::lan_ip().ok().unwrap_or(ip),
            false => ip,
        };
        let url = format!("https://{}", std::net::SocketAddr::new(ip, port));
        let mdns = match announce(ip, port, hello) {
            Ok(mdns) => Some(mdns),
            Err(e) => {
                tracing::warn!(error = %e, "can't announce this machine on the LAN: other machines won't find it there");
                None
            }
        };
        let browse = mdns.as_ref().map(|(m, _)| m.browse(SERVICE));
        let this = Arc::new(Self {
            peers,
            url,
            instance: hello.instance.clone(),
            lan: Default::default(),
            tailnet: Mutex::new((None, Vec::new())),
            asking: Default::default(),
            mdns,
        });
        match browse {
            Some(Ok(events)) => {
                let found = this.clone();
                // Following a linked machine that moved starts a task.
                let runtime = tokio::runtime::Handle::current();
                std::thread::Builder::new()
                    .name("mdns-browse".into())
                    .spawn(move || {
                        let _runtime = runtime.enter();
                        while let Ok(event) = events.recv() {
                            found.on_event(event);
                        }
                    })
                    .expect("spawning the mDNS listener");
            }
            Some(Err(e)) => tracing::warn!(error = %e, "can't look for other machines on the LAN"),
            None => {}
        }
        this
    }

    /// Takes the announcement back, so other machines drop this one at
    /// once rather than when their caches run out.
    pub fn stop(&self) {
        let Some((mdns, fullname)) = &self.mdns else { return };
        if let Ok(done) = mdns.unregister(fullname) {
            let _ = done.recv_timeout(Duration::from_secs(1));
        }
        if let Ok(done) = mdns.shutdown() {
            let _ = done.recv_timeout(Duration::from_secs(1));
        }
    }

    fn on_event(&self, event: ServiceEvent) {
        match event {
            ServiceEvent::ServiceResolved(service) => {
                let txt = |k: &str| service.get_property_val_str(k).map(str::to_string);
                let (Some(instance), Some(name)) = (txt("instance"), txt("name")) else { return };
                if instance == self.instance {
                    return;
                }
                // IPv4 first: the certificate names the LAN's IPv4 address.
                let mut addrs: Vec<IpAddr> = service.get_addresses().iter().map(|a| a.to_ip_addr()).collect();
                addrs.sort_by_key(|a| (!a.is_ipv4(), a.is_loopback()));
                let Some(ip) = addrs.first() else { return };
                let url = format!("https://{}", std::net::SocketAddr::new(*ip, service.port));
                let found = Nearby {
                    instance,
                    name,
                    url,
                    via: Via::Lan,
                    fingerprint: txt("fp").unwrap_or_default(),
                    linked: None,
                };
                let fresh = self.lan.read().get(&service.fullname).map(|n| (&n.url, &n.name)) != Some((&found.url, &found.name));
                if fresh {
                    tracing::info!(machine = %found.name, url = %found.url, "found a machine on the LAN");
                }
                self.peers.seen_at(&found.instance, &found.url);
                self.lan.write().insert(service.fullname.clone(), found);
            }
            ServiceEvent::ServiceRemoved(_, fullname) => {
                if let Some(gone) = self.lan.write().remove(&fullname) {
                    tracing::info!(machine = %gone.name, "a machine left the LAN");
                }
            }
            _ => {}
        }
    }

    /// Every machine found, once each (on the LAN if it's there, else the
    /// tailnet), named by what's linked already. `fresh`: ask the tailnet
    /// again now.
    pub async fn nearby(&self, fresh: bool) -> Vec<Nearby> {
        self.ask_tailnet(fresh).await;
        let mut all: Vec<Nearby> = self.lan.read().values().cloned().collect();
        for t in self.tailnet.lock().1.iter() {
            if !all.iter().any(|n| n.instance == t.instance) {
                all.push(t.clone());
            }
        }
        for n in &mut all {
            n.linked = self.peers.linked_instance(&n.instance);
        }
        all.sort_by(|a, b| a.linked.is_some().cmp(&b.linked.is_some()).then_with(|| a.name.cmp(&b.name)).then_with(|| a.url.cmp(&b.url)));
        all
    }

    /// Asks each online computer on the tailnet that could run
    /// nebula-remote whether it does.
    async fn ask_tailnet(&self, fresh: bool) {
        let _one = self.asking.lock().await;
        if let (Some(at), _) = &*self.tailnet.lock() {
            if !fresh && at.elapsed() < TAILNET_FRESH {
                return;
            }
        }
        let candidates = tailnet_peers().await;
        let client = match reqwest::Client::builder()
            .tls_danger_accept_invalid_certs(true)
            .timeout(PROBE_TIMEOUT)
            .connect_timeout(PROBE_TIMEOUT)
            .build()
        {
            Ok(c) => c,
            Err(_) => return,
        };
        let mut asks = tokio::task::JoinSet::new();
        for ip in candidates {
            let client = client.clone();
            asks.spawn(async move {
                let url = format!("https://{}", std::net::SocketAddr::new(ip, DEFAULT_PORT));
                let hello = hello_at(&client, &url).await?;
                Some((url, hello))
            });
        }
        let mut found = Vec::new();
        while let Some(answer) = asks.join_next().await {
            let Ok(Some((url, hello))) = answer else { continue };
            if hello.instance == self.instance {
                continue;
            }
            self.peers.seen_at(&hello.instance, &url);
            found.push(Nearby {
                instance: hello.instance,
                name: hello.name,
                url,
                via: Via::Tailnet,
                fingerprint: hello.fingerprint,
                linked: None,
            });
        }
        *self.tailnet.lock() = (Some(Instant::now()), found);
    }
}

/// What a nebula-remote at `url` says it is; `None` if it isn't one.
pub async fn hello_at(client: &reqwest::Client, url: &str) -> Option<Hello> {
    let res = client.get(format!("{url}/api/hello")).send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    let hello: Hello = serde_json::from_slice(&res.bytes().await.ok()?).ok()?;
    (hello.app == "nebula-remote" && !hello.instance.is_empty()).then_some(hello)
}

/// The tailnet's online computers that could run nebula-remote (not
/// phones), by their IPv4 address.
async fn tailnet_peers() -> Vec<IpAddr> {
    let run = tokio::process::Command::new("tailscale")
        .args(["status", "--json"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(5), run).await else { return Vec::new() };
    if !out.status.success() {
        return Vec::new();
    }
    peers_in_status(&out.stdout)
}

fn peers_in_status(json: &[u8]) -> Vec<IpAddr> {
    let Ok(status) = serde_json::from_slice::<serde_json::Value>(json) else { return Vec::new() };
    if status["BackendState"] != "Running" {
        return Vec::new();
    }
    let Some(peers) = status["Peer"].as_object() else { return Vec::new() };
    peers
        .values()
        .filter(|p| p["Online"].as_bool() == Some(true))
        .filter(|p| !matches!(p["OS"].as_str(), Some("android" | "iOS" | "tvOS")))
        .filter_map(|p| {
            p["TailscaleIPs"]
                .as_array()?
                .iter()
                .filter_map(|ip| ip.as_str()?.parse::<IpAddr>().ok())
                .find(IpAddr::is_ipv4)
        })
        .collect()
}

/// Announces this server on the interface its address is on, and only
/// there: never a docker bridge or the tailnet.
fn announce(ip: IpAddr, port: u16, hello: &Hello) -> anyhow::Result<(ServiceDaemon, String)> {
    let mdns = ServiceDaemon::new()?;
    mdns.disable_interface(IfKind::All)?;
    mdns.enable_interface(IfKind::Addr(ip))?;
    // Unique on the network, whatever the machines are called; people see
    // the `name` in its TXT record.
    let id = format!("nebula-remote-{}", hello.instance);
    let properties = [
        ("v", "1"),
        ("instance", hello.instance.as_str()),
        ("name", hello.name.as_str()),
        ("fp", hello.fingerprint.as_str()),
    ];
    let service = ServiceInfo::new(SERVICE, &id, &format!("{id}.local."), ip, port, &properties[..])?;
    let fullname = service.get_fullname().to_string();
    mdns.register(service)?;
    tracing::info!(%ip, port, "announcing this machine on the LAN");
    Ok((mdns, fullname))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailnet_status() {
        let json = br#"{
            "BackendState": "Running",
            "Peer": {
                "a": { "Online": true, "OS": "macOS", "TailscaleIPs": ["fd7a::1", "100.64.0.2"] },
                "b": { "Online": true, "OS": "android", "TailscaleIPs": ["100.64.0.3"] },
                "c": { "Online": false, "OS": "linux", "TailscaleIPs": ["100.64.0.4"] }
            }
        }"#;
        assert_eq!(peers_in_status(json), vec!["100.64.0.2".parse::<IpAddr>().unwrap()]);
        assert!(peers_in_status(br#"{"BackendState":"Stopped","Peer":{}}"#).is_empty());
    }
}
