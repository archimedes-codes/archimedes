//! Repository asset discovery and sync for the skill-remotes pipeline.
//!
//! Discovers skills (`SKILL.md` / `skills/*/SKILL.md`), agent definitions
//! (`agents/*.md` or root-level frontmatter `*.md`), and workflow documents
//! (`workflows/<slug>/workflow.json`) inside a cloned repository, and copies
//! them into `~/.agents/skills/<name>/`, `~/.agents/agents/<file>`, and
//! `~/.agents/workflows/<slug>/workflow.json` using regular file copies
//! (never symlinks). Workflows are synced through the shared guarded
//! save/delete helpers and a stricter collision policy than skills/agents:
//! an unowned or other-remote-owned destination is refused before any write.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::registry::is_safe_entry_name;
use crate::commands::workflow_file_store::{
    delete_workflow_file_guarded, is_valid_workflow_slug, read_scanned_workflow_file,
    refuse_symlinked_dir, refuse_symlinked_file, save_workflow_file_guarded, WORKFLOW_FILENAME,
};

pub(super) struct RepoAssets {
    pub skills: Vec<(String, PathBuf)>,
    pub agents: Vec<(String, PathBuf)>,
    /// `(slug, slug_dir)` for each valid direct child of `<clone>/workflows/`.
    pub workflows: Vec<(String, PathBuf)>,
}

fn frontmatter_name(skill_md: &Path) -> Option<String> {
    let raw = fs::read_to_string(skill_md).ok()?;
    let rest = raw
        .strip_prefix("---\n")
        .or_else(|| raw.strip_prefix("---\r\n"))?;
    for line in rest.lines() {
        let trimmed = line.trim();
        if trimmed == "---" {
            break;
        }
        if let Some(val) = trimmed.strip_prefix("name:") {
            let unquoted = val.trim().trim_matches('"').trim_matches('\'').trim();
            if is_safe_entry_name(unquoted) {
                return Some(unquoted.to_string());
            }
        }
    }
    None
}

fn collect_skill_dirs(parent: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();

    for dir in dirs {
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let skill_md = dir.join("SKILL.md");
        if skill_md.is_file() {
            if is_safe_entry_name(name) {
                out.push((name.to_string(), dir));
            }
        } else {
            // One extra level (e.g. `skills/<category>/<skill>/SKILL.md`)
            let Ok(sub_entries) = fs::read_dir(&dir) else {
                continue;
            };
            let mut sub_dirs: Vec<PathBuf> = sub_entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            sub_dirs.sort();
            for sub in sub_dirs {
                let Some(sub_name) = sub.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if is_safe_entry_name(sub_name) && sub.join("SKILL.md").is_file() {
                    out.push((sub_name.to_string(), sub));
                }
            }
        }
    }
}

fn is_doc_markdown_name(file_name: &str) -> bool {
    matches!(
        file_name.to_ascii_lowercase().as_str(),
        "readme.md"
            | "agents.md"
            | "claude.md"
            | "changelog.md"
            | "license.md"
            | "contributing.md"
            | "skill.md"
    )
}

fn has_agent_frontmatter(path: &Path) -> bool {
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    let Some(rest) = raw
        .strip_prefix("---\n")
        .or_else(|| raw.strip_prefix("---\r\n"))
    else {
        return false;
    };
    for line in rest.lines() {
        let trimmed = line.trim();
        if trimmed == "---" {
            return false;
        }
        if trimmed.starts_with("name:")
            || trimmed.starts_with("description:")
            || trimmed.starts_with("tools:")
            || trimmed.starts_with("model:")
        {
            return true;
        }
    }
    false
}

fn collect_agent_files(dir: &Path, require_frontmatter: bool, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    for file in files {
        let Some(file_name) = file.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !file_name.ends_with(".md")
            || is_doc_markdown_name(file_name)
            || !is_safe_entry_name(file_name)
        {
            continue;
        }
        if require_frontmatter && !has_agent_frontmatter(&file) {
            continue;
        }
        out.push((file_name.to_string(), file));
    }
}

/// Discover workflow documents inside `<clone>/workflows/`.
///
/// Only DIRECT children count: a real directory (not a symlink) whose name
/// passes the shared workflow slug validation and whose `workflow.json`
/// passes the shared bounded, regular-file, non-symlink, UTF-8 read helper.
/// Symlinked slug directories/files, files over the 1 MiB limit, nested
/// directories, and extra files are all ignored.
fn collect_workflow_dirs(repo_dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let workflows_dir = repo_dir.join("workflows");
    let Ok(entries) = fs::read_dir(&workflows_dir) else {
        return;
    };
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    dirs.sort();

    for dir in dirs {
        // entry.file_type() does NOT follow links, so a symlinked slug
        // directory is refused here rather than discovered through it.
        let Ok(file_type) = fs::symlink_metadata(&dir).map(|m| m.file_type()) else {
            continue;
        };
        if !file_type.is_dir() || file_type.is_symlink() {
            continue;
        }
        let Some(slug) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !is_valid_workflow_slug(slug) {
            continue;
        }
        // The shared scan helper refuses symlinked files, non-regular files,
        // and reads at most WORKFLOW_SCAN_READ_LIMIT bytes as UTF-8.
        if read_scanned_workflow_file(&dir.join(WORKFLOW_FILENAME)).is_none() {
            continue;
        }
        out.push((slug.to_string(), dir));
    }
}

/// Discover skills, agents, and workflows inside a cloned repository.
pub(super) fn discover_repo_assets(repo_dir: &Path, fallback_name: &str) -> RepoAssets {
    let mut skills: Vec<(String, PathBuf)> = Vec::new();
    let root_skill = repo_dir.join("SKILL.md");
    if root_skill.is_file() {
        let fallback_slug = fallback_name.rsplit('/').next().unwrap_or(fallback_name);
        let name = frontmatter_name(&root_skill)
            .or_else(|| is_safe_entry_name(fallback_slug).then(|| fallback_slug.to_string()))
            .unwrap_or_else(|| "skill".to_string());
        skills.push((name, repo_dir.to_path_buf()));
    } else if repo_dir.join("skills").is_dir() {
        collect_skill_dirs(&repo_dir.join("skills"), &mut skills);
    } else {
        collect_skill_dirs(repo_dir, &mut skills);
    }

    // Deduplicate skill names keeping first seen.
    let mut seen_skills = HashSet::new();
    skills.retain(|(name, _)| seen_skills.insert(name.clone()));

    let mut agents: Vec<(String, PathBuf)> = Vec::new();
    let agents_dir = repo_dir.join("agents");
    if agents_dir.is_dir() {
        collect_agent_files(&agents_dir, false, &mut agents);
    } else if !root_skill.is_file() {
        // Agent-only repos often place frontmatter-bearing `*.md` definitions
        // right at the repository root.
        collect_agent_files(repo_dir, true, &mut agents);
    }

    let mut workflows: Vec<(String, PathBuf)> = Vec::new();
    collect_workflow_dirs(repo_dir, &mut workflows);

    RepoAssets {
        skills,
        agents,
        workflows,
    }
}

fn copy_dir_filtered(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("Failed to create {}: {e}", dst.display()))?;
    let entries =
        fs::read_dir(src).map_err(|e| format!("Failed to read {}: {e}", src.display()))?;
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        if file_name == ".git" {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&file_name);
        let meta = entry
            .metadata()
            .map_err(|e| format!("Failed to inspect {}: {e}", from.display()))?;
        if meta.is_dir() {
            copy_dir_filtered(&from, &to)?;
        } else if meta.is_file() {
            fs::copy(&from, &to).map_err(|e| {
                format!("Failed to copy {} to {}: {e}", from.display(), to.display())
            })?;
        }
    }
    Ok(())
}

pub(super) fn sync_assets_to_agents_dir(
    agents_root: &Path,
    skills: &[(String, PathBuf)],
    agents: &[(String, PathBuf)],
    prev_skills: &[String],
    prev_agents: &[String],
    other_owned_skills: &HashSet<String>,
    other_owned_agents: &HashSet<String>,
) -> Result<(Vec<String>, Vec<String>), String> {
    let skills_root = agents_root.join("skills");
    let agents_defs_root = agents_root.join("agents");

    if !skills.is_empty() {
        fs::create_dir_all(&skills_root)
            .map_err(|e| format!("Failed to create {}: {e}", skills_root.display()))?;
    }
    if !agents.is_empty() {
        fs::create_dir_all(&agents_defs_root)
            .map_err(|e| format!("Failed to create {}: {e}", agents_defs_root.display()))?;
    }

    let mut installed_skills = Vec::with_capacity(skills.len());
    for (name, src_dir) in skills {
        let dst = skills_root.join(name);
        if dst.exists() {
            fs::remove_dir_all(&dst).map_err(|e| format!("Failed to replace skill {name}: {e}"))?;
        }
        copy_dir_filtered(src_dir, &dst)?;
        installed_skills.push(name.clone());
    }

    let current_skill_set: HashSet<&str> = installed_skills.iter().map(String::as_str).collect();
    for old in prev_skills {
        if !current_skill_set.contains(old.as_str())
            && !other_owned_skills.contains(old)
            && is_safe_entry_name(old)
        {
            let stale = skills_root.join(old);
            if stale.exists() {
                let _ = fs::remove_dir_all(&stale);
            }
        }
    }

    let mut installed_agents = Vec::with_capacity(agents.len());
    for (file_name, src_file) in agents {
        let dst = agents_defs_root.join(file_name);
        fs::copy(src_file, &dst).map_err(|e| format!("Failed to copy agent {file_name}: {e}"))?;
        installed_agents.push(file_name.clone());
    }

    let current_agent_set: HashSet<&str> = installed_agents.iter().map(String::as_str).collect();
    for old in prev_agents {
        if !current_agent_set.contains(old.as_str())
            && !other_owned_agents.contains(old)
            && is_safe_entry_name(old)
        {
            let stale = agents_defs_root.join(old);
            if stale.exists() {
                let _ = fs::remove_file(&stale);
            }
        }
    }

    Ok((installed_skills, installed_agents))
}

/// Preflight every workflow source and destination BEFORE writing any
/// workflow. For each slug:
/// - refuse if the destination directory or `workflow.json` exists and the
///   slug is not in this remote's previous `installed_workflows`;
/// - refuse if another remote owns the slug, even if it also appears stale
///   in this remote's list — another remote's ownership never authorizes
///   overwrite;
/// - refuse symlinked destination directories/files for every write, not
///   only owned updates. A planted link inside a destination directory that
///   does not exist yet is otherwise invisible to the collision check and
///   fails only after earlier workflows have already been written.
///
/// Source reads are preflighted here too: discovery normally validates them,
/// but sync is a separate seam and must not leave earlier writes behind when
/// a later source can no longer be read.
///
/// The error names the slug; every pre-existing destination is left
/// untouched because nothing has been written yet.
fn preflight_workflow_destinations(
    workflows_root: &Path,
    workflows: &[(String, PathBuf)],
    prev_workflows: &[String],
    other_owned_workflows: &HashSet<String>,
) -> Result<(), String> {
    let prev_set: HashSet<&str> = prev_workflows.iter().map(String::as_str).collect();
    for (slug, src_dir) in workflows {
        let dir = workflows_root.join(slug);
        let file_path = dir.join(WORKFLOW_FILENAME);
        let dir_exists = dir.symlink_metadata().is_ok();
        let file_exists = file_path.symlink_metadata().is_ok();

        if other_owned_workflows.contains(slug) {
            return Err(format!(
                "Workflow '{slug}' is owned by another installed remote; refusing to overwrite it"
            ));
        }
        if (dir_exists || file_exists) && !prev_set.contains(slug.as_str()) {
            return Err(format!(
                "Refusing to install workflow '{slug}': destination {} already exists and is not owned by this remote",
                if file_exists { &file_path } else { &dir }.display()
            ));
        }
        // Apply the same save guards to every destination. The collision
        // check above deliberately treats a newly created slug directory as
        // fresh, so a pre-existing symlink planted inside it must still be
        // refused before any earlier workflow is written.
        refuse_symlinked_dir(&dir, "save")?;
        refuse_symlinked_file(&file_path, "save")?;
        if read_scanned_workflow_file(&src_dir.join(WORKFLOW_FILENAME)).is_none() {
            return Err(format!("Failed to read workflow source for '{slug}'"));
        }
    }
    Ok(())
}

/// A snapshot of one workflow destination before this operation changes it.
struct WorkflowSnapshot {
    dir_existed: bool,
    file: Option<Vec<u8>>,
}

impl WorkflowSnapshot {
    fn read(dir: &Path) -> Result<Self, String> {
        refuse_symlinked_dir(dir, "snapshot")?;
        let dir_existed = match dir.symlink_metadata() {
            Ok(metadata) if !metadata.file_type().is_dir() => {
                // A non-directory at the slug path is a pre-existing user
                // object. Leave it for the guarded save to reject without
                // reading through it or changing it during rollback.
                return Ok(Self {
                    dir_existed: true,
                    file: None,
                });
            }
            Ok(_) => true,
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            Err(error) => {
                return Err(format!("Failed to inspect {}: {error}", dir.display()));
            }
        };
        let file_path = dir.join(WORKFLOW_FILENAME);
        refuse_symlinked_file(&file_path, "snapshot")?;
        let file = match file_path.symlink_metadata() {
            Ok(metadata) if metadata.file_type().is_file() => Some(
                fs::read(&file_path)
                    .map_err(|e| format!("Failed to snapshot {}: {e}", file_path.display()))?,
            ),
            // A directory or other non-regular destination is left untouched;
            // the guarded save will report the write failure instead.
            Ok(_) => None,
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => {
                return Err(format!(
                    "Failed to inspect {}: {error}",
                    file_path.display()
                ));
            }
        };
        Ok(Self { dir_existed, file })
    }

    fn restore(&self, dir: &Path) {
        if dir.symlink_metadata().is_ok_and(|metadata| {
            metadata.file_type().is_symlink() || !metadata.file_type().is_dir()
        }) {
            return;
        }
        if self.dir_existed && dir.symlink_metadata().is_err() {
            let _ = fs::create_dir(dir);
        }
        let file_path = dir.join(WORKFLOW_FILENAME);
        if let Some(content) = &self.file {
            let metadata = file_path.symlink_metadata();
            if metadata
                .as_ref()
                .is_ok_and(|metadata| metadata.file_type().is_file())
                || metadata
                    .as_ref()
                    .is_err_and(|error| error.kind() == ErrorKind::NotFound)
            {
                let _ = fs::write(&file_path, content);
            }
        } else if file_path
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.file_type().is_file())
        {
            let _ = fs::remove_file(&file_path);
        }
        if !self.dir_existed
            && dir
                .symlink_metadata()
                .is_ok_and(|metadata| metadata.file_type().is_dir())
        {
            let _ = fs::remove_dir(dir);
        }
    }
}

/// An uncommitted workflow sync rolls back on drop. Commands must call
/// `commit` only after the registry save succeeds.
pub(super) struct WorkflowSyncTransaction {
    snapshots: Vec<(PathBuf, WorkflowSnapshot)>,
    installed: Vec<String>,
    committed: bool,
}

impl WorkflowSyncTransaction {
    pub(super) fn installed(&self) -> &[String] {
        &self.installed
    }

    pub(super) fn commit(mut self) -> Vec<String> {
        self.committed = true;
        std::mem::take(&mut self.installed)
    }

    fn rollback(&mut self) {
        for (dir, snapshot) in self.snapshots.iter().rev() {
            snapshot.restore(dir);
        }
    }
}

impl Drop for WorkflowSyncTransaction {
    fn drop(&mut self) {
        if !self.committed {
            self.rollback();
        }
    }
}

/// Sync workflow documents into `<agents_root>/workflows/<slug>/workflow.json`.
///
/// The returned transaction is uncommitted until the caller saves the new
/// registry. Dropping it rolls back writes and stale cleanup, restoring prior
/// regular files and removing only paths created by this operation. Symlinks
/// and extra user files are never recursively removed.
pub(super) fn sync_workflows_to_agents_dir(
    agents_root: &Path,
    workflows: &[(String, PathBuf)],
    prev_workflows: &[String],
    other_owned_workflows: &HashSet<String>,
) -> Result<WorkflowSyncTransaction, String> {
    sync_workflows_to_agents_dir_impl(
        agents_root,
        workflows,
        prev_workflows,
        other_owned_workflows,
        save_workflow_file_guarded,
    )
}

/// Test-only seam for injecting a filesystem race between preflight and an
/// individual save. It is absent from production builds.
#[cfg(test)]
pub(super) fn sync_workflows_to_agents_dir_with_save<F>(
    agents_root: &Path,
    workflows: &[(String, PathBuf)],
    prev_workflows: &[String],
    other_owned_workflows: &HashSet<String>,
    save: F,
) -> Result<WorkflowSyncTransaction, String>
where
    F: FnMut(&Path, &str) -> Result<PathBuf, String>,
{
    sync_workflows_to_agents_dir_impl(
        agents_root,
        workflows,
        prev_workflows,
        other_owned_workflows,
        save,
    )
}

fn sync_workflows_to_agents_dir_impl<F>(
    agents_root: &Path,
    workflows: &[(String, PathBuf)],
    prev_workflows: &[String],
    other_owned_workflows: &HashSet<String>,
    mut save: F,
) -> Result<WorkflowSyncTransaction, String>
where
    F: FnMut(&Path, &str) -> Result<PathBuf, String>,
{
    let workflows_root = agents_root.join("workflows");

    preflight_workflow_destinations(
        &workflows_root,
        workflows,
        prev_workflows,
        other_owned_workflows,
    )?;

    let mut transaction = WorkflowSyncTransaction {
        snapshots: Vec::new(),
        installed: Vec::with_capacity(workflows.len()),
        committed: false,
    };
    let operation_result: Result<(), String> = (|| {
        for (slug, _) in workflows {
            let dir = workflows_root.join(slug);
            let snapshot = WorkflowSnapshot::read(&dir)?;
            transaction.snapshots.push((dir, snapshot));
        }
        for old in prev_workflows {
            if !workflows.iter().any(|(slug, _)| slug == old)
                && !other_owned_workflows.contains(old)
                && is_valid_workflow_slug(old)
            {
                let dir = workflows_root.join(old);
                let snapshot = WorkflowSnapshot::read(&dir)?;
                transaction.snapshots.push((dir, snapshot));
            }
        }

        for (slug, src_dir) in workflows {
            let dir = workflows_root.join(slug);
            let content = read_scanned_workflow_file(&src_dir.join(WORKFLOW_FILENAME))
                .ok_or_else(|| format!("Failed to read workflow source for '{slug}'"))?;
            save(&dir, &content)?;
            transaction.installed.push(slug.clone());
        }

        // Stale cleanup: only slugs previously owned by this remote, absent
        // from the current assets, and not claimed by another remote.
        let current_set: HashSet<&str> = transaction.installed.iter().map(String::as_str).collect();
        for old in prev_workflows {
            if !current_set.contains(old.as_str())
                && !other_owned_workflows.contains(old)
                && is_valid_workflow_slug(old)
            {
                delete_workflow_file_guarded(&workflows_root.join(old))?;
            }
        }
        Ok(())
    })();
    operation_result?;
    Ok(transaction)
}
