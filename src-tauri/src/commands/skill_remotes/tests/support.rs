//! Shared test fixtures and utilities for skill-remotes tests.
//!
//! The only non-mirror child of `tests/` (ADR 0113): holds the git and
//! tempdir helpers several test children share.

use std::fs;
use std::path::Path;

/// Plant a symlink at `link` pointing at `target`, spelled for all three legs.
pub(super) fn symlink_to(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).expect("a symlink can be made");
    #[cfg(windows)]
    if target.is_dir() {
        std::os::windows::fs::symlink_dir(target, link).expect("a directory symlink");
    } else {
        std::os::windows::fs::symlink_file(target, link).expect("a file symlink");
    }
}

/// Run `git` in `dir` with a fixed author/committer identity, asserting success.
pub(super) fn git(dir: &Path, args: &[&str]) {
    let out = crate::agent::childproc::command_std("git")
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Tester")
        .env("GIT_AUTHOR_EMAIL", "tester@example.com")
        .env("GIT_COMMITTER_NAME", "Tester")
        .env("GIT_COMMITTER_EMAIL", "tester@example.com")
        .args(args)
        .output()
        .expect("git must be available for skill_remotes tests");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Build a minimal upstream kit repo: one skill (`skills/alpha/SKILL.md`), one
/// agent definition (`agents/scout.md`), and one workflow
/// (`workflows/ralph-full/workflow.json`), committed on `main`.
pub(super) fn init_skill_repo(dir: &Path) {
    fs::create_dir_all(dir.join("skills/alpha")).unwrap();
    let alpha = "---\nname: alpha\ndescription: Alpha v1\n---\nAlpha body v1\n";
    fs::write(dir.join("skills/alpha/SKILL.md"), alpha).unwrap();
    fs::create_dir_all(dir.join("agents")).unwrap();
    fs::write(
        dir.join("agents/scout.md"),
        "---\nname: scout\n---\nScout\n",
    )
    .unwrap();
    fs::create_dir_all(dir.join("workflows/ralph-full")).unwrap();
    fs::write(
        dir.join("workflows/ralph-full/workflow.json"),
        "{\"name\":\"Ralph Full v1\"}",
    )
    .unwrap();
    git(dir, &["init", "-b", "main"]);
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", "initial"]);
}
