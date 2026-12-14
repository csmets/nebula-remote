//! The map page's server side: where each project sits on the map and the
//! labels it's filtered by, kept here so every screen shows the same
//! arrangement, and opening a worktree or one of its files in the editor on
//! the PC.

use crate::config::{data_dir, write_private};
use crate::screen::Conflict;
use anyhow::{Context, Result};
use serde_json::{Map, Value};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;

/// The most a saved layout may weigh.
const MAX_LAYOUT_BYTES: usize = 256 * 1024;

fn layout_path() -> PathBuf {
    data_dir().join("map.json")
}

/// The saved layout, or an empty one.
pub fn layout() -> Value {
    std::fs::read(layout_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Default::default()))
}

/// Updates the saved layout: each top-level key sent replaces the saved
/// one, and the rest stay. So a screen saving where projects sit leaves the
/// labels another screen set, and the other way round. Its shape is
/// otherwise the web app's business; the server only keeps it to a JSON
/// object of sane size.
pub fn save_layout(update: &Value) -> Result<()> {
    static SAVING: Mutex<()> = Mutex::new(());
    let Some(update) = update.as_object() else {
        return Err(Conflict("the layout must be a JSON object".into()).into());
    };
    let _saving = SAVING.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = serde_json::to_vec(&merged(layout(), update))?;
    if bytes.len() > MAX_LAYOUT_BYTES {
        return Err(Conflict("the layout is too big".into()).into());
    }
    write_private(&layout_path(), &bytes)
}

fn merged(saved: Value, update: &Map<String, Value>) -> Value {
    let mut out = match saved {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    for (key, value) in update {
        out.insert(key.clone(), value.clone());
    }
    Value::Object(out)
}

/// Opens the worktree in the editor, at `file` (relative to the worktree)
/// and `line` when given. The editor is `$NEBULA_REMOTE_EDITOR`, else Zed.
/// It's started with the service's environment, which systemd shares with
/// the desktop session (Wayland, Hyprland), so its window opens there.
pub async fn open_in_editor(root: &Path, file: Option<&str>, line: Option<u32>) -> Result<()> {
    let mut args: Vec<OsString> = vec![root.into()];
    if let Some(file) = file {
        args.push(target(root, file, line)?.into());
    }
    let editor = editor().context("no editor found: install Zed, or set NEBULA_REMOTE_EDITOR")?;
    let mut child = tokio::process::Command::new(&editor)
        .args(&args)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("starting {}", editor.display()))?;
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

/// `root/file`, or `root/file:line`, for a relative path that stays inside
/// the worktree.
fn target(root: &Path, file: &str, line: Option<u32>) -> Result<String> {
    let rel = Path::new(file);
    let inside = !file.is_empty()
        && rel.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if !inside {
        return Err(Conflict(format!("{file:?} isn't a path inside the worktree")).into());
    }
    let path = root.join(rel).display().to_string();
    Ok(match line {
        Some(line) if line > 0 => format!("{path}:{line}"),
        _ => path,
    })
}

fn editor() -> Option<PathBuf> {
    if let Some(cmd) = std::env::var_os("NEBULA_REMOTE_EDITOR").filter(|c| !c.is_empty()) {
        return Some(cmd.into());
    }
    // Arch packages Zed's CLI as `zeditor`; elsewhere it's `zed`.
    ["zeditor", "zed"].into_iter().find_map(on_path)
}

fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_keeps_the_keys_not_sent() {
        let saved = serde_json::json!({ "version": 1, "projects": { "a": { "x": 1, "y": 2 } }, "labels": { "a": ["work"] } });
        let update = serde_json::json!({ "version": 1, "projects": { "a": { "x": 5, "y": 6 } } });
        assert_eq!(
            merged(saved, update.as_object().unwrap()),
            serde_json::json!({ "version": 1, "projects": { "a": { "x": 5, "y": 6 } }, "labels": { "a": ["work"] } }),
        );
        let fresh = serde_json::json!({ "labels": { "b": ["home"] } });
        assert_eq!(merged(Value::Null, fresh.as_object().unwrap()), fresh);
    }

    #[test]
    fn targets_stay_inside_the_worktree() {
        let root = Path::new("/w");
        assert_eq!(target(root, "src/lib.rs", Some(12)).unwrap(), "/w/src/lib.rs:12");
        assert_eq!(target(root, "./README.md", None).unwrap(), "/w/./README.md");
        assert_eq!(target(root, "a.rs", Some(0)).unwrap(), "/w/a.rs");
        for bad in ["../etc/passwd", "/etc/passwd", "src/../../x", ""] {
            assert!(target(root, bad, None).is_err(), "{bad}");
        }
    }
}
