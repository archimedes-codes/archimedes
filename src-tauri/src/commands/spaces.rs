//! Tauri commands for the space registry: the views the sidebar reads and the
//! dialog's folder check, alongside the writers the same UI drives — forgetting a
//! Space's bookkeeping row, rewriting the manual order of the list in one
//! transaction, and flipping a Space's trust flag (which also pushes the new
//! trust to that Space's running Workers). See `docs/roadmap/spaces.md` Task 4.
use std::sync::Arc;

use serde::Serialize;
use tauri::State;

use crate::agent::worker::manager::WorkerManager;
use crate::agent::SpacesError;
use crate::lever::remote::controller::ActiveTargetState;
use crate::storage::{Db, DbError};

/// The folder check + canonicalizer for the new-space dialog.
///
/// Returns the CANONICAL path and whether a space row already exists for
/// it. A typed `~/x` or a missing folder is an ERROR ("no such folder"),
/// not a `None`: the dialog shows it inline instead of letting a broken
/// path travel to `start_session`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceCheck {
    pub canonical_path: String,
    pub is_space: bool,
    pub has_board: bool,
}

/// Core logic for checking a folder path and space membership against the database.
pub fn resolve_space_for_path(db: &Db, path: &str) -> Result<SpaceCheck, SpacesError> {
    let canonical =
        std::fs::canonicalize(path).map_err(|_| SpacesError::FolderNotFound(path.to_string()))?;
    if !canonical.is_dir() {
        return Err(SpacesError::NotAFolder(path.to_string()));
    }
    let p = canonical.display().to_string();
    let is_space = db
        .find_space(&p)
        .map_err(|e| SpacesError::Database(e.to_string()))?
        .is_some();
    let has_board = db
        .space_has_board(&p)
        .map_err(|e| SpacesError::Database(e.to_string()))?;
    Ok(SpaceCheck {
        canonical_path: p,
        is_space,
        has_board,
    })
}

#[tauri::command]
pub async fn space_for_path(
    state: State<'_, Arc<Db>>,
    path: String,
) -> Result<SpaceCheck, SpacesError> {
    // Canonicalizing a path is blocking (disk I/O), so it runs on a worker
    // thread — the SAME `tauri::async_runtime::spawn_blocking` the file rule in
    // `commands/files/mod.rs` prescribes, not `tokio::task::spawn_blocking`,
    // which also compiles but would make one file speak two dialects.
    // `resolve_space_for_path` stays a sync `pub fn`: the in-file tests call it
    // directly. The `JoinError` arm is UNTESTABLE (the closure is pure against
    // an `Arc<Db>` + owned `path`, so it panics only on a genuine lock poison —
    // the same class `files/mod.rs` documents); it is stated, not implied.
    let db = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || resolve_space_for_path(&db, &path))
        .await
        .map_err(|join| SpacesError::Other(join.to_string()))?
}

/// All spaces, in the user's manual order (`sort_order`; see `Db::list_spaces`).
#[tauri::command]
pub async fn list_spaces(
    state: State<'_, Arc<Db>>,
    active: State<'_, Arc<ActiveTargetState>>,
) -> Result<Vec<crate::storage::SpaceRow>, SpacesError> {
    if let Some(controller) = active.controller() {
        let value = controller
            .get_json("/remote/v1/spaces")
            .await
            .map_err(SpacesError::Other)?;
        return serde_json::from_value(value).map_err(|e| SpacesError::Other(e.to_string()));
    }
    state
        .list_spaces()
        .map_err(|e| SpacesError::Database(e.to_string()))
}

/// "Forget this space" — deletes the bookkeeping row only (conversations
/// stay stored; design decision). No-op if the row is already gone.
///
/// REFUSED on Remote: the target's route table does not mount a delete route
/// (R1/read-only), so the command refuses locally with a clear error rather
/// than silently doing nothing.
#[tauri::command]
pub async fn delete_space(
    state: State<'_, Arc<Db>>,
    active: State<'_, Arc<ActiveTargetState>>,
    path: String,
) -> Result<(), SpacesError> {
    active
        .ensure_local("delete_space")
        .map_err(SpacesError::Other)?;
    state
        .delete_space(&path)
        .map_err(|e| SpacesError::Database(e.to_string()))
}

/// Rewrite the manual order of the spaces in ONE transaction (only a drag
/// calls this — ADR 0075).
///
/// Keyed by `paths`, not ids: the `spaces` table's key IS the canonical path
/// (`space_key`), and the values arriving from `list_spaces` are already that
/// stored key. The command layer deliberately does NOT re-canonicalize — a
/// folder that vanished mid-drag would then be silently skipped and leave a
/// PARTIAL renumber behind, the worst outcome (see `Db::reorder_spaces`).
#[tauri::command]
pub async fn reorder_spaces(
    state: State<'_, Arc<Db>>,
    active: State<'_, Arc<ActiveTargetState>>,
    paths: Vec<String>,
) -> Result<(), SpacesError> {
    active
        .ensure_local("reorder_spaces")
        .map_err(SpacesError::Other)?;
    reorder_space_rows(&state, &paths).map_err(|e| SpacesError::Database(e.to_string()))
}

pub(crate) fn reorder_space_rows(db: &Db, paths: &[String]) -> Result<(), DbError> {
    db.reorder_spaces(paths)
}

/// Set (or clear) a space's trust flag (Trusted Space, ADR 0010).
/// No-op if the row is missing — still a SUCCESS (the shield's optimistic
/// update just has nothing to persist; the no-op is logged, not silent).
///
/// ALSO (the Spaces-UI mid-session trust toggle — ADR 0025): after the
/// `db` write, send `Config { trusted }` to every RUNNING Worker in the
/// affected Space (the Worker's `StaticTrustSource` flip — the live
/// lookup half; the `trust-space` permission-outcome path is the separate
/// `respond_permission` `db` write + flip). A mid-session toggle for a
/// session in ANOTHER space is unaffected (the `cwd` match).
#[tauri::command]
pub async fn set_space_trusted(
    state: State<'_, Arc<Db>>,
    wm: State<'_, Arc<WorkerManager>>,
    active: State<'_, Arc<ActiveTargetState>>,
    path: String,
    trusted: bool,
) -> Result<(), SpacesError> {
    active
        .ensure_local("set_space_trusted")
        .map_err(SpacesError::Other)?;
    // `Db::set_space_trusted` canonicalizes the path (blocking disk I/O) via
    // `space_key` in `storage/db/seams.rs`, so the whole `Db` call runs on a worker
    // thread — the SAME `tauri::async_runtime::spawn_blocking` the file rule in
    // `commands/files/mod.rs` prescribes, not `tokio::task::spawn_blocking`.
    // The wrap lives HERE in the command file: the canonicalize is deep inside
    // `Db`/`space_key`, and the storage layer is intentionally untouched.
    // `wm.send_config_to_space` stays OUTSIDE the closure (no filesystem, and a
    // `State` must not be moved into it). The `JoinError` arm is UNTESTABLE —
    // the closure is pure against an `Arc<Db>` + owned `path`; it is stated,
    // not implied, and mapped rather than left silent.
    let db = state.inner().clone();
    // `path` is cloned because the closure is `move`: the ORIGINAL stays in
    // scope for the post-await uses below (`wm.send_config_to_space`, the
    // no-op log line). `trusted` is `bool` — `Copy`, no clone needed.
    let path_for_db = path.clone();
    let set =
        tauri::async_runtime::spawn_blocking(move || db.set_space_trusted(&path_for_db, trusted))
            .await
            .map_err(|join| SpacesError::Other(join.to_string()))?;
    match set {
        Ok(true) => {
            // The running-Workers `config` update (the `StaticTrustSource`
            // flip — a dead / absent Worker is a no-op, not an error).
            wm.send_config_to_space(&path, trusted);
            Ok(())
        }
        Ok(false) => {
            eprintln!("set_space_trusted: no space row for {path} (no-op)");
            Ok(())
        }
        Err(e) => Err(SpacesError::Database(e.to_string())),
    }
}

/// Core logic for ensuring the user-level `.agents` directory exists under `home`.
pub fn resolve_agents_dir_in(home: &std::path::Path) -> Result<String, SpacesError> {
    let agents_dir = home.join(".agents");
    std::fs::create_dir_all(&agents_dir).map_err(|e| {
        SpacesError::Other(format!("Could not create {}: {e}", agents_dir.display()))
    })?;
    let canonical = std::fs::canonicalize(&agents_dir).unwrap_or(agents_dir);
    Ok(canonical.display().to_string())
}

/// Ensure the user-level `~/.agents` directory exists and return its canonical path.
/// Used by the onboarding skills walkthrough so its chat session starts directly
/// inside the user-level skills/agents root.
#[tauri::command]
pub async fn ensure_agents_dir() -> Result<String, SpacesError> {
    tauri::async_runtime::spawn_blocking(|| {
        let home = crate::skills::home_dir()
            .ok_or_else(|| SpacesError::Other("Could not determine home directory".to_string()))?;
        resolve_agents_dir_in(&home)
    })
    .await
    .map_err(|join| SpacesError::Other(join.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_for_path_nonexistent_returns_folder_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("test.db");
        let db = Db::open(&db_path).unwrap();

        let nonexistent = dir.path().join("nonexistent_folder_12345");
        let path_str = nonexistent.to_str().unwrap();
        let err = resolve_space_for_path(&db, path_str).unwrap_err();
        assert_eq!(err.kind(), "folder_not_found");
        assert_eq!(err.to_string(), format!("no such folder: {path_str}"));
    }

    #[test]
    fn space_for_path_file_returns_not_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("file.txt");
        std::fs::write(&file_path, "content").unwrap();
        let db_path = dir.path().join("test.db");
        let db = Db::open(&db_path).unwrap();

        let path_str = file_path.to_str().unwrap();
        let err = resolve_space_for_path(&db, path_str).unwrap_err();
        assert_eq!(err.kind(), "not_a_folder");
        assert_eq!(err.to_string(), format!("not a folder: {path_str}"));
    }

    #[test]
    fn space_for_path_directory_checks_space_membership() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("space_dir");
        std::fs::create_dir(&folder).unwrap();
        let db_path = dir.path().join("test.db");
        let db = Db::open(&db_path).unwrap();

        let path_str = folder.to_str().unwrap();
        let check = resolve_space_for_path(&db, path_str).unwrap();
        assert_eq!(
            check.canonical_path,
            std::fs::canonicalize(&folder)
                .unwrap()
                .display()
                .to_string()
        );
        assert!(!check.is_space);

        // Mark it as a space in DB
        db.upsert_space(&check.canonical_path, false).unwrap();
        let check_after = resolve_space_for_path(&db, path_str).unwrap();
        assert!(check_after.is_space);
    }

    /// (ADR 0075) `reorder_space_rows` writes the slice in the GIVEN order: the
    /// paths arrive as `[c, a, b]` and `list_spaces` reads that back verbatim, so
    /// the command layer cannot sort or reorder a tab-strip drag. The paths are
    /// the STORED keys (the canonical paths `list_spaces` returns) — the command
    /// layer deliberately does NOT re-canonicalize, so the test feeds exactly
    /// what the frontend would send. Also proves the
    /// `Vec<String> → &[String]` deref the `#[tauri::command]` wrapper needs.
    #[test]
    fn reorder_space_rows_writes_the_slice_in_given_order() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("test.db")).unwrap();
        // `space_key` canonicalizes, so the folders must EXIST.
        let mut keys: Vec<String> = Vec::new();
        for name in ["a", "b", "c"] {
            let folder = dir.path().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            db.upsert_space(folder.to_str().unwrap(), false).unwrap();
            keys.push(
                std::fs::canonicalize(&folder)
                    .unwrap()
                    .display()
                    .to_string(),
            );
        }
        let [a, b, c] = <[String; 3]>::try_from(keys).expect("three space keys");

        reorder_space_rows(&db, &[c.clone(), a.clone(), b.clone()])
            .expect("reorder_space_rows should succeed");

        let listed: Vec<String> = db
            .list_spaces()
            .expect("list_spaces should succeed")
            .into_iter()
            .map(|s| s.path)
            .collect();
        assert_eq!(
            listed,
            vec![c, a, b],
            "the given slice order IS the stored order"
        );
    }

    #[test]
    fn resolve_agents_dir_in_creates_and_returns_canonical_path() {
        let dir = tempfile::tempdir().unwrap();
        let expected = dir.path().join(".agents");
        assert!(!expected.exists());

        let resolved = resolve_agents_dir_in(dir.path()).expect("should create .agents");
        assert!(expected.is_dir());
        assert_eq!(
            resolved,
            std::fs::canonicalize(&expected)
                .unwrap()
                .display()
                .to_string()
        );

        // Idempotent on a second call.
        let again = resolve_agents_dir_in(dir.path()).expect("second call should succeed");
        assert_eq!(again, resolved);
    }
}
