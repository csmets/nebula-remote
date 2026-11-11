//! The HTTPS certificate, issued by mkcert's local CA. The phone trusts that
//! CA once (its root is served at `/ca.crt`), and from then on every cert
//! this machine issues — including a reissue after the LAN address changes.

use anyhow::{bail, Context, Result};
use std::path::PathBuf;
use std::process::Command;

pub struct CertPaths {
    pub cert: PathBuf,
    pub key: PathBuf,
    /// The names the cert was issued for, one per line.
    hosts: PathBuf,
}

impl CertPaths {
    pub fn new() -> Self {
        let dir = crate::config::data_dir().join("certs");
        Self {
            cert: dir.join("cert.pem"),
            key: dir.join("key.pem"),
            hosts: dir.join("hosts.txt"),
        }
    }
}

/// Issues a cert covering `hosts` unless the current one already does.
pub fn ensure(paths: &CertPaths, hosts: &[String]) -> Result<()> {
    let issued = std::fs::read_to_string(&paths.hosts).unwrap_or_default();
    let covered = hosts.iter().all(|h| issued.lines().any(|l| l == h));
    if covered && paths.cert.exists() && paths.key.exists() {
        return Ok(());
    }
    issue(paths, hosts)
}

pub fn issue(paths: &CertPaths, hosts: &[String]) -> Result<()> {
    std::fs::create_dir_all(paths.cert.parent().unwrap())?;
    let status = Command::new("mkcert")
        .arg("-cert-file")
        .arg(&paths.cert)
        .arg("-key-file")
        .arg(&paths.key)
        .args(hosts)
        .status()
        .context("running mkcert (is it installed?)")?;
    if !status.success() {
        bail!("mkcert failed: {status}");
    }
    std::fs::write(&paths.hosts, hosts.join("\n") + "\n")?;
    tracing::info!(hosts = %hosts.join(" "), "issued HTTPS certificate");
    Ok(())
}

/// mkcert's root certificate — public, safe to hand to any device.
/// (Its key, `rootCA-key.pem` beside it, never leaves this machine.)
pub fn root_ca() -> Result<Vec<u8>> {
    let out = Command::new("mkcert").arg("-CAROOT").output()?;
    let dir = PathBuf::from(String::from_utf8(out.stdout)?.trim());
    Ok(std::fs::read(dir.join("rootCA.pem"))?)
}
