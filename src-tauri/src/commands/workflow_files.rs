//! Filesystem-backed workflows under `.agents/workflows/<slug>/workflow.json`
//! at both user scope (`~/.agents/workflows/`) and project scope
//! (`<space>/.agents/workflows/`).

use std::fs;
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
        let Ok(content) = fs::read_to_string(&file_path) else {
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
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create workflow directory {}: {e}", dir.display()))?;
    let file_path = dir.join(WORKFLOW_FILENAME);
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
    let file_path = dir.join(WORKFLOW_FILENAME);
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
        assert!(saved_user
            .path
            .ends_with(".agents/workflows/ralph-loop/workflow.json"));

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
        let readme = space.path().join(".agents/workflows/team-flow/README.md");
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
}
