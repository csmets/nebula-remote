//! Paired devices. A device pairs once with a short-lived code from
//! `nebula-remote pair` and gets a long-lived random token in a cookie; only
//! the token's hash is stored. `devices.json` is re-read when it changes, so
//! `nebula-remote revoke` takes effect on a running server.

use crate::config::{data_dir, now_ms, write_private};
use crate::groups::safe;
use anyhow::{bail, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::SystemTime;

pub const COOKIE: &str = "nr_device";
pub const CODE_TTL_MS: i64 = 10 * 60 * 1000;
const CODE_ATTEMPTS: u32 = 5;
/// 32 symbols, so a random byte maps on without bias; no I or O.
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// The secret part of a code: 40 bits.
pub const CODE_LEN: usize = 8;
/// A linking code's last group, which says which machine made it: 20 bits.
pub const CHECK_LEN: usize = 4;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub token_hash: String,
    pub created_at: i64,
}

#[derive(Serialize, Deserialize)]
struct Pairing {
    code_hash: String,
    expires_at: i64,
    attempts: u32,
    /// A device moving to another address of this server: it is unpaired
    /// when this code pairs, so the phone doesn't end up notified twice.
    #[serde(default)]
    replaces: Option<String>,
}

pub struct Auth {
    devices_path: PathBuf,
    pairing_path: PathBuf,
    /// Which devices are other machines' servers: an empty file each, named
    /// for the device. Apart from `devices.json`, so noting one can't race a
    /// `nebula-remote revoke` and bring a revoked device back.
    machines_dir: PathBuf,
    /// The projects a linked machine's orchestrators may work in: a folder
    /// for each such device, with an empty file named for each project. A
    /// file each, so the page and the terminal can't undo each other's.
    open_dir: PathBuf,
    cache: Mutex<(Option<SystemTime>, Vec<Device>)>,
}

impl Auth {
    pub fn new() -> Self {
        Self::in_dir(data_dir())
    }

    fn in_dir(dir: PathBuf) -> Self {
        Self {
            devices_path: dir.join("devices.json"),
            pairing_path: dir.join("pairing.json"),
            machines_dir: dir.join("linked-devices"),
            open_dir: dir.join("linked-projects"),
            cache: Mutex::new((None, Vec::new())),
        }
    }

    pub fn devices(&self) -> Vec<Device> {
        let mtime = std::fs::metadata(&self.devices_path)
            .and_then(|m| m.modified())
            .ok();
        let mut cache = self.cache.lock();
        if cache.0 != mtime || mtime.is_none() {
            let devices = std::fs::read(&self.devices_path)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            *cache = (mtime, devices);
        }
        cache.1.clone()
    }

    fn save(&self, devices: &[Device]) -> Result<()> {
        write_private(&self.devices_path, &serde_json::to_vec_pretty(devices)?)
    }

    /// The device a cookie token belongs to.
    pub fn device_for_token(&self, token: &str) -> Option<Device> {
        let hash = sha256_hex(token.as_bytes());
        self.devices().into_iter().find(|d| d.token_hash == hash)
    }

    /// Notes that a device is another machine's server, not a phone or a
    /// browser. It stays one until it's unpaired.
    pub fn mark_machine(&self, device: &Device) -> Result<()> {
        let _one_at_a_time = self.cache.lock();
        if self.is_machine(&device.id) {
            return Ok(());
        }
        write_private(&self.machines_dir.join(&device.id), b"")
    }

    /// Whether a device is another machine's server. When that can't be
    /// read, it is: a machine may do less.
    pub fn is_machine(&self, device_id: &str) -> bool {
        self.machines_dir.join(device_id).try_exists().unwrap_or(true)
    }

    /// The devices that are other machines' servers.
    pub fn machines(&self) -> Vec<Device> {
        self.devices().into_iter().filter(|d| self.is_machine(&d.id)).collect()
    }

    /// Whether a linked machine's orchestrators may work in a project. None
    /// until it's opened to them here; when that can't be read, no.
    pub fn may_work_in(&self, device_id: &str, project: &str) -> bool {
        safe(device_id) && safe(project) && self.open_dir.join(device_id).join(project).is_file()
    }

    /// Every project open to a linked machine, to tell when that changes: the
    /// terminal's commands change it without telling the server.
    pub fn opened(&self) -> Vec<PathBuf> {
        let machines = std::fs::read_dir(&self.open_dir).into_iter().flatten().flatten();
        let mut all: Vec<PathBuf> = machines.flat_map(|m| std::fs::read_dir(m.path()).into_iter().flatten().flatten().map(|p| p.path())).collect();
        all.sort();
        all
    }

    /// Opens a project to a linked machine's orchestrators, or closes it.
    pub fn open_project(&self, device_id: &str, project: &str, open: bool) -> Result<()> {
        if !safe(project) || !self.machines().iter().any(|d| d.id == device_id) {
            bail!("no such linked machine or project");
        }
        let file = self.open_dir.join(device_id).join(project);
        if open {
            return write_private(&file, b"");
        }
        match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Starts a pairing window and returns its code, shaped `XXXX-XXXX`.
    /// With `replaces`, pairing with it unpairs that device. With this
    /// machine's CA, a check group follows (`XXXX-XXXX-YYYY`), so another
    /// machine linking with it can tell it reached this one before it sends
    /// the code anywhere; a phone can pair with it all the same.
    pub fn new_pairing_code(&self, replaces: Option<&str>, root_ca: Option<&[u8]>) -> Result<String> {
        let mut bytes = [0u8; CODE_LEN];
        rand::fill(&mut bytes);
        let code: String = bytes
            .iter()
            .map(|b| CODE_ALPHABET[(*b as usize) % 32] as char)
            .collect();
        let pairing = Pairing {
            code_hash: sha256_hex(code.as_bytes()),
            expires_at: now_ms() + CODE_TTL_MS,
            attempts: 0,
            replaces: replaces.map(str::to_string),
        };
        write_private(&self.pairing_path, &serde_json::to_vec(&pairing)?)?;
        let shown = format!("{}-{}", &code[..4], &code[4..]);
        Ok(match root_ca.and_then(ca_der) {
            Some(ca) => format!("{shown}-{}", code_check(&code, &ca)),
            None => shown,
        })
    }

    /// Trades a pairing code for a new device and its token, and the device
    /// it replaces, if any. A code works once, for ten minutes, and dies
    /// after five wrong guesses.
    pub fn pair(&self, code: &str, name: &str) -> Result<(Device, String, Option<Device>)> {
        let pairing: Pairing = std::fs::read(&self.pairing_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .ok_or_else(|| anyhow::anyhow!("no pairing code is active: make one on that computer (Settings → Machines → Show a code, or `nebula-remote pair`)"))?;
        if now_ms() > pairing.expires_at {
            let _ = std::fs::remove_file(&self.pairing_path);
            bail!("that pairing code expired: make a new one on that computer");
        }
        // A linking code's check group is for the machine linking: the
        // secret is the rest.
        let mut normalized = normalize_code(code);
        if normalized.len() == CODE_LEN + CHECK_LEN {
            normalized.truncate(CODE_LEN);
        }
        if sha256_hex(normalized.as_bytes()) != pairing.code_hash {
            let attempts = pairing.attempts + 1;
            if attempts >= CODE_ATTEMPTS {
                let _ = std::fs::remove_file(&self.pairing_path);
                bail!("wrong code too many times: make a new one on that computer");
            }
            let pairing = Pairing { attempts, ..pairing };
            write_private(&self.pairing_path, &serde_json::to_vec(&pairing)?)?;
            bail!("wrong pairing code");
        }
        let _ = std::fs::remove_file(&self.pairing_path);

        let mut token = [0u8; 32];
        rand::fill(&mut token);
        let token = hex::encode(token);
        let mut id = [0u8; 4];
        rand::fill(&mut id);
        let name = name.trim();
        let device = Device {
            id: hex::encode(id),
            name: if name.is_empty() { "Phone".into() } else { name.chars().take(40).collect() },
            token_hash: sha256_hex(token.as_bytes()),
            created_at: now_ms(),
        };
        let mut devices = self.devices();
        let replaced = pairing
            .replaces
            .and_then(|id| devices.iter().position(|d| d.id == id))
            .map(|i| devices.remove(i));
        devices.push(device.clone());
        self.save(&devices)?;
        Ok((device, token, replaced))
    }

    /// Removes the device whose id starts with `prefix`.
    pub fn revoke(&self, prefix: &str) -> Result<Device> {
        let mut devices = self.devices();
        let matches: Vec<usize> = (0..devices.len())
            .filter(|&i| devices[i].id.starts_with(prefix))
            .collect();
        let [i] = matches[..] else {
            bail!("{} devices match {prefix:?}", matches.len());
        };
        let device = devices.remove(i);
        self.save(&devices)?;
        let _ = std::fs::remove_file(self.machines_dir.join(&device.id));
        if safe(&device.id) {
            let _ = std::fs::remove_dir_all(self.open_dir.join(&device.id));
        }
        Ok(device)
    }
}

/// A code as typed: its letters and digits, upper case.
pub fn normalize_code(code: &str) -> String {
    code.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect()
}

/// A linking code's check group: from its secret and the CA of the machine
/// that made it. A stand-in at that machine's address, with a CA of its
/// own, gets it right one time in a million, and never sees the code.
pub fn code_check(secret: &str, ca_der: &[u8]) -> String {
    let digest = Sha256::new()
        .chain_update(b"nebula-remote linking code\0")
        .chain_update(Sha256::digest(ca_der))
        .chain_update(secret.as_bytes())
        .finalize();
    digest[..CHECK_LEN].iter().map(|b| CODE_ALPHABET[(*b as usize) % 32] as char).collect()
}

/// The certificate in a PEM holding exactly one: a CA to pin.
pub fn ca_der(pem: &[u8]) -> Option<Vec<u8>> {
    use rustls::pki_types::{pem::PemObject, CertificateDer};
    let mut certs = CertificateDer::pem_slice_iter(pem);
    let first = certs.next()?.ok()?;
    certs.next().is_none().then(|| first.to_vec())
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth(name: &str) -> Auth {
        let dir = std::env::temp_dir().join(format!("nebula-remote-auth-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Auth::in_dir(dir)
    }

    fn paired(auth: &Auth, name: &str) -> Device {
        let code = auth.new_pairing_code(None, None).unwrap();
        auth.pair(&code, name).unwrap().0
    }

    #[test]
    fn a_machine_is_one_until_its_unpaired() {
        let auth = auth("machine");
        let phone = paired(&auth, "Phone");
        let desktop = paired(&auth, "desktop (linked)");
        assert!(!auth.is_machine(&desktop.id));

        auth.mark_machine(&desktop).unwrap();
        auth.mark_machine(&desktop).unwrap();
        assert!(auth.is_machine(&desktop.id));
        assert!(!auth.is_machine(&phone.id));

        auth.revoke(&desktop.id).unwrap();
        assert!(!auth.is_machine(&desktop.id));
        assert_eq!(auth.devices().len(), 1);
        let _ = std::fs::remove_dir_all(auth.machines_dir.parent().unwrap());
    }

    #[test]
    fn a_project_is_open_only_to_the_machine_it_was_opened_to() {
        let auth = auth("open");
        let phone = paired(&auth, "Phone");
        let (desktop, laptop) = (paired(&auth, "desktop (linked)"), paired(&auth, "laptop (linked)"));
        auth.mark_machine(&desktop).unwrap();
        auth.mark_machine(&laptop).unwrap();
        assert!(!auth.may_work_in(&desktop.id, "P1"));

        auth.open_project(&desktop.id, "P1", true).unwrap();
        auth.open_project(&desktop.id, "P2", true).unwrap();
        assert!(auth.may_work_in(&desktop.id, "P1"));
        assert!(!auth.may_work_in(&laptop.id, "P1"));
        assert!(!auth.may_work_in(&phone.id, "P1"));
        auth.open_project(&desktop.id, "P1", false).unwrap();
        auth.open_project(&desktop.id, "P1", false).unwrap();
        assert!(!auth.may_work_in(&desktop.id, "P1"));

        // Not a phone, not a device that isn't there, not a path.
        assert!(auth.open_project(&phone.id, "P1", true).is_err());
        assert!(auth.open_project("nope", "P1", true).is_err());
        assert!(auth.open_project(&desktop.id, "../x", true).is_err());
        for path in ["", ".", "..", "../linked-devices", "P2/"] {
            assert!(!auth.may_work_in(&desktop.id, path), "{path:?}");
        }

        // Unpaired, it takes what was open to it along.
        auth.revoke(&desktop.id).unwrap();
        assert!(!auth.may_work_in(&desktop.id, "P2"));
        let _ = std::fs::remove_dir_all(auth.machines_dir.parent().unwrap());
    }
}
