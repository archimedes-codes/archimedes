//! `lever-device.json`: the Lever DEVICE credential, one record per install.
//!
//! The file lives in the platform **DATA** dir, `archimedes/lever-device.json`
//! ([`credential_path`]) — the same directory as `mcp-auth.json` and
//! `provider-auth.json`, and NEVER the config dir. The rule is quoted from
//! `crates/archimedes-codes-harness-core/src/provider_auth/store.rs`'s
//! `auth_file_path`, which states it and forbids "fixing" it: the spec's
//! `~/.archimedes` shorthand means the DATA dir, because on Linux `config_dir`
//! is `~/.config/archimedes`, a DIFFERENT directory.
//!
//! The mode story is that file's, reproduced rather than invented: `0600` at
//! CREATION (`create_new` + `mode(0o600)`, see [`open_private`]) — never
//! chmod-after-write — a `0700` parent dir **only when this call created it**,
//! and an empty path refused before anything is written. Three things are
//! copied verbatim from `provider_auth::store` and one is deliberately NOT
//! reused:
//!
//! 1. `dirs::data_dir().unwrap_or_else(|| PathBuf::from("."))` in [`credential_path`],
//!    survivable ONLY because [`create_credential_dir`] refuses an empty path —
//!    without that refusal the `"."` fallback would write a secret into the cwd.
//! 2. `open_private`'s `create_new(true)` + `mode(0o600)`, which closes the
//!    world-readable window between two syscalls that a chmod-after would not.
//! 3. The staging dance (`stage_with_retry` / [`Staging`] / `publish` / `Drop`)
//!    so a reader never observes a half-written document and a failed save
//!    leaves no secret-bearing litter.
//! 4. ⚠ `config.rs::write_settings_atomic` is NOT used here, on purpose. It
//!    exists to *preserve* the umask mode rather than tighten it (its own
//!    `#[cfg(unix)]` block copies the target's existing mode onto the temp
//!    before the rename, pinned by a test that seeds `0o640` and asserts it
//!    survives). Pointing it at a fresh token path would either WIDEN the file
//!    or fight that pin. Likewise the ~90 lines of staging are RE-IMPLEMENTED
//!    here rather than called from the engine: `provider_auth::store` is a
//!    different crate, its type (`ProviderAuthStore`) is not a generic blob,
//!    and adding a dependency edge to a helper not designed for a second
//!    consumer would be the worse of the two costs.
//!
//! ⚠ Nothing here is named `device_token`: `cli_sso::store_device_token` already
//! exists in the engine and means something else. This module's names are
//! [`LeverCredential`] / [`load`] / [`save`] / [`clear`].
//!
//! Known Windows limitation, carried from the precedent: the `#[cfg(unix)]`
//! mode arms are absent there, so the file inherits the user profile ACL (no
//! `#[cfg(windows)]` ACL code exists in this repo). The `#[cfg(not(unix))]`
//! arms below keep the Windows arm type-checking; note that neither local
//! proof actually reaches it — the host compiler strips `#[cfg(target_os =
//! "macos")]` and `cargo check --target x86_64-pc-windows-gnu` sets `unix =
//! false`, stripping `#[cfg(unix)]` too (two of three arms, see
//! `docs/features/macos-cfg-known-gaps.md`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// One install's Lever device credential — the whole `lever-device.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeverCredential {
    /// The deployment's base URL, so a stored token is never replayed against a
    /// different host.
    pub base_url: String,
    /// Shown exactly once by lever and never recoverable — only its SHA-256
    /// hash is stored server-side, so "a client that loses it must pair again".
    pub token: String,
    /// The `user_id` the device was minted under, read from
    /// `GET /v1/devices/current`'s owner. Empty means the device is OWNERLESS
    /// and every useful route 403s (D10) — stored, not inferred, because a
    /// 403 from the server cannot tell "wrong owner" from "no device".
    ///
    /// ⚠ **A CREDENTIAL WRITTEN BEFORE LEVER `0c02770` IS OWNERLESS AND MUST BE
    /// RE-PAIRED.** The route the sentence above cites did not return `owner_id`
    /// until that commit, so any `lever-device.json` written by an older build
    /// carries the empty string for a reason that has nothing to do with the
    /// device's real ownership — the server may well have an owner for it. The
    /// empty reading below is therefore unchanged AND the two causes are now
    /// distinguishable only by re-pairing, which is what
    /// `commands/lever.rs`'s `lever_pair` does: it REFUSES to write a credential
    /// when `owner_id` comes back empty, so from this build on a stored empty
    /// `owner_hint` means one of the two is true and both are answered by pairing
    /// again. Do NOT read this field as a cache that may be back-filled: it is
    /// the AAD's user half (`sync/engine.rs:37-40`), and a record sealed under an
    /// empty one never opens.
    pub owner_hint: String,
    /// Wall-clock epoch SECONDS the device was paired at (diagnostics: the
    /// pairing screen says when this install last paired).
    pub paired_at: i64,
}

/// The `lever-device.json` path: the platform DATA dir, resolved EXACTLY like
/// `provider_auth::store::auth_file_path()` (`dirs::data_dir()/archimedes/…`)
/// so the token sits BESIDE `mcp-auth.json` and `provider-auth.json`. The
/// spec's `~/.archimedes` shorthand means the DATA dir, never the config dir —
/// on Linux `config_dir` is `~/.config/archimedes`, a DIFFERENT directory. Do
/// NOT "fix" this to `config_dir`.
///
/// The `unwrap_or_else(|| PathBuf::from("."))` fallback is survivable only
/// because [`create_credential_dir`] refuses an empty path first; that pairing
/// is the point, not decoration.
pub fn credential_path() -> PathBuf {
    // The platform data dir, which is the one place `archimedes` is joined. See
    // `credential_path_in` for WHY the joining happens here and not there.
    credential_path_in(
        &dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("archimedes"),
    )
}

/// [`credential_path`]'s inner half, for a caller that already resolved the
/// resolved one — and for the tests, which is the reason this exists.
///
/// ⚠ **It exists because a test must not move the PROCESS environment to steer a
/// path.** `credential_path` reads `dirs::data_dir()`, which reads `XDG_DATA_HOME`
/// on Linux, so a test that wanted the credential somewhere else had only one
/// lever: `std::env::set_var`. That is process-global and it races every other
/// test that reads the data dir — `test_support`'s
/// `the_ci_data_dir_redirect_took_effect` asserts `dirs::data_dir()` is under
/// `ARCHIMEDES_TEST_DATA_DIR`, and `env_lock` does NOT protect it (the lock only
/// serialises the tests that TAKE it, and that test takes none). It reddened all
/// three CI legs that way. Taking a path as an argument removes the race instead
/// of serialising around it.
///
/// ⚠ **THE ARGUMENT IS THE DIRECTORY THE CREDENTIAL LIVES IN, and this function
/// appends ONLY the filename.** It used to append `archimedes` too, and `lib.rs`
/// passes a dir that ALREADY has that component (`dirs::data_dir()/archimedes`),
/// so the component was joined TWICE and `install` read
/// `<data>/archimedes/archimedes/lever-device.json` — a path nothing writes, which
/// made a paired device answer `NotPaired`. The bug survived a naming-only fix
/// because both spellings look like "the data dir"; the parameter is called
/// `credential_dir` so the disagreement cannot be hidden behind a name again.
/// THE PRODUCTION CREDENTIAL DIR — `dirs::data_dir()/archimedes`.
///
/// Exported so a caller like `lib.rs` reads the layout from ONE place instead of
/// rebuilding it: the doubled-component bug this replaced came from a caller that
/// knew the component and a helper that appended it again.
pub fn credential_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|p| p.join("archimedes"))
}

pub fn credential_path_in(credential_dir: &std::path::Path) -> PathBuf {
    credential_dir.join("lever-device.json")
}

/// Load the device credential, or `None` when it is ABSENT or CORRUPT.
///
/// `Option`, not `Result`, following `provider_auth::store::load`'s shape: a
/// corrupt token file means "not paired", not an error the user must act on —
/// the remedy for both is the same pairing flow, so there is nothing for a
/// caller to branch on and nothing to surface. It NEVER panics: every failure
/// (missing, unreadable, a directory, unparseable JSON, a missing field) is a
/// `None`.
///
/// Answering `None` for a parse failure is only survivable because [`save`]
/// publishes by rename: a reader can never observe a half-written document, so
/// a `None` means the file really is absent or really is corrupt, not that this
/// reader lost a race with a writer.
pub fn load(path: &Path) -> Option<LeverCredential> {
    let Ok(contents) = std::fs::read_to_string(path) else {
        // Absent is the ordinary first-run state — logged nowhere, because a
        // missing file is not news.
        return None;
    };
    match serde_json::from_str::<LeverCredential>(&contents) {
        Ok(cred) => Some(cred),
        Err(e) => {
            // A CORRUPT file is news: the install looks unpaired while a
            // secret-bearing document is still sitting on disk. Say so, and
            // leave the file alone until the next `save` rewrites it — `clear`
            // is the caller's decision, never `load`'s.
            crate::agent::debuglog::log(&format!(
                "lever: `{}` is unparseable — treating the device as unpaired (the file stays as \
                 it is until the next save rewrites it): {e}",
                path.display()
            ));
            None
        }
    }
}

/// Save the device credential (atomic: stage + rename; `0600` at creation on
/// unix; a missing parent dir is created `0700`; a write failure is `Err`).
///
/// The mechanism is `provider_auth::store::save` reproduced for the same
/// reasons: a plain `std::fs::write` TRUNCATES the target and then fills it, so
/// a concurrent reader can catch a half-written document — and because [`load`]
/// answers any parse failure with `None`, that reader would pair again and
/// overwrite a perfectly good token. A rename is atomic w.r.t. readers: they
/// see the old document or the new one, never a prefix of either. The staging
/// name is UNIQUE PER WRITE (pid + a process-global counter) and opened with
/// `create_new`, so a collision is a refusal, never a truncated overwrite of
/// another writer's file (see [`stage_with_retry`]).
///
/// `0600` is applied AT CREATION ([`open_private`]) rather than by a chmod
/// after the bytes are on disk: the `fs::write` + `set_permissions` shape
/// creates the staging file at the umask mode and the secret sits
/// world-readable between the two syscalls. So neither the staging file nor the
/// published file ever exists at the process umask's mode, and the dir this
/// creates for them is `0700` (see [`create_credential_dir`]) — `0755` from the
/// umask would let anyone LIST the names inside it.
///
/// `sync_all` is deliberately NOT called (the precedent's stance;
/// `config::write_settings_atomic`'s `sync_all` is a different,
/// settings-specific decision).
pub fn save(path: &Path, cred: &LeverCredential) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        create_credential_dir(parent)
            .map_err(|e| format!("creating the credentials dir failed: {e}"))?;
    }
    let contents =
        serde_json::to_string_pretty(cred).map_err(|e| format!("serializing failed: {e}"))?;
    stage_with_retry(&contents, || unique_tmp_path(path))?.publish(path)
}

/// Remove the device credential — "forget this device on this install".
///
/// Idempotent: a path that is already absent is `Ok(())`, because the state the
/// caller asked for (no stored credential) is the state that already holds.
/// Only a failure with something ON DISK to remove is `Err` — the secret-bearing
/// file must not be reported as forgotten while it is still there.
pub fn clear(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("removing the device credential failed: {e}")),
    }
}

/// The credentials' file mode (the file holds a token — not group- or
/// other-readable).
#[cfg(unix)]
const CREDENTIALS_MODE: u32 = 0o600;

/// How many staging names one save may try before giving up (see
/// [`stage_with_retry`]).
const STAGING_ATTEMPTS: u32 = 3;

/// Create the credentials dir, `0700` on unix when THIS call created it. An
/// existing dir keeps the mode its owner gave it — a re-chmod would silently
/// tighten a directory the user may have arranged deliberately, and "only when
/// we created it" is the rule that makes that difference impossible to get
/// wrong by accident.
///
/// An EMPTY path is refused rather than written into: `create_dir_all("")` is a
/// no-op success, so a credential named without a directory (a bare
/// `lever-device.json`) would otherwise land in the current working directory —
/// a caller bug that must be loud. This refusal is also what makes
/// [`credential_path`]'s `PathBuf::from(".")` fallback survivable.
fn create_credential_dir(path: &Path) -> std::io::Result<()> {
    if path.as_os_str().is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the credentials dir resolved to an empty path (a credentials file named without a \
             directory, e.g. `lever-device.json`) — it would land in the current working \
             directory; use the platform data dir path (`credential_path`)",
        ));
    }
    #[cfg(unix)]
    let existed = path.is_dir();
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    if !existed {
        use std::os::unix::fs::PermissionsExt;
        return std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    // The Windows arm: no mode concept here, and the parameter is unused once
    // the two `#[cfg(unix)]` blocks above are stripped. Without this the
    // `path` parameter would be dead and the arm would not compile clean.
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Open the staging file for one [`save`], PRIVATE from the first instant it
/// exists: `create_new` (refused if the name is taken) with mode `0600` on
/// unix, so no bytes are ever written to a file another user could read.
///
/// `create_new` is load-bearing twice over. It is what lets `mode()` apply AT
/// CREATION — the mode argument is an argument to the `open(2)` that creates the
/// inode, which a chmod afterwards cannot retro-actively make private. And it
/// is what turns a taken staging name into a refusal rather than a silent
/// truncation of another writer's file (the reason [`stage_with_retry`] exists).
fn open_private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(CREDENTIALS_MODE);
    }
    options.open(path)
}

/// Create the staging file, retrying ONLY on the one failure a fresh name can
/// cure: the staging name being taken. `create_new` REFUSES a taken name (that
/// is the point — see [`open_private`]), so a coincidence has to be survivable
/// rather than fatal: a file a killed process left behind, or a pid recycled
/// onto a counter that restarted at zero. Each attempt asks `next_name` for
/// another name, so the retry can never land on the same one twice, and a
/// second writer mid-save is simply stepped over. Every other error — the dir,
/// the write, the chmod — returns immediately, because a new name cannot cure
/// it.
fn stage_with_retry(
    contents: &str,
    mut next_name: impl FnMut() -> PathBuf,
) -> Result<Staging, String> {
    let mut last: Option<(PathBuf, String)> = None;
    let mut attempts = 0;
    for _ in 0..STAGING_ATTEMPTS {
        attempts += 1;
        let name = next_name();
        match Staging::create(&name, contents) {
            Ok(staging) => return Ok(staging),
            Err(e) if is_name_taken(&e) => last = Some((name, e)),
            Err(e) => return Err(e),
        }
    }
    let (last_name, last_error) =
        last.expect("the loop only ends by exhausting the attempts it recorded");
    Err(exhausted_staging_error(attempts, &last_name, &last_error))
}

/// The exhausted-retry message. `last_name` doubles as the example of the
/// pattern, so the operator can glob it literally.
fn exhausted_staging_error(attempts: u32, last_name: &Path, last_error: &str) -> String {
    format!(
        "staging the lever device credential failed after {attempts} attempts: every candidate \
         name was already taken ({last_error}). That is what a STALE staging file from a killed \
         save looks like — remove the leftovers matching `lever-device.<pid>.<counter>.json.tmp` \
         beside the credentials file (the last name this run tried was {}) and re-run",
        last_name.display()
    )
}

/// Is this `save` error the staging NAME being taken (the one failure worth
/// another attempt — see [`stage_with_retry`])? Both spellings are matched
/// because they differ by platform: `EEXIST` renders as "File exists (os error
/// 17)" on unix and as Windows' "Cannot create a file when that file already
/// exists. (os error 183)" — matching only the unix wording would silently
/// disable the retry on Windows.
fn is_name_taken(error: &str) -> bool {
    let e = error.to_lowercase();
    e.contains("file exists") || e.contains("already exists") || e.contains("os error 17")
}

/// The staging file of one [`save`], and the reason a failed publish leaves
/// nothing behind: it is created private and removed on EVERY exit that did not
/// rename it into place — a failed write, a failed chmod, a failed rename, or a
/// panic on the way.
#[derive(Debug)]
struct Staging {
    path: PathBuf,
}

impl Staging {
    /// Create the staging file (see [`open_private`]) and write `contents` into
    /// it. The guard is built on the line AFTER the file comes to exist, so
    /// there is no error path that can return while the file is alive.
    fn create(path: &Path, contents: &str) -> Result<Self, String> {
        let file =
            open_private(path).map_err(|e| format!("creating the staging file failed: {e}"))?;
        // The guard exists from THIS line onward: every later exit — an `Err`
        // return or a panic — removes the file.
        let staging = Self {
            path: path.to_path_buf(),
        };
        // `file` MOVES into `write_and_close`, so its handle is closed by the
        // time this returns — which matters for the guard: `Drop` runs here,
        // and a `remove_file` against a still-open handle is an error on
        // Windows (a sharing violation), which would put the litter right back.
        write_and_close(file, contents)?;
        // Belt-and-braces on unix: the mode came with the creation (see
        // [`open_private`]) — this is NOT a chmod-after-write that would widen
        // the private window — but a filesystem that ignores the create mode
        // (some FUSE / SMB mounts impose their own) would otherwise publish a
        // readable document.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(CREDENTIALS_MODE))
                .map_err(|e| format!("chmod 0600 failed: {e}"))?;
        }
        Ok(staging)
    }

    /// The atomic publish: rename the staging file onto the target. This
    /// consumes the guard — on success the staging path is already gone (the
    /// rename MOVED it, so the `Drop`'s `remove_file` is a harmless `ENOENT`)
    /// and on failure the `Drop` removes the secret-bearing litter.
    fn publish(self, target: &Path) -> Result<(), String> {
        std::fs::rename(&self.path, target).map_err(|e| format!("renaming into place failed: {e}"))
    }
}

/// Write the document into the freshly-created staging file and CLOSE the
/// handle. It takes the handle BY VALUE so the close happens here — before any
/// [`Staging`] `Drop` can try to remove the path.
fn write_and_close(mut file: std::fs::File, contents: &str) -> Result<(), String> {
    use std::io::Write;
    if let Err(e) = file
        .write_all(contents.as_bytes())
        .and_then(|()| file.flush())
    {
        return Err(format!("writing failed: {e}"));
    }
    drop(file);
    Ok(())
}

impl Drop for Staging {
    fn drop(&mut self) {
        // Best-effort: there is nothing else to do with a file nobody else can
        // read, and the next save picks a fresh unique name.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A unique temp path next to `path` for one [`save`] write (the same stem +
/// extension, so a `.json` target still gets a `.json` temp file). Unique
/// across processes (pid) AND across concurrent threads of this process (a
/// counter) — see [`save`].
fn unique_tmp_path(path: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("lever-device");
    let extension = path.extension().and_then(|s| s.to_str());
    let name = match extension {
        Some(ext) => format!("{stem}.{pid}.{seq}.{ext}.tmp"),
        None => format!("{stem}.{pid}.{seq}.tmp"),
    };
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device credential for the storage tests.
    fn credential(owner: &str) -> LeverCredential {
        LeverCredential {
            base_url: "https://lever.example".to_string(),
            token: format!("tok-{owner}"),
            owner_hint: owner.to_string(),
            paired_at: 1_760_000_000,
        }
    }

    /// The target's inode (`0` for a path that does not exist — no real inode
    /// is ever `0`).
    #[cfg(unix)]
    fn inode_of(path: &Path) -> u64 {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).map_or(0, |m| m.ino())
    }

    /// Every `*.tmp` path in `dir` (the staging files alive right now). Gated
    /// `#[cfg(unix)]` like `inode_of`: both callers assert the no-litter
    /// property on the Unix arms, so on Windows this helper would be dead code.
    #[cfg(unix)]
    fn staging_files(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .expect("the dir is readable")
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s == "tmp")
            })
            .collect()
    }

    #[cfg(unix)]
    fn mode_of(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .expect("metadata")
            .permissions()
            .mode()
    }

    /// The acceptance criterion that closes the world-readable window: the file
    /// is `0600` AT CREATION, so there is no instant at which it exists at the
    /// umask's mode.
    #[cfg(unix)]
    #[test]
    fn storage_is_0600_on_unix() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("lever-device.json");
        save(&path, &credential("u1")).expect("saves");
        assert_eq!(
            mode_of(&path) & 0o777,
            0o600,
            "the file is 0600 at creation, not at the umask's mode"
        );
    }

    /// A save publishes by RENAMING, so the published file is a DIFFERENT inode
    /// every time — a truncate-in-place `fs::write` would keep the same inode
    /// and let a concurrent reader catch a half-written document (which `load`
    /// would answer with `None`, and that reader would pair again over a good
    /// token: a non-recoverable secret lost to a torn read).
    #[cfg(unix)]
    #[test]
    fn atomic_save_publishes_by_rename() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("lever-device.json");
        save(&path, &credential("u1")).expect("the first save");
        let first = inode_of(&path);
        assert_ne!(first, 0, "the published file exists");
        save(&path, &credential("u2")).expect("the second save");
        let second = inode_of(&path);
        assert_ne!(
            first, second,
            "the second save published by rename (a NEW inode), not by truncating the old file"
        );
        assert!(
            staging_files(dir.path()).is_empty(),
            "a successful save leaves no staging litter"
        );
        assert_eq!(
            load(&path).map(|c| c.owner_hint),
            Some("u2".to_string()),
            "what the second save published is what loads"
        );
    }

    /// Every exit that does not rename must clean up (the [`Staging`] `Drop`) —
    /// a failed save of a SECRET-BEARING document must leave nothing.
    #[test]
    fn failed_save_leaves_no_staging_litter() {
        let dir = tempfile::tempdir().expect("a temp dir");

        // The real error path: the parent dir goes out of the writer's hands, so
        // the staging open fails and the save reports it.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.path().join("lever-device.json");
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500))
                .expect("the dir goes read-only");
            let r = save(&path, &credential("u1"));
            // Restore the mode BEFORE any assertion can bail (a failing test
            // must not leave a dir the temp-dir cleanup cannot remove).
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))
                .expect("the dir comes back");
            match r {
                // A root run (or a mount that ignores the dir mode) has nothing
                // to prove here — say so instead of passing vacuously.
                Ok(()) => eprintln!("skipping: this filesystem accepted a read-only-dir write"),
                Err(e) => {
                    assert!(
                        e.contains("creating the staging file failed"),
                        "with `create_new` the failure is the OPEN, not a later write: {e}"
                    );
                    assert!(
                        staging_files(dir.path()).is_empty(),
                        "a save that could not even stage leaves no litter"
                    );
                    assert!(
                        load(&path).is_none(),
                        "a refused save does not leave a credential behind"
                    );
                }
            }
        }

        // The rename failure through the guard: the target is an existing
        // DIRECTORY, so `rename` refuses it (EISDIR) while a real
        // secret-bearing staging file exists beside it. This arm is NOT
        // mode-gated — it proves the `Drop` on every platform.
        let blocked = dir.path().join("blocked");
        std::fs::create_dir(&blocked).expect("the blocker dir exists");
        let staged = unique_tmp_path(&blocked);
        let staging = Staging::create(&staged, "{}").expect("staging opens beside the dir");
        assert!(
            staged.exists(),
            "the staging file really exists before the publish is attempted"
        );
        let rename = staging.publish(&blocked);
        assert!(
            rename.is_err(),
            "renaming a FILE onto an existing directory is refused (EISDIR) — that is the forced \
             rename failure this path needs"
        );
        assert!(
            !staged.exists(),
            "a refused rename removes the staging file that holds the secret"
        );
    }

    /// `load`'s `None` on BOTH absent and corrupt input, and never a panic: a
    /// corrupt file means "not paired", so every failure has to arrive here
    /// rather than as an `Err` a caller must handle or as a `panic!` on a
    /// hand-edited file.
    #[test]
    fn load_is_none_when_absent_or_corrupt() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("lever-device.json");

        assert!(load(&path).is_none(), "absent is None");

        // Truncated JSON, non-JSON, an empty file, a JSON *array*, and a valid
        // document missing a field — the five ways a real file goes bad.
        for contents in [
            "{\"base_url\": \"https://lever.example\",",
            "not json at all",
            "",
            "[1, 2, 3]",
            "{\"base_url\": \"https://lever.example\"}",
        ] {
            std::fs::write(&path, contents).expect("the corrupt file is written");
            assert!(
                load(&path).is_none(),
                "corrupt contents ({contents:?}) load as None, never a panic"
            );
        }

        // A DIRECTORY where the file belongs: `read_to_string` fails, and the
        // failure is a `None` rather than a panic.
        std::fs::remove_file(&path).expect("the corrupt file is gone");
        std::fs::create_dir(&path).expect("the dir stands in for the file");
        assert!(load(&path).is_none(), "a directory is None, not a panic");
    }

    /// The path is under the DATA dir, beside `mcp-auth.json` and
    /// `provider-auth.json` — NOT under the config dir, which is a different
    /// directory on Linux.
    #[test]
    fn credential_path_resolves_under_the_data_dir() {
        let path = credential_path();
        let data_dir = dirs::data_dir().expect("this platform has a data dir");
        assert_eq!(
            path,
            data_dir.join("archimedes").join("lever-device.json"),
            "the file is `{}`",
            path.display()
        );
        let archimedes = data_dir.join("archimedes");
        assert_eq!(
            path.parent(),
            Some(archimedes.as_path()),
            "the file sits directly inside `archimedes/`"
        );
        assert_eq!(
            path.parent().and_then(|p| p.parent()),
            Some(data_dir.as_path()),
            "the grandparent is the DATA dir itself — beside `mcp-auth.json` and \
             `provider-auth.json`"
        );

        // "Not the config dir" is only a DISCRIMINATING assertion where the two
        // differ, so it is gated to Linux rather than asserted everywhere: on
        // macOS `dirs` returns the same `~/Library/Application Support` for
        // `data_dir` AND `config_dir`, so an ungated `assert_ne!` would fail
        // there while proving nothing. Linux is where `config_dir` is
        // `~/.config/archimedes` — a DIFFERENT directory — which is exactly the
        // case the precedent's "do NOT fix this to config_dir" forbids.
        #[cfg(target_os = "linux")]
        {
            let config_dir = dirs::config_dir().expect("a config dir");
            assert_ne!(
                data_dir, config_dir,
                "on Linux the DATA and config dirs are different directories"
            );
            assert!(
                !path.starts_with(&config_dir),
                "the token is NOT under the config dir (`{}`)",
                config_dir.display()
            );
        }
    }

    /// The dir is `0700` ONLY when the call created it. A pre-existing parent
    /// keeps the mode it already had (so the second and every later save does
    /// not re-chmod it), and a parent this call creates comes out `0700` rather
    /// than the umask's `0755`.
    #[cfg(unix)]
    #[test]
    fn the_parent_dir_is_0700_only_when_this_call_created_it() {
        let dir = tempfile::tempdir().expect("a temp dir");

        // `Permissions::from_mode` comes from the `PermissionsExt` TRAIT, so the
        // trait has to be in scope for the two `set_permissions` calls below. A
        // `use` in a SIBLING block does not cover this one — the trait's methods
        // resolve by scope, not by "imported somewhere in the function" — so the
        // import lives here, at the only site in this test that needs it, and
        // inside the `#[cfg(unix)]` function that is already gated.
        use std::os::unix::fs::PermissionsExt;

        // (a) A pre-existing parent keeps its mode: `0755` in, `0755` out.
        let loose = dir.path().join("loose");
        std::fs::create_dir(&loose).expect("the dir exists");
        std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o755))
            .expect("the dir is loose");
        let path = loose.join("lever-device.json");
        save(&path, &credential("u1")).expect("saves into the pre-existing dir");
        assert_eq!(
            mode_of(&loose) & 0o777,
            0o755,
            "an existing parent is NOT re-chmodded by a later save"
        );
        // The second save goes through the same "already existed" branch.
        save(&path, &credential("u2")).expect("saves again");
        assert_eq!(
            mode_of(&loose) & 0o777,
            0o755,
            "a second save still does not re-chmod the existing parent"
        );

        // (b) A parent THIS call creates comes out `0700`, not the umask's
        // `0755` — the file's name is otherwise listable by anyone.
        let nested = dir.path().join("fresh");
        assert!(!nested.exists(), "the dir does not exist yet");
        let path = nested.join("lever-device.json");
        save(&path, &credential("u1")).expect("saves into the created dir");
        assert_eq!(
            mode_of(&nested) & 0o777,
            0o700,
            "a dir this call created is 0700"
        );
    }

    /// An empty path is refused rather than written into: `create_dir_all("")`
    /// succeeds as a no-op, so without the refusal a credential named without a
    /// directory would land in the cwd. This is also what makes
    /// [`credential_path`]'s `PathBuf::from(".")` fallback survivable.
    #[test]
    fn save_refuses_an_empty_dir_rather_than_writing_into_the_cwd() {
        let err = save(Path::new("lever-device.json"), &credential("u1"))
            .expect_err("a bare file name is refused, not written");
        assert!(
            err.contains("empty path"),
            "the refusal names the empty path: {err}"
        );
        // Only the refusal is asserted, NOT the absence of the file: this test
        // runs in the crate's directory, and a same-named file left there by
        // something else is not what this test is about. (It cannot have been
        // written by THIS call — the refusal happens before any open, which is
        // the whole point.)
    }

    /// The round trip: `save` then `load` returns an EQUAL credential (every
    /// field, `Eq` — so a field that failed to serialize would redden here),
    /// and `clear` then `load` returns `None`.
    #[test]
    fn save_then_load_round_trips_and_clear_forgets() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("lever-device.json");
        let cred = LeverCredential {
            base_url: "https://lever.example/api".to_string(),
            token: "shown-exactly-once".to_string(),
            owner_hint: "user-42".to_string(),
            paired_at: 1_760_000_123,
        };
        save(&path, &cred).expect("saves");
        assert_eq!(
            load(&path),
            Some(cred.clone()),
            "the round trip is lossless"
        );

        // An OWNERLESS device (D10) round-trips too: an empty `owner_hint` is a
        // meaningful state, not a missing field.
        let ownerless = LeverCredential {
            owner_hint: String::new(),
            ..cred.clone()
        };
        save(&path, &ownerless).expect("saves the ownerless device");
        assert_eq!(
            load(&path),
            Some(ownerless.clone()),
            "the empty hint survives"
        );

        clear(&path).expect("clears");
        assert!(load(&path).is_none(), "a cleared device is unpaired");
        assert!(
            !path.exists(),
            "the secret-bearing file is gone, not left empty"
        );
        // Idempotent: clearing a device that is already forgotten is `Ok`.
        clear(&path).expect("clearing twice is not an error");
    }
}
