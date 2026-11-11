//! Web Push to paired phones. The VAPID key is made on first run and kept
//! in the data dir; subscriptions are kept per device, and one the push
//! service says is gone (404/410) is dropped.

use crate::config::{data_dir, write_private};
use anyhow::{Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use nebula_core::AgentStatus;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use web_push::{
    ContentEncoding, PartialVapidSignatureBuilder, SubscriptionInfo, Urgency,
    VapidSignatureBuilder, WebPushMessageBuilder,
};

/// Whether a status change is worth a phone notification: a dialog or
/// question is waiting, or a turn the agent was working on has ended.
pub fn worth_notifying(from: Option<AgentStatus>, to: AgentStatus) -> bool {
    match to {
        AgentStatus::NeedsFeedback => from != Some(AgentStatus::NeedsFeedback),
        AgentStatus::Finished => from == Some(AgentStatus::Running),
        _ => false,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Subscription {
    pub device_id: String,
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

/// What the service worker turns into a notification.
#[derive(Debug, Serialize)]
pub struct Payload {
    pub title: String,
    pub body: String,
    /// The page a tap opens.
    pub url: String,
    /// Notifications with the same tag replace each other.
    pub tag: String,
    pub urgent: bool,
}

pub struct Notifier {
    vapid: PartialVapidSignatureBuilder,
    pub public_key: String,
    subs_path: PathBuf,
    subs: Mutex<Vec<Subscription>>,
    http: reqwest::Client,
}

impl Notifier {
    pub fn load() -> Result<Self> {
        let dir = data_dir();
        let key_path = dir.join("vapid.key");
        let key = match std::fs::read_to_string(&key_path) {
            Ok(key) => key.trim().to_string(),
            Err(_) => {
                let key = new_vapid_key();
                write_private(&key_path, key.as_bytes())?;
                key
            }
        };
        let vapid = VapidSignatureBuilder::from_base64_no_sub(&key)
            .context("vapid.key is not a P-256 private key")?;
        let public_key = URL_SAFE_NO_PAD.encode(vapid.get_public_key());
        let subs_path = dir.join("push.json");
        let subs = std::fs::read(&subs_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Ok(Self {
            vapid,
            public_key,
            subs_path,
            subs: Mutex::new(subs),
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .build()?,
        })
    }

    pub fn subscribe(&self, sub: Subscription) -> Result<()> {
        let mut subs = self.subs.lock();
        subs.retain(|s| s.endpoint != sub.endpoint);
        subs.push(sub);
        self.save(&subs)
    }

    pub fn unsubscribe(&self, endpoint: &str) -> Result<()> {
        let mut subs = self.subs.lock();
        subs.retain(|s| s.endpoint != endpoint);
        self.save(&subs)
    }

    /// Drops every subscription of an unpaired device.
    pub fn forget_device(&self, device_id: &str) -> Result<()> {
        let mut subs = self.subs.lock();
        subs.retain(|s| s.device_id != device_id);
        self.save(&subs)
    }

    fn save(&self, subs: &[Subscription]) -> Result<()> {
        write_private(&self.subs_path, &serde_json::to_vec_pretty(subs)?)
    }

    /// Sends to every subscription of a still-paired device (`only`: of that
    /// one device).
    pub async fn send(&self, payload: &Payload, paired: &[String], only: Option<&str>) {
        let targets: Vec<Subscription> = self
            .subs
            .lock()
            .iter()
            .filter(|s| paired.contains(&s.device_id))
            .filter(|s| only.is_none_or(|d| d == s.device_id))
            .cloned()
            .collect();
        let body = match serde_json::to_vec(payload) {
            Ok(body) => body,
            Err(_) => return,
        };
        for sub in targets {
            match self.push(&sub, &body, payload.urgent).await {
                Ok(()) => {}
                Err(PushError::Gone) => {
                    tracing::info!(device = %sub.device_id, "push subscription expired; dropping it");
                    let _ = self.unsubscribe(&sub.endpoint);
                }
                Err(PushError::Other(e)) => {
                    tracing::warn!(device = %sub.device_id, error = %e, "push failed");
                }
            }
        }
    }

    async fn push(&self, sub: &Subscription, body: &[u8], urgent: bool) -> Result<(), PushError> {
        let info = SubscriptionInfo::new(sub.endpoint.as_str(), sub.p256dh.as_str(), sub.auth.as_str());
        let mut signature = self.vapid.clone().add_sub_info(&info);
        signature.add_claim("sub", "mailto:nebula-remote@localhost.invalid");
        let mut builder = WebPushMessageBuilder::new(&info);
        builder.set_vapid_signature(signature.build().map_err(other)?);
        builder.set_payload(ContentEncoding::Aes128Gcm, body);
        builder.set_ttl(60 * 60);
        builder.set_urgency(if urgent { Urgency::High } else { Urgency::Normal });
        let message = builder.build().map_err(other)?;

        let mut request = self
            .http
            .post(message.endpoint.to_string())
            .header("TTL", message.ttl.to_string());
        if let Some(urgency) = message.urgency {
            request = request.header("Urgency", urgency.to_string());
        }
        if let Some(payload) = message.payload {
            request = request
                .header("Content-Encoding", payload.content_encoding.to_str())
                .header("Content-Type", "application/octet-stream");
            for (name, value) in payload.crypto_headers {
                request = request.header(name, value);
            }
            request = request.body(payload.content);
        }
        let response = request.send().await.map_err(other)?;
        match response.status().as_u16() {
            200..=299 => Ok(()),
            404 | 410 => Err(PushError::Gone),
            code => {
                let text = response.text().await.unwrap_or_default();
                Err(PushError::Other(anyhow::anyhow!("push service answered {code}: {text}")))
            }
        }
    }
}

enum PushError {
    Gone,
    Other(anyhow::Error),
}

fn other(e: impl std::fmt::Display) -> PushError {
    PushError::Other(anyhow::anyhow!("{e}"))
}

/// A random P-256 private key, base64url. Almost every 32 random bytes is
/// one; the rest are rejected by the key parser and redrawn.
fn new_vapid_key() -> String {
    loop {
        let mut bytes = [0u8; 32];
        rand::fill(&mut bytes);
        let key = URL_SAFE_NO_PAD.encode(bytes);
        if VapidSignatureBuilder::from_base64_no_sub(&key).is_ok() {
            return key;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use AgentStatus::*;

    #[test]
    fn notifies_on_feedback_and_finished_turns_only() {
        assert!(worth_notifying(Some(Running), NeedsFeedback));
        assert!(worth_notifying(Some(Running), Finished));
        assert!(!worth_notifying(Some(NeedsFeedback), NeedsFeedback));
        // A session that was never running (fresh, resumed idle) isn't news.
        assert!(!worth_notifying(Some(Fresh), Finished));
        assert!(!worth_notifying(None, Finished));
        assert!(!worth_notifying(Some(Finished), Running));
        assert!(!worth_notifying(Some(Running), Terminated));
    }
}
