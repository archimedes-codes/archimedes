//! Shared workflow root, slug, and guarded regular-file operations.
//!
//! Extracted from `workflow_files.rs` so both the workflow library commands
//! and the remote-sync pipeline (when workflows are synced from Git remotes)
//! share the same slug rules and symlink/regular-file guards. Public
//! signatures of `workflow_files.rs` are unchanged; this module is
//! `pub(crate)` and holds only the shared helpers.

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

pub(crate) const WORKFLOW_FILENAME: &str = "workflow.json";

/// The largest `workflow.json` the library scan will read into memory.
///
/// A workflow document is a JSON graph of a handful of Stages and Actions; the biggest
/// one this repo ships is a few kilobytes. A MiB is 100× that and still not a document,
/// so anything past it is not a workflow file and is skipped rather than read.
pub(crate) const WORKFLOW_SCAN_READ_LIMIT: u64 = 1024 * 1024;

pub(crate) fn is_valid_workflow_slug(slug: &str) -> bool {
    if slug.is_empty() || slug.len() > 80 {
        return false;
    }
    let bytes = slug.as_bytes();
    if bytes[0] == b'-' || bytes[bytes.len() - 1] == b'-' {
        return false;
    }
    let mut prev_hyphen = false;
    for &b in bytes {
        let ok = b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
        if !ok || (b == b'-' && prev_hyphen) {
            return false;
        }
        prev_hyphen = b == b'-';
    }
    true
}

pub(crate) fn workflows_root(base: &Path) -> PathBuf {
    base.join(".agents").join("workflows")
}

pub(crate) fn resolve_scope_base<'a>(
    home_dir: Option<&'a Path>,
    space_path: Option<&'a Path>,
    scope: &str,
) -> Result<&'a Path, String> {
    match scope {
        "user" => home_dir.ok_or_else(|| "Could not resolve home directory".to_string()),
        "project" => space_path.ok_or_else(|| "No active project space path provided".to_string()),
        other => Err(format!(
            "Invalid workflow scope \"{other}\" (expected \"user\" or \"project\")"
        )),
    }
}

/// Read one candidate `workflow.json`, bounded and type-checked, or `None`.
///
/// THE SCAN IS THE ONE PATH THAT FOLLOWED A LINK WITHOUT CHECKING IT, and
/// the write path has refused one since `c9dea6bd` for a reason that applies here too —
/// only with the opposite consequence. Save and Delete could be REDIRECTED by a planted
/// `.agents/workflows/<slug>` link; `list_workflow_files` could be EXHAUSTED by one,
/// because `fs::read_to_string` on a symlinked `workflow.json` reads whatever the link
/// points at, with no size bound at all. A link to `/dev/zero`, to a FIFO, or to a
/// multi-gigabyte file is therefore a memory-exhaustion (or hang) vector reachable from
/// a repository the app merely opens.
///
/// Three checks, in order, and each one is load-bearing:
///
///  1. `metadata` (which FOLLOWS the link) must report a regular file. That refuses a
///     directory, a device and a FIFO — the non-terminating sources — before a single
///     byte is read;
///  2. the read goes through `File::take(LIMIT)`, so a regular file that is simply huge
///     stops at the limit instead of filling memory;
///  3. a link is SKIPPED rather than refused. This is a LIST, not a write: there is no
///     target to protect and no caller to error at, and a repository that ships a linked
///     `workflow.json` should still list its other workflows. `symlink_metadata` is the
///     lstat half that sees the link itself rather than its target.
pub(crate) fn read_scanned_workflow_file(file_path: &Path) -> Option<String> {
    if file_path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return None;
    }
    let meta = fs::metadata(file_path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut file = fs::File::open(file_path).ok()?;
    let mut bounded = (&mut file).take(WORKFLOW_SCAN_READ_LIMIT + 1);
    let mut buf = Vec::new();
    std::io::Read::read_to_end(&mut bounded, &mut buf).ok()?;
    if buf.len() as u64 > WORKFLOW_SCAN_READ_LIMIT {
        return None;
    }
    String::from_utf8(buf).ok()
}

/// Refuse a save into a slug directory that is a symlink.
pub(crate) fn refuse_symlinked_dir(dir: &Path, verb: &str) -> Result<(), String> {
    if dir
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err(format!(
            "Refusing to {verb} into {}: its workflow directory is a symlink",
            dir.display()
        ));
    }
    Ok(())
}

/// Refuse a save/delete of a `workflow.json` that is itself a symlink.
pub(crate) fn refuse_symlinked_file(file_path: &Path, verb: &str) -> Result<(), String> {
    if file_path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err(format!(
            "Refusing to {verb} {}: it is a symlink",
            file_path.display()
        ));
    }
    Ok(())
}

/// Guarded equivalent of the workflow library's Save, for the remote-sync
/// pipeline: refuse a symlinked slug directory or `workflow.json`, create the
/// directory, then write the content as a regular file. Never a raw copy —
/// the guards are what make a planted link harmless here.
pub(crate) fn save_workflow_file_guarded(dir: &Path, content: &str) -> Result<PathBuf, String> {
    refuse_symlinked_dir(dir, "save")?;
    fs::create_dir_all(dir)
        .map_err(|e| format!("Failed to create workflow directory {}: {e}", dir.display()))?;
    let file_path = dir.join(WORKFLOW_FILENAME);
    refuse_symlinked_file(&file_path, "save")?;
    fs::write(&file_path, content)
        .map_err(|e| format!("Failed to write {}: {e}", file_path.display()))?;
    Ok(file_path)
}

/// Guarded equivalent of the workflow library's Delete: refuse symlinked
/// directory/file, delete the `workflow.json` regular file, then remove the
/// slug directory only if it is now empty (extra user files are preserved).
/// Never a bare recursive deletion.
pub(crate) fn delete_workflow_file_guarded(dir: &Path) -> Result<(), String> {
    refuse_symlinked_dir(dir, "delete")?;
    let file_path = dir.join(WORKFLOW_FILENAME);
    refuse_symlinked_file(&file_path, "delete")?;
    if file_path.exists() {
        fs::remove_file(&file_path)
            .map_err(|e| format!("Failed to delete {}: {e}", file_path.display()))?;
    }
    // Remove the slug directory only if it is now empty (preserve extra files).
    let _ = fs::remove_dir(dir);
    Ok(())
}
