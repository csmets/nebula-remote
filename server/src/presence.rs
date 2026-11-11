//! Whether you're at the PC, so a notification can wait until you've walked
//! away: keyboard and mouse idle time from the compositor (Wayland's
//! `ext-idle-notify`), and omarchy's lock screen.

use anyhow::{bail, Context, Result};
use parking_lot::Mutex;
use serde::Serialize;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{
    Event as IdleEvent, ExtIdleNotificationV1,
};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;

/// The compositor says "idle" this long after the last input, so the idle
/// time is backdated by it.
const IDLE_STEP: Duration = Duration::from_secs(10);
/// How long to wait before looking for the compositor again.
const RETRY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Desk {
    Here,
    Away,
    /// No compositor to ask (not logged in, or not Wayland).
    Unknown,
}

#[derive(Default)]
struct Input {
    watching: bool,
    idle_since: Option<Instant>,
}

#[derive(Default)]
pub struct Presence {
    input: Arc<Mutex<Input>>,
}

impl Presence {
    /// Starts watching the compositor on a thread of its own, reconnecting
    /// when it restarts (a log out and back in).
    pub fn start() -> Arc<Self> {
        let presence = Arc::new(Self::default());
        let input = presence.input.clone();
        let spawned = std::thread::Builder::new().name("idle-watch".into()).spawn(move || {
            let mut last_error = String::new();
            loop {
                if let Err(e) = watch(&input) {
                    let e = format!("{e:#}");
                    if e != last_error {
                        tracing::info!(error = %e, "can't see keyboard and mouse activity; notifications won't wait for you to leave the PC");
                        last_error = e;
                    }
                }
                *input.lock() = Input::default();
                std::thread::sleep(RETRY);
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "couldn't start the idle watcher");
        }
        presence
    }

    /// Here, unless there's been no input for `away_after` or the screen is
    /// locked.
    pub async fn desk(&self, away_after: Duration) -> Desk {
        let idle_for = {
            let input = self.input.lock();
            if !input.watching {
                return Desk::Unknown;
            }
            input.idle_since.map(|since| since.elapsed())
        };
        if idle_for.is_some_and(|idle| idle >= away_after) || locked().await {
            Desk::Away
        } else {
            Desk::Here
        }
    }
}

/// Runs until the compositor goes away.
fn watch(input: &Arc<Mutex<Input>>) -> Result<()> {
    let conn = connect()?;
    let (globals, mut queue) = registry_queue_init::<Watch>(&conn)?;
    let qh = queue.handle();
    let seat: WlSeat = globals.bind(&qh, 1..=1, ())?;
    let notifier: ExtIdleNotifierV1 = globals
        .bind(&qh, 1..=2, ())
        .context("the compositor doesn't report idle time")?;
    let ms = IDLE_STEP.as_millis() as u32;
    // Version 2 counts input alone, so a video playing in a browser tab
    // (an idle inhibitor) doesn't keep you "at the PC" while you're out.
    let _notification = if notifier.version() >= 2 {
        notifier.get_input_idle_notification(ms, &seat, &qh, ())
    } else {
        notifier.get_idle_notification(ms, &seat, &qh, ())
    };
    input.lock().watching = true;
    tracing::info!(version = notifier.version(), "watching keyboard and mouse activity");
    let mut state = Watch { input: input.clone() };
    loop {
        queue.blocking_dispatch(&mut state)?;
    }
}

/// `$WAYLAND_DISPLAY`, else the socket in the runtime dir — the service can
/// start before the session exports its environment.
fn connect() -> Result<Connection> {
    if let Ok(conn) = Connection::connect_to_env() {
        return Ok(conn);
    }
    let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").context("no XDG_RUNTIME_DIR")?);
    for entry in std::fs::read_dir(&dir)?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("wayland-") && !name.ends_with(".lock") {
            if let Ok(stream) = UnixStream::connect(entry.path()) {
                return Ok(Connection::from_socket(stream)?);
            }
        }
    }
    bail!("no Wayland compositor is running")
}

/// omarchy's lock screen. Elsewhere there's no `omarchy-shell` to ask, and
/// the screen counts as unlocked.
async fn locked() -> bool {
    let ask = tokio::process::Command::new("omarchy-shell")
        .args(["lock", "isLocked"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    matches!(
        tokio::time::timeout(Duration::from_secs(2), ask).await,
        Ok(Ok(out)) if out.stdout.trim_ascii() == b"true"
    )
}

struct Watch {
    input: Arc<Mutex<Input>>,
}

impl Dispatch<WlRegistry, GlobalListContents> for Watch {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(Watch: ignore WlSeat);
delegate_noop!(Watch: ExtIdleNotifierV1);

impl Dispatch<ExtIdleNotificationV1, ()> for Watch {
    fn event(state: &mut Self, _: &ExtIdleNotificationV1, event: IdleEvent, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let mut input = state.input.lock();
        match event {
            IdleEvent::Idled => {
                input.idle_since = Some(Instant::now().checked_sub(IDLE_STEP).unwrap_or_else(Instant::now));
            }
            IdleEvent::Resumed => input.idle_since = None,
            _ => {}
        }
    }
}
