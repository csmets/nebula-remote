//! The shells a Claude session left running in the background, and what
//! they print. Claude writes a background command's output to
//! `<tmp>/claude-<uid>/<cwd slug>/<session id>/tasks/<task id>.output`; the
//! command's processes hold that file open as their stdout and stderr for as
//! long as they run, which is how one is known to be alive even when the
//! transcript never says it ended (Claude killed it on exit, or it was
//! stopped from its UI).

use crate::transcript::BackgroundShell;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

/// The most a viewer is sent when it opens a shell: the tail of its output.
const FIRST_READ: u64 = 128 * 1024;
/// The most a viewer is sent per poll after that.
const NEXT_READ: u64 = 512 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct ShellView {
    pub id: String,
    pub command: String,
    pub description: Option<String>,
    pub started_at: Option<String>,
}

/// The session's shells that are still running, oldest first.
pub fn running(session_id: &str, shells: Vec<BackgroundShell>) -> Vec<ShellView> {
    running_in(vec![(session_id.to_string(), shells)]).remove(session_id).unwrap_or_default()
}

/// The same for several sessions, looking over the machine's processes once.
/// Sessions with none running are left out.
pub fn running_in(sessions: Vec<(String, Vec<BackgroundShell>)>) -> HashMap<String, Vec<ShellView>> {
    let open: Vec<(String, BackgroundShell, PathBuf)> = sessions
        .into_iter()
        .flat_map(|(session, shells)| shells.into_iter().map(move |s| (session.clone(), s)))
        .filter(|(_, s)| !s.ended)
        .filter_map(|(session, s)| output_file(&session, &s).map(|path| (session, s, path)))
        .collect();
    let mut running: HashMap<String, Vec<ShellView>> = HashMap::new();
    if open.is_empty() {
        return running;
    }
    let held = held_open(&open.iter().map(|(_, _, path)| path.clone()).collect());
    for (session, s, _) in open.into_iter().filter(|(_, _, path)| held.contains(path)) {
        running.entry(session).or_default().push(ShellView {
            id: s.task_id,
            command: s.command,
            description: s.description,
            started_at: s.started_at,
        });
    }
    running
}

/// Whether one shell is still running.
pub fn is_running(session_id: &str, shell: &BackgroundShell) -> bool {
    match output_file(session_id, shell) {
        Some(path) if !shell.ended => held_open(&HashSet::from([path.clone()])).contains(&path),
        _ => false,
    }
}

#[derive(Debug, Serialize)]
pub struct Output {
    /// What it printed from `from` (or, on a first read, its tail).
    pub text: String,
    /// Where to read from next time.
    pub next: u64,
    /// The text starts at the beginning of a fresh read: what was shown
    /// before should be cleared (a first read, or the file started over).
    pub reset: bool,
}

/// A shell's output from byte `from`; None from a first read. Only ever
/// reads the file `output_file` vouches for.
pub fn read_output(session_id: &str, shell: &BackgroundShell, from: Option<u64>) -> std::io::Result<Output> {
    let path = output_file(session_id, shell)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no output for that shell"))?;
    let mut file = std::fs::File::open(&path)?;
    // The file opened is the one checked, not something swapped in since.
    let (opened, checked) = (file.metadata()?, std::fs::symlink_metadata(&path)?);
    if !opened.is_file() || opened.ino() != checked.ino() || opened.dev() != checked.dev() {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "output file changed"));
    }
    let len = opened.len();
    let (start, reset) = match from {
        Some(from) if from <= len => (from, false),
        // A first read, or a file that started over: its tail.
        _ => (len.saturating_sub(FIRST_READ), true),
    };
    let want = (len - start).min(if reset { FIRST_READ } else { NEXT_READ });
    file.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::with_capacity(want as usize);
    file.take(want).read_to_end(&mut buf)?;
    // A tail may start mid-character, and any read may end mid-character:
    // skip the first's leftover bytes, and leave the last's for next time.
    let skip = if reset && start > 0 { buf.iter().take(4).take_while(|&&b| b & 0xC0 == 0x80).count() } else { 0 };
    let keep = complete_utf8(&buf[skip..]);
    let text = String::from_utf8_lossy(&buf[skip..skip + keep]).into_owned();
    Ok(Output { text, next: start + (skip + keep) as u64, reset })
}

/// How many bytes of `buf` end on a whole UTF-8 character.
fn complete_utf8(buf: &[u8]) -> usize {
    let len = buf.len();
    // A character is at most 4 bytes: look back at most 3 for its lead byte.
    for back in 1..=len.min(3) {
        let b = buf[len - back];
        if b & 0xC0 == 0x80 {
            continue; // a continuation byte: keep looking for the lead
        }
        let width = match b {
            0x00..=0x7F => 1,
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => 1, // invalid: lossy decoding replaces it
        };
        return if width > back { len - back } else { len };
    }
    len
}

/// The shell's output file, if it is one Claude would have written for this
/// session: the transcript records the path, but nothing outside Claude's
/// own task folder for this session is ever read, so a tampered transcript
/// can't make this serve other files. Returns its real path.
pub fn output_file(session_id: &str, shell: &BackgroundShell) -> Option<PathBuf> {
    let path = &shell.output;
    let plain = |s: &str| !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !plain(&shell.task_id) || !plain(session_id) {
        return None;
    }
    if !path.is_absolute() || path.components().any(|c| !matches!(c, Component::RootDir | Component::Normal(_))) {
        return None;
    }
    let name = |p: Option<&Path>| p.and_then(Path::file_name).and_then(|n| n.to_str()).map(str::to_string);
    let tasks = path.parent();
    let session = tasks.and_then(Path::parent);
    if name(Some(path)).as_deref() != Some(&format!("{}.output", shell.task_id))
        || name(tasks).as_deref() != Some("tasks")
        || name(session).as_deref() != Some(session_id)
    {
        return None;
    }
    // Claude's folder in the temp dir is `claude-<uid>`: ours, so its
    // processes are the ones we can see.
    let uid = uid();
    let claude_dir = format!("claude-{uid}");
    // On macOS both are links into /private, which is how Claude names them.
    let temps = [std::env::temp_dir(), PathBuf::from("/tmp")];
    let real_temps = temps.iter().filter_map(|tmp| std::fs::canonicalize(tmp).ok());
    let under_tmp = temps.iter().cloned().chain(real_temps).any(|tmp| {
        path.strip_prefix(tmp)
            .ok()
            .and_then(|rest| rest.components().next())
            .is_some_and(|first| first.as_os_str() == claude_dir.as_str())
    });
    if !under_tmp {
        return None;
    }
    // No links anywhere along it, and a plain file of ours.
    let real = std::fs::canonicalize(path).ok()?;
    if &real != path {
        return None;
    }
    let meta = std::fs::symlink_metadata(&real).ok()?;
    (meta.is_file() && meta.uid() == uid).then_some(real)
}

fn uid() -> u32 {
    // SAFETY: getuid takes nothing, touches no memory and can't fail.
    unsafe { libc::getuid() }
}

/// Which of `paths` some process has open as its stdout or stderr. There's
/// no /proc on macOS; lsof, which comes with it, says the same.
#[cfg(target_os = "macos")]
fn held_open(paths: &HashSet<PathBuf>) -> HashSet<PathBuf> {
    let listed = std::process::Command::new("/usr/sbin/lsof")
        .args(["-w", "-n", "-P", "-a", "-u", &uid().to_string(), "-d", "1,2", "-Fn"])
        .stdin(std::process::Stdio::null())
        .output();
    match listed {
        // It exits nonzero over any process it couldn't read: what it
        // printed still stands.
        Ok(out) => String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| line.strip_prefix('n').map(PathBuf::from))
            .filter(|path| paths.contains(path))
            .collect(),
        Err(e) => {
            tracing::warn!(error = %e, "couldn't run lsof to look for background shells");
            HashSet::new()
        }
    }
}

/// Which of `paths` some process has open as its stdout or stderr.
#[cfg(not(target_os = "macos"))]
fn held_open(paths: &HashSet<PathBuf>) -> HashSet<PathBuf> {
    let mut held = HashSet::new();
    let Ok(procs) = std::fs::read_dir("/proc") else { return held };
    for proc in procs.flatten() {
        let pid = proc.file_name();
        if !pid.to_str().is_some_and(|p| p.bytes().all(|b| b.is_ascii_digit())) {
            continue;
        }
        for fd in ["1", "2"] {
            let Ok(target) = std::fs::read_link(proc.path().join("fd").join(fd)) else { continue };
            if paths.contains(&target) {
                held.insert(target);
            }
        }
        if held.len() == paths.len() {
            break;
        }
    }
    held
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(task: &str, output: PathBuf) -> BackgroundShell {
        BackgroundShell { task_id: task.into(), command: "x".into(), description: None, started_at: None, output, ended: false }
    }

    /// A task folder laid out as Claude lays it out, in the real temp dir.
    fn task_dir(session: &str) -> PathBuf {
        let uid = uid();
        let dir = std::env::temp_dir()
            .join(format!("claude-{uid}"))
            .join(format!("-nebula-remote-test-{}-{session}", std::process::id()))
            .join(session)
            .join("tasks");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(dir).unwrap()
    }

    #[test]
    fn only_claudes_own_task_files_are_read() {
        let dir = task_dir("s1");
        let good = dir.join("b1.output");
        std::fs::write(&good, "hi\n").unwrap();
        assert_eq!(output_file("s1", &shell("b1", good.clone())), Some(good.clone()));
        // Another session's, another task's, outside the temp dir, or up and out.
        assert_eq!(output_file("s2", &shell("b1", good.clone())), None);
        assert_eq!(output_file("s1", &shell("b2", good.clone())), None);
        assert_eq!(output_file("s1", &shell("b1", PathBuf::from("/etc/passwd"))), None);
        assert_eq!(output_file("s1", &shell("b1", dir.join("../tasks/b1.output"))), None);
        assert_eq!(output_file("s1", &shell("../b1", good.clone())), None);
        // A link named right, pointing elsewhere.
        let link = dir.join("b3.output");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink("/etc/hostname", &link).unwrap();
        assert_eq!(output_file("s1", &shell("b3", link)), None);
        std::fs::remove_dir_all(dir.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn reads_follow_on_and_keep_characters_whole() {
        let dir = task_dir("s3");
        let path = dir.join("b1.output");
        std::fs::write(&path, &"one\ntwo é".as_bytes()[..9]).unwrap(); // ends mid-"é"
        let s = shell("b1", path.clone());
        let first = read_output("s3", &s, None).unwrap();
        assert_eq!((first.text.as_str(), first.next, first.reset), ("one\ntwo ", 8, true));
        std::fs::write(&path, "one\ntwo é!\n").unwrap();
        let next = read_output("s3", &s, Some(first.next)).unwrap();
        assert_eq!((next.text.as_str(), next.reset), ("é!\n", false));
        // Shorter than where we were: it started over.
        std::fs::write(&path, "new").unwrap();
        let over = read_output("s3", &s, Some(next.next)).unwrap();
        assert_eq!((over.text.as_str(), over.reset), ("new", true));
        std::fs::remove_dir_all(dir.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn a_shell_runs_while_a_process_holds_its_output() {
        let dir = task_dir("s4");
        let path = dir.join("b1.output");
        let file = std::fs::File::create(&path).unwrap();
        let mut child = std::process::Command::new("sleep").arg("30").stdout(file).spawn().unwrap();
        let s = shell("b1", path.clone());
        // The child shows up a moment after it is spawned.
        let started = std::time::Instant::now();
        while !is_running("s4", &s) && started.elapsed() < std::time::Duration::from_secs(5) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(is_running("s4", &s));
        assert_eq!(running("s4", vec![s.clone()]).len(), 1);
        assert!(running("s4", vec![BackgroundShell { ended: true, ..s.clone() }]).is_empty());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!is_running("s4", &s));
        std::fs::remove_dir_all(dir.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn utf8_ends() {
        assert_eq!(complete_utf8(b"ab"), 2);
        assert_eq!(complete_utf8(&"é".as_bytes()[..1]), 0);
        assert_eq!(complete_utf8("aé".as_bytes()), 3);
        assert_eq!(complete_utf8(&"a😀".as_bytes()[..3]), 1);
    }
}
