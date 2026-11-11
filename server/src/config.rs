use anyhow::{Context, Result};
use std::net::{IpAddr, UdpSocket};
use std::path::{Path, PathBuf};

/// Where keys, paired devices and push subscriptions live:
/// `$NEBULA_REMOTE_DATA`, else `$XDG_DATA_HOME/nebula-remote`.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("NEBULA_REMOTE_DATA") {
        return dir.into();
    }
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share"));
    base.join("nebula-remote")
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

/// The address of the interface the default route leaves by — the one the
/// phone reaches over Wi-Fi. Connecting a UDP socket sends nothing.
pub fn lan_ip() -> Result<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.connect("192.0.2.1:9")?;
    Ok(socket.local_addr()?.ip())
}

/// This machine on a tailnet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tailnet {
    pub ip: IpAddr,
    /// Its MagicDNS name (`pc.tail1234.ts.net`), when MagicDNS is on.
    pub name: Option<String>,
}

impl Tailnet {
    /// The name the phone uses, else the address.
    pub fn host(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.ip.to_string())
    }
}

/// This machine's tailnet address, when Tailscale is installed and up.
pub async fn tailnet() -> Option<Tailnet> {
    let run = tokio::process::Command::new("tailscale")
        .args(["status", "--json"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(std::time::Duration::from_secs(5), run).await.ok()?.ok()?;
    if !out.status.success() {
        return None;
    }
    let status: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    if status["BackendState"] != "Running" {
        return None;
    }
    let ip = status["Self"]["TailscaleIPs"]
        .as_array()?
        .iter()
        .filter_map(|ip| ip.as_str()?.parse::<IpAddr>().ok())
        .find(IpAddr::is_ipv4)?;
    let name = status["Self"]["DNSName"]
        .as_str()
        .map(|n| n.trim_end_matches('.').to_string())
        .filter(|n| !n.is_empty());
    Some(Tailnet { ip, name })
}

pub fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname")
        .map(|h| h.trim().to_string())
        .unwrap_or_default()
}

/// Writes through a temp file and a rename, readable by this user only.
pub fn write_private(path: &Path, contents: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let dir = path.parent().context("path has no parent")?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let tmp = path.with_extension("tmp");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(contents)?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub fn now_ms() -> i64 {
    nebula_core::clock::now_ms()
}
