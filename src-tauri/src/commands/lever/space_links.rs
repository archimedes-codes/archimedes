//! Space sync-link management commands.

use std::sync::Arc;

use tauri::State;

use crate::storage::{Db, SpaceSyncLink};

#[tauri::command]
pub async fn lever_list_space_links(db: State<'_, Arc<Db>>) -> Result<Vec<SpaceSyncLink>, String> {
    let spaces = db.list_spaces().map_err(|error| error.to_string())?;
    for space in spaces {
        if std::path::Path::new(&space.path).is_dir() {
            db.ensure_space_sync_key(&space.path)
                .map_err(|error| error.to_string())?;
        }
    }
    db.list_space_sync_links()
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn lever_set_space_sync_key(
    db: State<'_, Arc<Db>>,
    space_path: String,
    sync_key: String,
) -> Result<SpaceSyncLink, String> {
    db.set_space_sync_key(&space_path, &sync_key)
        .map_err(|error| error.to_string())
}
