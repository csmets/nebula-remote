//! Notification preferences, set from the phone's Settings and kept in the
//! data dir.

use crate::config::{data_dir, write_private};
use anyhow::{bail, Result};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Hold notifications while you're at the PC, and send what still
    /// stands once you leave it.
    pub quiet_at_desk: bool,
    /// Minutes without keyboard or mouse input that count as away.
    pub away_after_mins: u32,
    /// Projects whose sessions never notify.
    pub muted_projects: BTreeSet<String>,
    /// Say out loud, while you're at the PC, when a session needs you or
    /// finishes a turn you weren't watching.
    pub speak_at_desk: bool,
    /// Read the orchestrator's answer aloud when you spoke to it.
    pub speak_replies: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            quiet_at_desk: true,
            away_after_mins: 2,
            muted_projects: BTreeSet::new(),
            speak_at_desk: true,
            speak_replies: true,
        }
    }
}

impl Prefs {
    pub fn away_after(&self) -> Duration {
        Duration::from_secs(u64::from(self.away_after_mins) * 60)
    }
}

pub struct PrefsStore {
    path: PathBuf,
    prefs: RwLock<Prefs>,
}

impl PrefsStore {
    pub fn load() -> Self {
        let path = data_dir().join("prefs.json");
        let prefs = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self { path, prefs: RwLock::new(prefs) }
    }

    pub fn get(&self) -> Prefs {
        self.prefs.read().clone()
    }

    pub fn set(&self, prefs: Prefs) -> Result<()> {
        if !(1..=60).contains(&prefs.away_after_mins) {
            bail!("away_after_mins must be 1–60");
        }
        write_private(&self.path, &serde_json::to_vec_pretty(&prefs)?)?;
        *self.prefs.write() = prefs;
        Ok(())
    }
}
