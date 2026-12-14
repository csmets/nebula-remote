//! The code view's server side: a worktree's files, one file's bytes (as
//! they are on disk, or as a commit had them), saving an edit back, and the
//! review comments being drafted on them.

use crate::changes::git;
use crate::config::{data_dir, write_private};
use crate::screen::Conflict;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};

/// The most a file may weigh to be shown or saved.
pub const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
/// Paths listed for one worktree; a monorepo past it is cut.
const MAX_FILES: usize = 60_000;
/// The most a worktree's drafted review may weigh.
const MAX_REVIEW_BYTES: usize = 1024 * 1024;

/// Not there: no such file, or not in that commit (HTTP 404).
#[derive(Debug)]
pub struct Missing(pub String);

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Missing {}

#[derive(Serialize)]
pub struct Listing {
    /// Tracked files and untracked ones git doesn't ignore, sorted.
    pub files: Vec<String>,
    pub truncated: bool,
}

/// The worktree's files, as git sees them: what it tracks, and new files it
/// doesn't ignore. Ones deleted on disk are left out.
pub async fn list(root: &Path) -> Result<Listing> {
    let out = git(root, &["ls-files", "--cached", "--others", "--exclude-standard", "-z"]).await?;
    if !out.status.success() {
        bail!("git ls-files: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut files: Vec<String> = text
        .split('\0')
        .filter(|p| !p.is_empty())
        .filter(|p| {
            // Submodules list as their directory; deleted files, not at all.
            std::fs::symlink_metadata(root.join(p)).is_ok_and(|m| !m.is_dir())
        })
        .map(str::to_string)
        .collect();
    files.sort_unstable();
    // A conflicted file lists once per stage.
    files.dedup();
    let truncated = files.len() > MAX_FILES;
    files.truncate(MAX_FILES);
    Ok(Listing { files, truncated })
}

/// A file's bytes and a tag for them that changes when they do.
#[derive(Debug)]
pub struct Blob {
    pub bytes: Vec<u8>,
    pub etag: String,
}

pub fn etag(bytes: &[u8]) -> String {
    hex::encode(&Sha256::digest(bytes)[..16])
}

/// `path` (relative to the worktree) as it is on disk, or as commit `rev`
/// has it.
pub async fn read(root: &Path, path: &str, rev: Option<&str>) -> Result<Blob> {
    let rel = relative(path)?;
    let bytes = match rev {
        None => {
            let full = inside(root, &rel)?;
            let meta = std::fs::metadata(&full).with_context(|| format!("reading {path}"))?;
            if !meta.is_file() {
                return Err(Conflict(format!("{path} isn't a file")).into());
            }
            too_big(meta.len() as usize, path)?;
            tokio::fs::read(&full).await.with_context(|| format!("reading {path}"))?
        }
        Some(rev) => {
            check_rev(rev)?;
            let spec = format!("{rev}:{}", slashed(&rel));
            let size = git(root, &["cat-file", "-s", &spec]).await?;
            if !size.status.success() {
                return Err(Missing(format!("{path} isn't in {rev}")).into());
            }
            let size: usize = String::from_utf8_lossy(&size.stdout).trim().parse().unwrap_or(0);
            too_big(size, path)?;
            let out = git(root, &["cat-file", "blob", &spec]).await?;
            if !out.status.success() {
                bail!("git cat-file: {}", String::from_utf8_lossy(&out.stderr).trim());
            }
            out.stdout
        }
    };
    Ok(Blob { etag: etag(&bytes), bytes })
}

/// Writes `bytes` over `path`, if it still holds what the editor opened
/// (`if_match`, from `read`): an agent may have changed it since. The file
/// is replaced whole, keeping its permissions. Returns the new tag.
pub async fn save(root: &Path, path: &str, bytes: &[u8], if_match: &str) -> Result<String> {
    let rel = relative(path)?;
    too_big(bytes.len(), path)?;
    let full = inside(root, &rel)?;
    let meta = std::fs::metadata(&full).with_context(|| format!("reading {path}"))?;
    if !meta.is_file() {
        return Err(Conflict(format!("{path} isn't a file")).into());
    }
    let current = tokio::fs::read(&full).await.with_context(|| format!("reading {path}"))?;
    if etag(&current) != if_match {
        return Err(Conflict(format!("{path} changed since you opened it")).into());
    }
    let name = full.file_name().context("no file name")?.to_string_lossy().into_owned();
    let tmp = full.with_file_name(format!(".{name}.nebula-remote.tmp"));
    tokio::fs::write(&tmp, bytes).await.with_context(|| format!("writing {path}"))?;
    let saved = async {
        tokio::fs::set_permissions(&tmp, meta.permissions()).await?;
        tokio::fs::rename(&tmp, &full).await
    }
    .await;
    if let Err(e) = saved {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e).with_context(|| format!("writing {path}"));
    }
    Ok(etag(bytes))
}

/// What a browser should take the file for: images as themselves, all
/// else as text (served with `nosniff`, so never as a page).
pub fn content_type(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        _ => "text/plain; charset=utf-8",
    }
}

fn too_big(size: usize, path: &str) -> Result<()> {
    if size > MAX_FILE_BYTES {
        let mb = size as f64 / (1024.0 * 1024.0);
        return Err(Conflict(format!("{path} is {mb:.1} MB, too big to open here")).into());
    }
    Ok(())
}

/// A relative path that stays inside the worktree and out of `.git`.
fn relative(path: &str) -> Result<PathBuf> {
    let rel = Path::new(path);
    let mut parts = rel.components().filter(|c| !matches!(c, Component::CurDir)).peekable();
    let ok = !path.is_empty()
        && !path.contains('\0')
        && rel.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        && parts.peek().is_some_and(|first| first.as_os_str() != ".git");
    if !ok {
        return Err(Conflict(format!("{path:?} isn't a file in the worktree")).into());
    }
    Ok(rel.components().filter(|c| matches!(c, Component::Normal(_))).collect())
}

/// The file on disk, followed through links, so long as it's still inside
/// the worktree (and not its `.git`).
fn inside(root: &Path, rel: &Path) -> Result<PathBuf> {
    let root = root.canonicalize().context("reading the worktree")?;
    let full = match root.join(rel).canonicalize() {
        Ok(full) => full,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(Missing(format!("{} doesn't exist", rel.display())).into());
        }
        Err(e) => return Err(e).context("reading the file"),
    };
    match full.strip_prefix(&root) {
        Ok(within) if within.components().next().is_some_and(|c| c.as_os_str() != ".git") => Ok(full),
        _ => Err(Conflict(format!("{} leads outside the worktree", rel.display())).into()),
    }
}

/// Git's spelling of a path: forward slashes.
fn slashed(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// A commit name safe to put before `:path` on git's command line.
fn check_rev(rev: &str) -> Result<()> {
    let ok = !rev.is_empty()
        && rev.len() <= 200
        && !rev.starts_with('-')
        && rev.chars().all(|c| c.is_ascii_alphanumeric() || "._/~^-".contains(c));
    if !ok {
        return Err(Conflict(format!("{rev:?} isn't a commit name")).into());
    }
    Ok(())
}

fn review_path(worktree: &str) -> Result<PathBuf> {
    if worktree.is_empty() || !worktree.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(Conflict("bad worktree id".into()).into());
    }
    Ok(data_dir().join("reviews").join(format!("{worktree}.json")))
}

/// The review being drafted on a worktree: its comments, kept here so the
/// phone and the PC see the same draft. Its shape is the web app's.
pub fn review(worktree: &str) -> Result<Value> {
    let path = review_path(worktree)?;
    Ok(std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Default::default())))
}

/// Replaces the draft; an empty object drops it.
pub fn save_review(worktree: &str, review: &Value) -> Result<()> {
    let path = review_path(worktree)?;
    let Some(fields) = review.as_object() else {
        return Err(Conflict("the review must be a JSON object".into()).into());
    };
    if fields.is_empty() {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => return Ok(()),
        }
    }
    let bytes = serde_json::to_vec(review)?;
    if bytes.len() > MAX_REVIEW_BYTES {
        return Err(Conflict("the review is too big".into()).into());
    }
    write_private(&path, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_in_the_worktree_and_out_of_git() {
        assert_eq!(relative("src/lib.rs").unwrap(), PathBuf::from("src/lib.rs"));
        assert_eq!(relative("./a/./b.rs").unwrap(), PathBuf::from("a/b.rs"));
        for bad in ["", "../x", "/etc/passwd", "a/../../x", ".git/config", "./.git/HEAD", "a\0b"] {
            assert!(relative(bad).is_err(), "{bad:?}");
        }
        assert!(relative("sub/.git/x").is_ok());
    }

    #[test]
    fn revs_are_plain_names() {
        for good in ["HEAD", "abc123", "origin/main", "HEAD~2", "v1.0^"] {
            assert!(check_rev(good).is_ok(), "{good}");
        }
        for bad in ["", "-p", "a:b", "a b", "HEAD@{1}", "a;b"] {
            assert!(check_rev(bad).is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn reads_saves_and_refuses_stale_saves() {
        let dir = std::env::temp_dir().join(format!("nebula-remote-files-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.txt"), "one\n").unwrap();
        let blob = read(&dir, "src/a.txt", None).await.unwrap();
        assert_eq!(blob.bytes, b"one\n");
        let tag = save(&dir, "src/a.txt", b"two\n", &blob.etag).await.unwrap();
        assert_eq!(std::fs::read(dir.join("src/a.txt")).unwrap(), b"two\n");
        assert_eq!(tag, etag(b"two\n"));
        let stale = save(&dir, "src/a.txt", b"three\n", &blob.etag).await.unwrap_err();
        assert!(stale.downcast_ref::<Conflict>().is_some());
        let missing = read(&dir, "src/nope.txt", None).await.unwrap_err();
        assert!(missing.downcast_ref::<Missing>().is_some());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hostname", dir.join("out")).unwrap();
            let escaped = read(&dir, "out", None).await.unwrap_err();
            assert!(escaped.downcast_ref::<Conflict>().is_some());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
