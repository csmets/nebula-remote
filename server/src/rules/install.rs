//! The rules' hooks in Claude Code's user settings (`~/.claude/settings.json`,
//! or `$CLAUDE_CONFIG_DIR/settings.json`), the one place every Claude session
//! reads, whatever worktree it starts in. They're put there when a project
//! first gets a rule, and cost nothing in a project without any: the hook
//! looks at nebula-remote's rules folder and stops there.
//!
//! The file is the user's: it's read and rewritten with every other key as
//! it was, in the same order, and left alone when it isn't plain JSON.
//! Only the entries whose command runs `nebula-remote … rules hook` are
//! nebula-remote's, and only those are ever changed or taken out, along with
//! the permission to run `rules report` and `rules show` without a prompt.

use super::hook::installed_binary;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// The events hooked, the word after `rules hook`, and how long Claude Code
/// gives the hook (seconds): reading a big worktree's code takes a moment.
const EVENTS: [(&str, &str, u64); 3] = [("SessionStart", "start", 30), ("UserPromptSubmit", "prompt", 30), ("Stop", "stop", 60)];

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// Both hooks are in, and run this nebula-remote.
    pub installed: bool,
    /// The settings file, `~` for the home folder.
    pub settings: String,
    pub error: Option<String>,
}

pub fn settings_path() -> PathBuf {
    let dir = match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => nebula_core::env::home_dir().unwrap_or_default().join(".claude"),
    };
    dir.join("settings.json")
}

/// The nebula-remote the hooks run: the one `make install-service` links
/// into `~/.local/bin`, which outlives a build in a worktree, else this one.
fn binary() -> Result<String> {
    let path = match installed_binary() {
        Some(path) => path,
        None => std::env::current_exe().context("finding nebula-remote's own binary")?,
    };
    let path = path.to_str().context("nebula-remote's path isn't UTF-8")?.trim_end_matches(" (deleted)").to_string();
    if path.chars().any(|c| c.is_whitespace() || "'\"\\$`".contains(c)) {
        bail!("nebula-remote's path ({path}) has a space or quote in it, which a hook command can't hold");
    }
    Ok(path)
}

/// The hook's shell command. A binary that's gone (uninstalled) does nothing,
/// rather than fail every prompt. Nor may one that fails: an older build
/// without `rules hook` exits 2, which Claude Code takes as "block", and
/// would refuse every prompt and never let a turn end.
fn command(bin: &str, word: &str) -> String {
    format!("[ -x {bin} ] || exit 0; {bin} rules hook {word} || true")
}

fn is_ours(command: &str) -> bool {
    command.contains("nebula-remote") && command.contains(" rules hook ")
}

/// The commands agents may run without asking: the names they're told to use.
fn allowed(bin: &str) -> Vec<String> {
    let mut out = vec!["Bash(nebula-remote rules report:*)".to_string(), "Bash(nebula-remote rules show:*)".to_string()];
    if bin != "nebula-remote" {
        out.push(format!("Bash({bin} rules report:*)"));
        out.push(format!("Bash({bin} rules show:*)"));
    }
    out
}

fn is_our_permission(rule: &str) -> bool {
    rule.starts_with("Bash(") && rule.contains("nebula-remote") && (rule.contains(" rules report:") || rule.contains(" rules show:"))
}

/// Whether the hooks are in, as they should be.
pub fn status() -> Status {
    let path = settings_path();
    let shown = shown(&path);
    match binary().and_then(|bin| Ok((read(&path)?, bin))) {
        Ok((settings, bin)) => Status { installed: !put(&mut settings.clone(), &bin), settings: shown, error: None },
        Err(e) => Status { installed: false, settings: shown, error: Some(format!("{e:#}")) },
    }
}

/// Puts the hooks in, or brings them up to date. True when the file changed.
pub fn ensure() -> Result<bool> {
    ensure_at(&settings_path(), &binary()?)
}

/// Takes the hooks out. True when the file changed.
pub fn remove() -> Result<bool> {
    remove_at(&settings_path())
}

fn ensure_at(path: &Path, bin: &str) -> Result<bool> {
    let mut settings = read(path)?;
    if !put(&mut settings, bin) {
        return Ok(false);
    }
    write(path, &settings)?;
    Ok(true)
}

fn remove_at(path: &Path) -> Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    let mut settings = read(path)?;
    if !take(&mut settings) {
        return Ok(false);
    }
    write(path, &settings)?;
    Ok(true)
}

/// Adds or updates the hooks and permissions in `settings`. True when
/// anything changed.
fn put(settings: &mut Map<String, Value>, bin: &str) -> bool {
    let before = settings.clone();
    let hooks = object(settings, "hooks");
    for (event, word, timeout) in EVENTS {
        let wanted = command(bin, word);
        let groups = array(hooks, event);
        let mine = groups.iter_mut().flat_map(|g| g.get_mut("hooks").and_then(Value::as_array_mut).into_iter().flatten()).find(|h| {
            h.get("command").and_then(Value::as_str).is_some_and(|c| is_ours(c) && c.contains(&format!(" rules hook {word}")))
        });
        match mine {
            Some(hook) => {
                hook["type"] = json!("command");
                hook["command"] = json!(wanted);
                hook["timeout"] = json!(timeout);
            }
            None => groups.push(json!({ "hooks": [{ "type": "command", "command": wanted, "timeout": timeout }] })),
        }
    }
    let permissions = object(settings, "permissions");
    let allow = array(permissions, "allow");
    for rule in allowed(bin) {
        if !allow.iter().any(|a| a.as_str() == Some(&rule)) {
            allow.push(json!(rule));
        }
    }
    *settings != before
}

/// Removes every hook and permission of nebula-remote's rules, and the lists
/// and objects that leaves empty. True when anything changed.
fn take(settings: &mut Map<String, Value>) -> bool {
    let before = settings.clone();
    if let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) {
        for (_, groups) in hooks.iter_mut() {
            let Some(groups) = groups.as_array_mut() else { continue };
            for group in groups.iter_mut() {
                if let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) {
                    list.retain(|h| !h.get("command").and_then(Value::as_str).is_some_and(is_ours));
                }
            }
            groups.retain(|g| g.get("hooks").and_then(Value::as_array).is_none_or(|l| !l.is_empty()));
        }
        hooks.retain(|_, groups| groups.as_array().is_none_or(|g| !g.is_empty()));
    }
    if let Some(allow) = settings.get_mut("permissions").and_then(|p| p.get_mut("allow")).and_then(Value::as_array_mut) {
        allow.retain(|a| !a.as_str().is_some_and(is_our_permission));
    }
    // What taking them out left empty goes too; what the user left empty stays.
    for (outer, inner) in [("hooks", None), ("permissions", Some("allow"))] {
        let emptied = |v: &Value| v.as_object().is_some_and(Map::is_empty) || v.as_array().is_some_and(Vec::is_empty);
        if let Some(inner) = inner {
            let was = before.get(outer).and_then(|o| o.get(inner)).is_some_and(|v| !emptied(v));
            if let Some(object) = settings.get_mut(outer).and_then(Value::as_object_mut) {
                if was && object.get(inner).is_some_and(emptied) {
                    object.remove(inner);
                }
            }
        }
        let was = before.get(outer).is_some_and(|v| !emptied(v));
        if was && settings.get(outer).is_some_and(emptied) {
            settings.remove(outer);
        }
    }
    *settings != before
}

fn object<'a>(map: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let slot = map.entry(key).or_insert_with(|| json!({}));
    if !slot.is_object() {
        *slot = json!({});
    }
    slot.as_object_mut().expect("just made an object")
}

fn array<'a>(map: &'a mut Map<String, Value>, key: &str) -> &'a mut Vec<Value> {
    let slot = map.entry(key).or_insert_with(|| json!([]));
    if !slot.is_array() {
        *slot = json!([]);
    }
    slot.as_array_mut().expect("just made an array")
}

fn read(path: &Path) -> Result<Map<String, Value>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", shown(path))),
    };
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => bail!("{} isn't a JSON object, so it's left as it is", shown(path)),
        Err(e) => bail!("{} isn't plain JSON ({e}), so it's left as it is", shown(path)),
    }
}

/// Through a temp file and a rename, keeping the file's permissions.
fn write(path: &Path, settings: &Map<String, Value>) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = path.parent().context("the settings file has no folder")?;
    std::fs::create_dir_all(dir)?;
    let mode = std::fs::metadata(path).map(|m| m.permissions().mode()).unwrap_or(0o644);
    let tmp = path.with_extension("json.nebula-remote.tmp");
    let text = serde_json::to_string_pretty(settings)? + "\n";
    std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode & 0o777))?;
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", shown(path)))?;
    Ok(())
}

fn shown(path: &Path) -> String {
    match nebula_core::env::home_dir() {
        Some(home) if path.starts_with(&home) => format!("~/{}", path.strip_prefix(&home).unwrap_or(path).display()),
        _ => path.display().to_string(),
    }
}

/// Puts the hooks in when some project has a rule, logging what went wrong.
/// For the server: at start, and whenever a rule is added or switched on.
pub fn ensure_if_needed() {
    if !super::any() {
        return;
    }
    match ensure() {
        Ok(true) => tracing::info!(settings = %shown(&settings_path()), "put the rules' hooks into Claude Code's settings"),
        Ok(false) => {}
        Err(e) => tracing::warn!(error = %format!("{e:#}"), "couldn't put the rules' hooks into Claude Code's settings"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_settings(contents: Option<&str>) -> PathBuf {
        let dir = super::super::tests::temp("claude-settings");
        let path = dir.join("settings.json");
        if let Some(c) = contents {
            std::fs::write(&path, c).unwrap();
        }
        path
    }

    const BIN: &str = "/home/me/.local/bin/nebula-remote";

    #[test]
    fn adds_the_hooks_beside_the_user_s_own_keeping_their_order() {
        let path = temp_settings(Some(
            r#"{
  "model": "opus",
  "hooks": {
    "Stop": [{ "hooks": [{ "type": "command", "command": "notify-send done" }] }]
  },
  "permissions": { "allow": ["Bash(ls:*)"] },
  "theme": "dark"
}"#,
        ));
        assert!(ensure_at(&path, BIN).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["model", "hooks", "permissions", "theme"], "the user's order stays");
        let stop = v["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2, "the user's own Stop hook stays");
        assert_eq!(stop[0]["hooks"][0]["command"], "notify-send done");
        assert_eq!(stop[1]["hooks"][0]["command"], format!("[ -x {BIN} ] || exit 0; {BIN} rules hook stop || true"));
        assert_eq!(v["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"], format!("[ -x {BIN} ] || exit 0; {BIN} rules hook prompt || true"));
        assert_eq!(v["hooks"]["SessionStart"][0]["hooks"][0]["command"], format!("[ -x {BIN} ] || exit 0; {BIN} rules hook start || true"));
        let allow: Vec<&str> = v["permissions"]["allow"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert_eq!(allow[0], "Bash(ls:*)");
        assert!(allow.contains(&"Bash(nebula-remote rules report:*)"));
        assert!(allow.contains(&format!("Bash({BIN} rules report:*)").as_str()));

        // Again: nothing to do.
        assert!(!ensure_at(&path, BIN).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);

        // A new binary: the same entries, updated in place.
        assert!(ensure_at(&path, "/opt/nebula-remote").unwrap());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert!(v["hooks"]["Stop"][1]["hooks"][0]["command"].as_str().unwrap().contains("/opt/nebula-remote rules hook stop"));

        // Out again: only the user's own are left.
        assert!(remove_at(&path).unwrap());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert!(v["hooks"].get("UserPromptSubmit").is_none());
        assert!(v["hooks"].get("SessionStart").is_none());
        assert_eq!(v["permissions"]["allow"], json!(["Bash(ls:*)"]));
        assert!(!remove_at(&path).unwrap());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn makes_the_file_when_there_is_none_and_tidies_up_after() {
        let path = temp_settings(None);
        assert!(ensure_at(&path, BIN).unwrap());
        assert!(remove_at(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}\n");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn leaves_a_file_it_cant_read_alone() {
        let path = temp_settings(Some("{ // a comment\n \"model\": \"opus\" }"));
        assert!(ensure_at(&path, BIN).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ // a comment\n \"model\": \"opus\" }");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
