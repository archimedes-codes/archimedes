//! Filesystem-backed workflows under `.agents/workflows/<slug>/workflow.json`
//! at both user scope (`~/.agents/workflows/`) and project scope
//! (`<space>/.agents/workflows/`).

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde::Serialize;

const WORKFLOW_FILENAME: &str = "workflow.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowFileEntryDto {
    pub slug: String,
    /// `"project"` or `"user"`.
    pub scope: String,
    pub path: String,
    pub content: String,
}

fn is_valid_workflow_slug(slug: &str) -> bool {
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

fn workflows_root(base: &Path) -> PathBuf {
    base.join(".agents").join("workflows")
}

/// The largest `workflow.json` the library scan will read into memory.
///
/// A workflow document is a JSON graph of a handful of Stages and Actions; the biggest
/// one this repo ships is a few kilobytes. A MiB is 100× that and still not a document,
/// so anything past it is not a workflow file and is skipped rather than read.
const WORKFLOW_SCAN_READ_LIMIT: u64 = 1024 * 1024;

/// Read one candidate `workflow.json`, bounded and type-checked, or `None`.
///
/// THE SCAN IS THE ONE PATH IN THIS FILE THAT FOLLOWED A LINK WITHOUT CHECKING IT, and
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
fn read_scanned_workflow_file(file_path: &Path) -> Option<String> {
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

fn scan_workflows_root(root: &Path, scope: &str, out: &mut Vec<WorkflowFileEntryDto>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() && !file_type.is_symlink() {
            continue;
        }
        let Some(slug) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !is_valid_workflow_slug(&slug) {
            continue;
        }
        let file_path = entry.path().join(WORKFLOW_FILENAME);
        // BOUNDED and link-checked — see `read_scanned_workflow_file` for the three
        // checks and for why a LIST skips a link rather than refusing it.
        let Some(content) = read_scanned_workflow_file(&file_path) else {
            continue;
        };
        found.push(WorkflowFileEntryDto {
            slug,
            scope: scope.to_string(),
            path: file_path.to_string_lossy().to_string(),
            content,
        });
    }
    found.sort_by(|a, b| a.slug.cmp(&b.slug));
    out.extend(found);
}

fn resolve_scope_base<'a>(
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

pub(crate) fn list_workflow_files_in(
    home_dir: Option<&Path>,
    space_path: Option<&Path>,
) -> Vec<WorkflowFileEntryDto> {
    let mut out = Vec::new();
    if let Some(space) = space_path {
        scan_workflows_root(&workflows_root(space), "project", &mut out);
    }
    if let Some(home) = home_dir {
        scan_workflows_root(&workflows_root(home), "user", &mut out);
    }
    out
}

pub(crate) fn save_workflow_file_in(
    home_dir: Option<&Path>,
    space_path: Option<&Path>,
    scope: &str,
    slug: &str,
    content: &str,
) -> Result<WorkflowFileEntryDto, String> {
    if !is_valid_workflow_slug(slug) {
        return Err(format!(
            "Invalid workflow slug \"{slug}\" (use lowercase letters, digits, and hyphens)"
        ));
    }
    let base = resolve_scope_base(home_dir, space_path, scope)?;
    let dir = workflows_root(base).join(slug);
    // THE SLUG DIRECTORY MUST NOT BE A LINK. `is_valid_workflow_slug` already refuses a
    // slug that walks out of the folder, and the id is the ONLY thing a caller controls
    // — but a link PLANTED at the destination is not something the slug can express, and
    // `create_dir_all` + `fs::write` both follow it. A repository that ships
    // `.agents/workflows/<slug>` as a symlink to anywhere writable would otherwise turn
    // Save into a truncation of that target. `symlink_metadata` is the lstat half: it
    // reports the link itself instead of what it resolves to, which is the only way to
    // see the thing being refused.
    if dir
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err(format!(
            "Refusing to save into {}: its workflow directory is a symlink",
            dir.display()
        ));
    }
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create workflow directory {}: {e}", dir.display()))?;
    let file_path = dir.join(WORKFLOW_FILENAME);
    // THE FILE ITSELF, for the same reason one level down: a `workflow.json` that is a
    // link to another file is truncated in place by `fs::write`.
    if file_path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err(format!(
            "Refusing to save {}: it is a symlink",
            file_path.display()
        ));
    }
    fs::write(&file_path, content)
        .map_err(|e| format!("Failed to write {}: {e}", file_path.display()))?;
    Ok(WorkflowFileEntryDto {
        slug: slug.to_string(),
        scope: scope.to_string(),
        path: file_path.to_string_lossy().to_string(),
        content: content.to_string(),
    })
}

pub(crate) fn delete_workflow_file_in(
    home_dir: Option<&Path>,
    space_path: Option<&Path>,
    scope: &str,
    slug: &str,
) -> Result<(), String> {
    if !is_valid_workflow_slug(slug) {
        return Err(format!("Invalid workflow slug \"{slug}\""));
    }
    let base = resolve_scope_base(home_dir, space_path, scope)?;
    let dir = workflows_root(base).join(slug);
    // THE SLUG DIRECTORY MUST NOT BE A LINK. `remove_file` on `<dir>/workflow.json`
    // follows a symlinked `dir`, so a repository that plants `.agents/workflows/<slug>`
    // as a link to somewhere else turns Delete into a delete of THAT directory's file —
    // the same escape the save path refuses, reached from the other verb. Checking the
    // link before the delete is the whole guard: after it there is nothing left to
    // redirect.
    if dir
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err(format!(
            "Refusing to delete {}: its workflow directory is a symlink",
            dir.display()
        ));
    }
    let file_path = dir.join(WORKFLOW_FILENAME);
    // THE FILE MUST NOT BE A LINK EITHER. `remove_file` unlinks the LINK itself rather
    // than the target, so this is not the truncation the save path had to refuse — but
    // an entry that is a link is not this app's file, and leaving it behind silently is
    // worse than naming it.
    if file_path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err(format!(
            "Refusing to delete {}: it is a symlink",
            file_path.display()
        ));
    }
    if file_path.exists() {
        fs::remove_file(&file_path)
            .map_err(|e| format!("Failed to delete {}: {e}", file_path.display()))?;
    }
    // Remove the slug directory only if it is now empty (preserve any extra user files).
    let _ = fs::remove_dir(&dir);
    Ok(())
}

#[tauri::command]
pub async fn list_workflow_files(
    space_path: Option<String>,
) -> Result<Vec<WorkflowFileEntryDto>, String> {
    tokio::task::spawn_blocking(move || {
        let home = crate::skills::home_dir();
        let space = space_path.as_deref().map(Path::new);
        Ok(list_workflow_files_in(home.as_deref(), space))
    })
    .await
    .map_err(|e| format!("workflow file list task join error: {e}"))?
}

#[tauri::command]
pub async fn save_workflow_file(
    space_path: Option<String>,
    scope: String,
    slug: String,
    content: String,
) -> Result<WorkflowFileEntryDto, String> {
    tokio::task::spawn_blocking(move || {
        let home = crate::skills::home_dir();
        let space = space_path.as_deref().map(Path::new);
        save_workflow_file_in(home.as_deref(), space, &scope, &slug, &content)
    })
    .await
    .map_err(|e| format!("workflow file save task join error: {e}"))?
}

#[tauri::command]
pub async fn delete_workflow_file(
    space_path: Option<String>,
    scope: String,
    slug: String,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let home = crate::skills::home_dir();
        let space = space_path.as_deref().map(Path::new);
        delete_workflow_file_in(home.as_deref(), space, &scope, &slug)
    })
    .await
    .map_err(|e| format!("workflow file delete task join error: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_lists_and_deletes_user_and_project_workflows() {
        let home = tempfile::tempdir().unwrap();
        let space = tempfile::tempdir().unwrap();

        let saved_user = save_workflow_file_in(
            Some(home.path()),
            Some(space.path()),
            "user",
            "ralph-loop",
            "{\"name\":\"Ralph Loop\"}",
        )
        .unwrap();
        assert_eq!(saved_user.scope, "user");
        // ASSERTED AS PATH COMPONENTS AND NOT AS A STRING SUFFIX. `.path` is the
        // `to_string_lossy` of a joined `PathBuf`, so on Windows it is
        // `\…\.agents\workflows\ralph-loop\workflow.json` and the `/`-separated
        // literal this test used to compare against can never match there — which is
        // what reddened CI's `windows-latest` leg. The components are the claim the
        // assertion actually makes, and they are the same claim on all three platforms.
        let saved_components: Vec<&str> = Path::new(&saved_user.path)
            .components()
            .map(|c| c.as_os_str().to_str().unwrap_or(""))
            .collect();
        assert_eq!(
            &saved_components[saved_components.len().saturating_sub(4)..],
            [".agents", "workflows", "ralph-loop", "workflow.json"],
            "unexpected save path shape: {}",
            saved_user.path
        );

        let saved_proj = save_workflow_file_in(
            Some(home.path()),
            Some(space.path()),
            "project",
            "team-flow",
            "{\"name\":\"Team Flow\"}",
        )
        .unwrap();
        assert_eq!(saved_proj.scope, "project");

        let listed = list_workflow_files_in(Some(home.path()), Some(space.path()));
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].scope, "project");
        assert_eq!(listed[0].slug, "team-flow");
        assert_eq!(listed[1].scope, "user");
        assert_eq!(listed[1].slug, "ralph-loop");

        // Keep an extra file in the project workflow dir; delete must preserve it.
        // JOINED, not a `/`-string: the assertion below is about a file the code wrote
        // through `workflows_root(base).join(slug)`, so naming its location the same
        // way is what keeps this line correct on all three platforms rather than only
        // on the two that spell a path with `/`.
        let readme = space
            .path()
            .join(".agents")
            .join("workflows")
            .join("team-flow")
            .join("README.md");
        fs::write(&readme, "notes").unwrap();

        delete_workflow_file_in(
            Some(home.path()),
            Some(space.path()),
            "project",
            "team-flow",
        )
        .unwrap();
        assert!(readme.exists());

        delete_workflow_file_in(Some(home.path()), Some(space.path()), "user", "ralph-loop")
            .unwrap();
        assert!(!home.path().join(".agents/workflows/ralph-loop").exists());

        let after = list_workflow_files_in(Some(home.path()), Some(space.path()));
        assert!(after.is_empty());
    }

    /// THE SCAN'S BOUND, and the reason it is a bound and not merely a check.
    ///
    /// `list_workflow_files` is the one path in this file that FOLLOWED a link without
    /// looking at it, and `fs::read_to_string` has no size limit — so a repository that
    /// ships `.agents/workflows/<slug>/workflow.json` as a symlink to a FIFO, a device or
    /// a multi-gigabyte file turns opening a Space into a memory exhaustion or a hang.
    /// The write path has refused a link since `c9dea6bd`; this is the read path's half.
    ///
    /// Two arms, because the guard is two guards: a regular file past the limit is
    /// SKIPPED rather than read, and a link is SKIPPED rather than followed. A list has no
    /// caller to error at and no target to protect, so skipping is the honest answer — and
    /// the sibling workflow in the same directory still lists, which is the assertion that
    /// proves the skip is per-entry rather than "the whole scan gave up".
    #[test]
    fn the_scan_skips_a_linked_workflow_json_and_one_past_the_read_limit() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".agents").join("workflows");

        // A plain, ordinary workflow — the control. If the guards rejected everything this
        // test would pass for the wrong reason, so it is asserted FIRST and again last.
        let plain = root.join("plain-flow");
        fs::create_dir_all(&plain).unwrap();
        fs::write(plain.join("workflow.json"), "{\"name\":\"Plain\"}").unwrap();

        // A regular file far past `WORKFLOW_SCAN_READ_LIMIT`. Written as a real file: the
        // guard is `metadata().is_file()` PLUS a bounded read, and only a regular oversized
        // file exercises the second half.
        let huge = root.join("huge-flow");
        fs::create_dir_all(&huge).unwrap();
        let mut file = fs::File::create(huge.join("workflow.json")).unwrap();
        use std::io::Write as _;
        let chunk = vec![b'a'; 64 * 1024];
        for _ in 0..((WORKFLOW_SCAN_READ_LIMIT / (chunk.len() as u64)) + 16) {
            file.write_all(&chunk).unwrap();
        }
        drop(file);

        let listed = list_workflow_files_in(Some(home.path()), None);
        let slugs: Vec<&str> = listed.iter().map(|e| e.slug.as_str()).collect();
        assert!(
            slugs.contains(&"plain-flow"),
            "the ordinary workflow must still list — got {slugs:?}"
        );
        assert!(
            !slugs.contains(&"huge-flow"),
            "a workflow.json past the read limit must be skipped rather than read into \
             memory — got {slugs:?}"
        );

        // THE LINK ARM. Skipped on a platform where a symlink cannot be made, which is the
        // same `cfg` split the save/delete guards above use rather than a new one.
        let target = home.path().join("elsewhere.json");
        fs::write(&target, "{\"name\":\"Elsewhere\"}").unwrap();
        let linked_dir = root.join("linked-flow");
        fs::create_dir_all(&linked_dir).unwrap();
        symlink_to(&target, &linked_dir.join("workflow.json"));
        let after = list_workflow_files_in(Some(home.path()), None);
        let after_slugs: Vec<&str> = after.iter().map(|e| e.slug.as_str()).collect();
        assert!(
            !after_slugs.contains(&"linked-flow"),
            "a LINKED workflow.json is not this app's file and must not be followed — \
             got {after_slugs:?}"
        );
        assert!(
            after_slugs.contains(&"plain-flow"),
            "and the skip is PER ENTRY: the ordinary workflow still lists beside it — \
             got {after_slugs:?}"
        );
    }

    #[test]
    fn rejects_invalid_slugs_and_scopes() {
        let home = tempfile::tempdir().unwrap();
        for bad in ["", "../escape", "a/b", "Ralph", "-leading", "a--b"] {
            assert!(
                save_workflow_file_in(Some(home.path()), None, "user", bad, "{}").is_err(),
                "expected slug {bad:?} to be rejected"
            );
        }
        assert!(save_workflow_file_in(Some(home.path()), None, "project", "ok", "{}").is_err());
        assert!(save_workflow_file_in(Some(home.path()), None, "global", "ok", "{}").is_err());
    }

    /// Plant a symlink at `link` pointing at `target`, spelled for all three legs so
    /// the case below pins the guard on every CI OS and not only on the two POSIX ones.
    /// The file link and the directory link are two `cfg` arms of ONE operation, which
    /// is the shape `agent/session/tests/chat_isolation.rs` uses for the same reason.
    #[allow(dead_code)]
    fn symlink_to(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).expect("a symlink can be made");
        #[cfg(windows)]
        if target.is_dir() {
            std::os::windows::fs::symlink_dir(target, link).expect("a directory symlink");
        } else {
            std::os::windows::fs::symlink_file(target, link).expect("a file symlink");
        }
    }

    /// A Save into a slug directory that is a symlink must be REFUSED, and the target
    /// must be left untouched — the redirect is the whole attack, so the assertion is
    /// about the target's content and not only about the `Err`.
    #[test]
    fn save_refuses_a_symlinked_workflow_directory_and_leaves_its_target_alone() {
        let space = tempfile::tempdir().unwrap();
        let outbox = tempfile::tempdir().unwrap();
        let planted = outbox.path().join("planted.json");
        fs::write(&planted, "ORIGINAL").unwrap();

        let root = space.path().join(".agents").join("workflows");
        fs::create_dir_all(&root).unwrap();
        symlink_to(outbox.path(), &root.join("team-flow"));

        let err = save_workflow_file_in(
            None,
            Some(space.path()),
            "project",
            "team-flow",
            "{\"name\":\"Clobbered\"}",
        )
        .expect_err("a symlinked workflow directory must be refused");
        assert!(err.contains("symlink"), "unexpected refusal: {err}");
        assert_eq!(
            fs::read_to_string(&planted).unwrap(),
            "ORIGINAL",
            "the save followed the link and overwrote its target"
        );
        // And Delete through the same link is refused for the same reason.
        let del = delete_workflow_file_in(None, Some(space.path()), "project", "team-flow")
            .expect_err("delete through a symlinked directory must be refused");
        assert!(del.contains("symlink"), "unexpected refusal: {del}");
        assert!(planted.exists());
    }

    /// The same guard one level down: a `workflow.json` that is itself a link.
    #[test]
    fn save_refuses_a_symlinked_workflow_file() {
        let space = tempfile::tempdir().unwrap();
        let outbox = tempfile::tempdir().unwrap();
        let planted = outbox.path().join("elsewhere.json");
        fs::write(&planted, "ORIGINAL").unwrap();

        let dir = space
            .path()
            .join(".agents")
            .join("workflows")
            .join("team-flow");
        fs::create_dir_all(&dir).unwrap();
        symlink_to(&planted, &dir.join(WORKFLOW_FILENAME));

        let err = save_workflow_file_in(
            None,
            Some(space.path()),
            "project",
            "team-flow",
            "{\"name\":\"Clobbered\"}",
        )
        .expect_err("a symlinked workflow.json must be refused");
        assert!(err.contains("symlink"), "unexpected refusal: {err}");
        assert_eq!(fs::read_to_string(&planted).unwrap(), "ORIGINAL");
    }

    /// A plain (non-symlink) workflow still saves and still deletes, so the two guards
    /// above are refusals of a LINK and not a refusal of the feature. Without this the
    /// pair could pass by rejecting everything.
    #[test]
    fn a_plain_workflow_directory_is_not_refused_by_the_link_guards() {
        let space = tempfile::tempdir().unwrap();
        let saved = save_workflow_file_in(
            None,
            Some(space.path()),
            "project",
            "team-flow",
            "{\"name\":\"Team Flow\"}",
        )
        .unwrap();
        assert!(saved.path.ends_with("workflow.json"));
        delete_workflow_file_in(None, Some(space.path()), "project", "team-flow").unwrap();
    }
}
