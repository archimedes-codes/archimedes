//! The mail-workspace directory as the EXCLUSION EVIDENCE for rows that outlived the
//! email surface (ADR 0132) — this module implements no mail, and that is the point.
//!
//! ADR 0132 gave a Mail Session a private `cwd`, `<app_data_dir>/archimedes/
//! mail-workspace/`, deliberately NOT registered as a Space. Its isolation story was
//! that `cwd`: the tenant was invisible to the Spaces sidebar and to Settings →
//! Detached sessions because a filter hid its rows, and the deleted `mail_sessions`
//! marker table was the primary marker with this directory as the backstop.
//!
//! The email surface is gone, so nothing writes a `mail_sessions` row and nothing
//! creates the directory. `archimedes.db` on ANY machine that ever used Mail Mode
//! still holds `sessions` rows whose `cwd` is that directory — rows written while
//! Mail Mode existed, whose tenant code no longer exists to read them. With the
//! filter gone those rows are indistinguishable from ordinary coding Sessions:
//! `list_sessions` returns them, Settings → Detached sessions classifies them there
//! (their `cwd` matches no `spaces.path`, and `src/lib/storedSessionRows.ts` partitions
//! the snapshot by `archived` and live ids with no `cwd` filter at all), so
//! "Reopen Space" opens `mail-workspace` as a tab and "Clear all" wipes the
//! transcripts. Resuming one is worse: the coding path would apply the FULL toolset
//! to a session that was started with a mail allowlist that no longer resolves.
//!
//! So the directory's two spellings survive as a filter input and nothing else. This
//! is the twin of the Chat tenant's [`super::chat_workspace`], down to the shape of
//! the function, and it inherits both of that module's constraints unchanged:
//!
//!   * it MUST NOT create the directory. The Chat module's reason still holds — a
//!     list filter runs on the boot path and must not materialize a workspace as a
//!     side effect of asking where it is — and here the reason is stronger: creating
//!     `mail-workspace/` on a machine that never used Mail Mode would answer "a Mail
//!     Session once ran here" with a directory this module just made;
//!   * it answers `None` only when the workspace AND its parent both fail to resolve,
//!     and `None` means "this app data dir is not one a Mail Session could have run
//!     in", NEVER "hide every row" — a filter that read it as "exclude everything"
//!     would empty the Spaces sidebar of every ordinary coding Session.
//!
//! ⚠️ The second of those two bullets is NOT the Chat twin's, and the difference is the
//! one this module exists for. Chat's start path recreates `chat-workspace/` on every
//! start, so an absent one is real evidence that no Chat Session ran. NOTHING recreates
//! this directory, so an absent one is evidence of nothing: an upgrader who removes the
//! obsolete `mail-workspace/` and keeps `archimedes.db` has deleted the directory and
//! kept every row that pointed at it, with the `mail_sessions` marker table already
//! gone. The raw configured spelling is therefore always contributed, and the canonical
//! one is recovered from the parent when the directory itself is gone
//! ([`mail_workspace_cwd_keys`]'s header has the whole argument).
//!
//! Matching is the `cwd_matches` PATH-EQUALITY rule in `storage/db/tenant_filter.rs`
//! — the same two spellings for the same reason (a `cwd` column carries either), and
//! never a prefix test and never a canonicalization of the row's own `cwd`.
//!
//! Lives beside its Chat twin rather than folded into `mod.rs`'s filter block for
//! three reasons: `agent/session/` is a module-per-subject tree and the Chat half of
//! this pair already has one; the two spellings must have ONE owner (the deleted
//! `mail/workspace.rs` owned them for Mail, and a second copy at the call site is how
//! the pair drifts); and `mod.rs` is the tree's second-largest production file, which
//! is not where a rule with this much prose belongs. The deleted `mail_session.rs`
//! guard is deliberately NOT reinstated — the module it would have guarded is gone,
//! and a guard that refuses to resume an id whose tenant can no longer be started is
//! a door with no room behind it. What is restored here is the half of ADR 0132 that
//! protects rows the app can no longer create.

use std::path::Path;

/// The mail workspace's directory name under the app data dir — the spelling the
/// deleted `MailService::open` joined onto `app_data_dir`
/// (`git show 265c2a6c:src-tauri/src/mail/service.rs`), and the sibling of Chat's
/// `chat-workspace`.
///
/// The `archimedes` component ADR 0132 quotes in full (`<app_data_dir>/archimedes/
/// mail-workspace/`) is resolved ONCE, in `lib.rs`'s `setup()` — `app_data_dir` arrives
/// there as `dirs::data_dir().join("archimedes")` and the manager is handed that — so
/// this name is the whole of what a filter needs to derive.
const MAIL_WORKSPACE_DIR_NAME: &str = "mail-workspace";

/// The mail workspace's configured path — a pure join, NO side effects, and NOT
/// creating the directory: it is the `raw` key
/// [`mail_workspace_cwd_keys`] contributes, and it is read on the boot path.
pub(super) fn mail_workspace_dir(app_data_dir: &Path) -> std::path::PathBuf {
    app_data_dir.join(MAIL_WORKSPACE_DIR_NAME)
}

/// Both spellings a stored Mail-Session row's `cwd` can carry, or `None` when neither
/// the workspace nor its parent resolves — the `cwd_keys` for a tenant filter's mail
/// leg, and the twin of
/// [`super::chat_workspace::chat_workspace_cwd_keys`]. The twinship stops at the shape:
/// this one does NOT go `None` when the workspace itself is gone, and the reason is
/// four paragraphs down.
///
/// `pub(crate)`, and only because the second filter site is outside this tree:
/// [`SessionManager::mail_workspace_cwd_keys`] (`chat_session.rs`) is the door
/// `commands/history.rs`'s recency read uses, exactly as its Chat twin is the door
/// for the same read. Production callers do not name THIS function — both filter
/// blocks go through the manager, so the app data dir keeps its one resolution.
///
/// NON-CREATING, and the reason is stated in the module header: this is called from a
/// boot-path list read, so the canonical half is a bare `canonicalize` and not an
/// ensure-and-return. There is no Chat-style `ensure_*` twin on purpose — nothing
/// creates this directory any more, and a creating half here would be the first code
/// in the tree to materialize it.
///
/// `None` means **"this app data dir is not one a Mail Session could have run in"**,
/// not "exclude everything" (both reasons are in the module header). The caller hands
/// it to [`crate::storage::TenantFilter::cwd_keys`] unchanged, where `None` — like
/// `Some(vec![])` — excludes nobody.
///
/// Canonical FIRST, then raw: the canonical one is what the deleted start path stored
/// (it canonicalized before `Db::record_session`, so a well-behaved row carries it),
/// the raw configured one is the backstop for a row written by a path that skipped
/// canonicalization. A spelling that is not UTF-8 cannot have been stored in a
/// `sessions.cwd` TEXT column in the first place, so skipping one is not a hole.
///
/// ⚠️ AN ABSENT DIRECTORY IS **NOT** EVIDENCE OF AN ABSENCE, and the raw key is kept
/// for that reason — which is a departure from this module's Chat twin, and deliberate.
/// Chat's start path recreates its directory on every start, so an absent
/// `chat-workspace/` really does mean no Chat Session ran. Nothing recreates this one:
/// an upgrader who removes the obsolete `mail-workspace/` and keeps `archimedes.db`
/// leaves the directory gone WITH the rows intact, and `mail_sessions` — the primary
/// marker — is gone too. Returning `None` there drops even the raw path, the filter
/// matches nothing, and those rows surface as ordinary coding Sessions: Settings →
/// Detached sessions files them there (their `cwd` matches no `spaces.path`), so
/// "Clear all" permanently deletes their transcripts, and "Reopen Space" resumes a
/// Session under the FULL toolset instead of the mail allowlist it was started with.
///
/// The raw key is the conservative direction: on a machine where no Mail Session ever
/// ran the key simply matches no row, so it costs nothing, while dropping it makes the
/// exclusion unavailable exactly where it is needed. It is one spelling, and the
/// canonical one is still preferred when it can be recovered.
///
/// Recovering the canonical spelling canonicalizes the PARENT, never the directory
/// itself: the parent is the one ancestor that EXISTS on both the upgrader's machine
/// and a machine that never used Mail Mode, and a canonical spelling derived from it
/// says nothing about whether the workspace was ever there. `canonicalize` still
/// requires existence, so a non-UTF-8 or missing parent just yields the raw key — and
/// a `cwd` column that holds no UTF-8 cannot exist in the first place.
pub(crate) fn mail_workspace_cwd_keys(app_data_dir: &Path) -> Option<Vec<String>> {
    let configured = mail_workspace_dir(app_data_dir);
    // Canonical where it can be recovered, raw otherwise — see the header.
    let canonical = canonical_recovery(app_data_dir);
    let mut keys = Vec::with_capacity(2);
    for path in canonical.iter().chain(std::iter::once(&configured)) {
        if let Some(key) = path.to_str() {
            let key = key.to_string();
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    (!keys.is_empty()).then_some(keys)
}

/// The CANONICAL spelling of the mail workspace, recovered without creating it, or
/// `None` when it cannot be recovered — and "recovered" carries a rule that is
/// load-bearing rather than a detail.
///
/// The workspace directory itself, when it is on disk, is the easy case: canonicalize
/// it and the answer is about the workspace. The hard case is the one a deleted
/// directory leaves. The parent still exists, so it canonicalizes, and re-joining the
/// workspace's name onto it produces a PLAUSIBLE spelling that may name a different
/// directory — `/tmp/mail-workspace` is a real directory on a developer's machine and on
/// a CI runner, and an unscoped join would report it as the canonical spelling of a
/// workspace that lived somewhere else entirely.
///
/// ⚠️ **THE RECOVERY CANONICALIZES `app_data_dir` ITSELF, NOT ITS PARENT, AND THE FIRST
/// VERSION OF THIS FUNCTION GOT THAT WRONG IN A WAY THAT HID UNRELATED WORK.** Joining
/// the workspace's name onto the PARENT's canonical form produces the workspace's
/// GRANDPARENT plus a `mail-workspace` segment: with `app_data_dir` at
/// `/data/archimedes` it yielded `/data/mail-workspace` — a SIBLING of the app data dir,
/// not a canonical spelling of the workspace inside it. Any ordinary coding Session with
/// a `cwd` there would then be hidden by BOTH session reads, which is a worse bug than
/// the one being fixed: the exclusion was supposed to protect old Mail rows and instead
/// deleted the visibility of someone's real work.
///
/// Canonicalizing `app_data_dir` and joining the workspace's own name cannot land
/// anywhere else, because the app data dir IS the workspace's parent — that join is the
/// definition of the workspace, and `mail_workspace_dir` performs the same join on the
/// raw side. An unresolvable or non-UTF-8 app data dir yields `None`, and the raw key
/// still carries the exclusion.
///
/// The cost of the correction, stated rather than hidden: a `mail-workspace/` that
/// survives under a DIFFERENTLY-SPELLED app data dir (a symlinked or differently-cased
/// data dir) is no longer recovered as a canonical key. That is the right trade — a
/// canonical key that names the wrong directory hides unrelated work, while the raw key
/// still matches the rows a well-behaved start path wrote.
///
/// `std::fs::canonicalize` requiring existence is what makes the read safe.
fn canonical_recovery(app_data_dir: &Path) -> Option<std::path::PathBuf> {
    let configured = mail_workspace_dir(app_data_dir);
    if let Ok(canonical) = std::fs::canonicalize(&configured) {
        return Some(canonical);
    }
    // The workspace directory is gone, so canonicalize the directory it would have been
    // IN — the app data dir, which exists on both an upgrader's machine and one that
    // never used Mail Mode — and join the workspace's own name. Reading it says nothing
    // about whether the workspace was ever there, which is the point. `canonicalize`
    // resolves a relative path against the current directory, which is also the only way
    // a relative app data dir is reachable (a hand-built `SessionManager`; `lib.rs`'s
    // `setup()` hands the manager `dirs::data_dir().join(..)`, absolute).
    let canonical_app_data = std::fs::canonicalize(app_data_dir).ok()?;
    Some(canonical_app_data.join(MAIL_WORKSPACE_DIR_NAME))
}

/// [`mail_workspace_cwd_keys`] applied to the app data dir a manager was handed, or
/// `None` when there was none.
///
/// Kept as the module's OWN door so the "unwired manager" half of the contract is
/// testable next to the rule it implements rather than only through
/// `SessionManager::list_sessions`: `None` in, `None` out, so a manager whose builder
/// was never handed a data dir contributes an empty filter and hides nothing rather
/// than guessing. Production does not call it - `mod.rs`'s filter block is already
/// inside the `if let Some(app_data)` the guard gives it - and that is the point: the
/// guard's behaviour is pinned here, once, without a second copy of the resolution.
#[cfg(test)]
pub(super) fn manager_mail_workspace_cwd_keys(app_data_dir: Option<&Path>) -> Option<Vec<String>> {
    app_data_dir.and_then(mail_workspace_cwd_keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::SessionManager;
    use crate::test_support::ScratchDir;

    #[test]
    fn the_directory_is_the_mail_workspace_spelling_and_asking_does_not_create_it() {
        let app_data = ScratchDir::in_env_temp("mail-workspace-", "appdata");
        let configured = mail_workspace_dir(app_data.path());
        // A workspace directly under the app data dir is the shape every fixture has, and
        // it means recovery CAN canonicalize the parent — so the answer is both
        // spellings, canonical (of the parent, joined) first. What this test is about is
        // the NAME and the NON-CREATING half, so it asserts membership rather than
        // spelling the whole vector out.
        let keys = mail_workspace_cwd_keys(app_data.path())
            .expect("the raw configured spelling is always contributed");

        assert_eq!(
            configured.file_name().and_then(|n| n.to_str()),
            Some("mail-workspace"),
            "the name must be the one the deleted `MailService::open` joined onto the app \
             data dir, or every pre-existing row's `cwd` stops matching and ADR 0132's \
             exclusion silently returns to being off"
        );
        assert!(
            !configured.exists(),
            "the fixture must start in the state a machine that never used Mail Mode is in"
        );

        // NOT `None` on a machine that never used Mail Mode, and that is the shape of
        // the fix: the raw configured spelling is contributed unconditionally, because
        // an absent directory proves nothing (see the function header). The keys match no
        // row here — there are no rows — so the filter excludes nobody, which is the
        // behaviour the old `None` existed to express, arrived at without a read that can
        // be wrong.
        assert!(
            keys.contains(&configured.display().to_string()),
            "the RAW configured spelling must be a key on a machine that never used \
             Mail Mode: {keys:?}"
        );
        assert!(
            !configured.exists(),
            "a LIST filter calls this on the boot path; a filter that materialized \
             `mail-workspace/` would make its own absence unreachable on the very \
             machines it exists for"
        );
    }

    #[test]
    fn a_deleted_directory_still_excludes_the_rows_that_point_at_it() {
        // THE REGRESSION THIS MODULE'S FIRST REVIEW MISSED. The fixture is an upgrader:
        // `archimedes.db` survived with Session rows whose `cwd` is the mail workspace,
        // the obsolete `mail-workspace/` directory was deleted, and `mail_sessions` —
        // the primary marker — is gone with the email surface. The directory is the ONLY
        // evidence left, and it is gone too.
        let app_data = ScratchDir::in_env_temp("mail-workspace-", "appdata");
        let configured = mail_workspace_dir(app_data.path());
        // The shape a well-behaved row carries, recorded while the directory still
        // existed and then deleted — which is exactly what an upgrader's cleanup does.
        std::fs::create_dir_all(&configured).unwrap();
        let stored = std::fs::canonicalize(&configured).unwrap();
        std::fs::remove_dir(&configured).unwrap();
        assert!(
            !configured.exists(),
            "the fixture must be the upgrader's machine, not the deleted-Mail-Mode one"
        );

        let keys = mail_workspace_cwd_keys(app_data.path())
            .expect("the exclusion must survive a deleted directory");
        assert!(
            keys.iter().any(|k| Path::new(k) == stored.as_path()),
            "the CANONICAL spelling of the deleted workspace must still be a key - \
             without it those rows are indistinguishable from coding Sessions and \
             \"Clear all\" wipes their transcripts: {keys:?}"
        );
        assert!(
            keys.iter().any(|k| Path::new(k) == configured.as_path()),
            "and the RAW configured spelling too, for a row written by a path that \
             skipped canonicalization: {keys:?}"
        );
        assert!(
            !configured.exists(),
            "recovering the spelling must not resurrect the directory - the fix is a \
             read of the app data dir, and a filter that recreated `mail-workspace/` \
             would contradict the module header's own constraint"
        );
    }

    #[test]
    fn the_recovered_spelling_is_inside_the_app_data_dir_and_never_a_sibling() {
        // THE HAZARD THAT THE FIRST VERSION OF THE RECOVERY HAD, AND IT IS THE WORSE
        // BUG: canonicalizing the app data dir's PARENT and joining the workspace's name
        // yields the app data dir's SIBLING. With `app_data_dir` at `/data/archimedes`
        // that produced `/data/mail-workspace`, and every ordinary coding Session with a
        // `cwd` there would have been hidden by both session reads — the exclusion
        // meant to protect old Mail rows deleting the visibility of real work.
        //
        // ⚠ THE FIXTURE NESTS THE APP DATA DIR ONE LEVEL DOWN, AND THAT IS LOAD-BEARING
        // ON THREE OSes, not a stylistic choice. The sibling this test is about has to be
        // a directory the test can NAME, and naming it means naming the temp root —
        // which is shared by every other test and by whatever else is on the machine, so
        // a fixture at the root would plant `mail-workspace` beside someone else's work.
        // Nesting also removes two ways this assertion can be wrong for reasons that have
        // nothing to do with the code under test:
        //
        //   * macOS: `std::env::temp_dir()` is `/var/folders/…`, whose canonical form is
        //     `/private/var/folders/…`. A `starts_with` against the un-canonicalized root
        //     fails there while the code is perfectly correct — measured, the macOS leg of
        //     CI reddened on exactly this.
        //   * Windows: the runner hands out 8.3 short paths (`RUNNER~1`) where
        //     `canonicalize` returns the long form, so a string-prefix test fails on
        //     spelling alone.
        //
        // The comparison below is therefore made spelling-proof in BOTH directions rather
        // than trusting either spelling to arrive.
        let root = ScratchDir::in_env_temp("mail-workspace-", "outer");
        let app_data = ScratchDir::in_dir(root.path(), "mail-workspace-", "appdata")
            .expect("the fixture root accepts a child");
        let configured = mail_workspace_dir(app_data.path());
        std::fs::create_dir_all(&configured).unwrap();
        let stored = std::fs::canonicalize(&configured).unwrap();
        std::fs::remove_dir(&configured).unwrap();

        // A coding session's workspace, as a SIBLING of the app data dir — the directory
        // a wrong recovery would have named. Created, so a wrong recovery is not merely a
        // missing key but a key that claims a directory that exists.
        let sibling = root.path().join(MAIL_WORKSPACE_DIR_NAME);
        std::fs::create_dir_all(&sibling).unwrap();

        let keys = mail_workspace_cwd_keys(app_data.path())
            .expect("the exclusion survives a deleted directory");
        let same_dir = |a: &Path, b: &Path| {
            match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
                (Ok(x), Ok(y)) => x == y,
                // Neither resolves, or only one does: fall back to a case-insensitive
                // spelling compare, which is what a Windows short path needs.
                _ => a
                    .display()
                    .to_string()
                    .to_lowercase()
                    .eq(&b.display().to_string().to_lowercase()),
            }
        };
        assert!(
            !keys
                .iter()
                .any(|k| same_dir(Path::new(k), sibling.as_path())),
            "the app data dir's SIBLING must never be a key - it is not this tenant's \
             workspace and a real coding session may live there: {keys:?}"
        );
        // And the recovered canonical spelling is the workspace INSIDE the app data dir,
        // spelled canonically — which is the join `mail_workspace_dir` performs on the
        // raw side, so the two spellings describe the same directory.
        assert!(
            keys.iter().any(|k| Path::new(k) == stored.as_path()),
            "the canonical key must be the deleted workspace itself: {keys:?}"
        );
        // Every key names a directory under the app data dir, never beside it. Compared
        // as DIRECTORY identity, not as a string prefix: a prefix test reads `/tmp/x`
        // against `/private/tmp/x` as unrelated, and `/tmp/mail-room` as inside
        // `/tmp/mail`, which is the prefix trap `cwd_matches` exists to refuse.
        let canonical_app_data = std::fs::canonicalize(app_data.path()).unwrap();
        for key in &keys {
            let path = Path::new(key);
            assert!(
                same_dir(path.parent().unwrap_or(path), canonical_app_data.as_path())
                    || same_dir(path, canonical_app_data.as_path()),
                "every key must sit under the app data dir, never beside it: {key}"
            );
        }
    }

    #[test]
    fn an_unresolvable_app_data_dir_leaves_the_raw_spelling_and_nothing_invented() {
        // The other half of the recovery: `canonicalize` requires EXISTENCE, so an app
        // data dir that is not there yields the raw key rather than a canonicalized
        // guess. The raw key is still the right answer — it is the spelling a `cwd`
        // column would carry for a workspace under this app data dir.
        //
        // ⚠ The app data dir must be a path that does not exist at all. Naming one
        // directly under the temp root would NOT test this: `/tmp` resolves, so an
        // earlier version of the function canonicalized it and contributed both
        // spellings — a correct answer to a different question, and one that named
        // `/tmp/mail-workspace`, a directory outside the fixture.
        let root =
            std::env::temp_dir().join(format!("mail-workspace-no-parent-{}", uuid::Uuid::new_v4()));
        let missing_parent = root.join("appdata");
        assert!(
            !missing_parent.exists() && !root.exists(),
            "the fixture must name an app data dir AND its parent, neither of which is \
             on disk, or this is not the case it claims to test"
        );

        let keys = mail_workspace_cwd_keys(&missing_parent)
            .expect("the raw configured spelling is always contributed");
        assert_eq!(
            keys,
            vec![mail_workspace_dir(&missing_parent).display().to_string()],
            "with no parent to recover from, the raw spelling is the whole answer - \
             and nothing was created to reach it"
        );
        assert!(
            !root.exists(),
            "answering must not have materialized the app data dir or its parent"
        );
    }

    #[test]
    fn both_spellings_are_reported_and_the_canonical_one_comes_first() {
        let app_data = ScratchDir::in_env_temp("mail-workspace-", "appdata");
        let configured = mail_workspace_dir(app_data.path());
        // The shape a row that once ran here leaves behind: the directory exists (the
        // deleted start path created it) and this module never has to create anything.
        std::fs::create_dir_all(&configured).unwrap();
        let canonical = std::fs::canonicalize(&configured).unwrap();

        let keys = mail_workspace_cwd_keys(app_data.path()).expect("the directory resolves");
        assert_eq!(
            keys[0],
            canonical.display().to_string(),
            "canonical FIRST - the spelling a well-behaved row carries: {keys:?}"
        );
        assert!(
            keys.iter()
                .any(|k| k == configured.to_str().expect("a temp path is UTF-8")),
            "the RAW configured spelling must be a key - the backstop for a row written \
             by a path that skipped canonicalization: {keys:?}"
        );
        assert!(
            keys.len() <= 2,
            "two spellings at most, one per spelling: {keys:?}"
        );
    }

    #[test]
    fn the_door_the_recency_read_goes_through_keeps_the_exclusion_when_the_dir_is_gone() {
        // The SAME rule as the test above, read through the door
        // `commands/history.rs`'s recency filter is handed:
        // `SessionManager::mail_workspace_cwd_keys()` is the recency read's source, so
        // whatever it answers is what that surface excludes by — and the two surfaces
        // must not diverge, or the exclusion is only half applied and a Mail row shows
        // up in one of them.
        //
        // ⚠ The app data dir must be a NESTED path, not the fixture root itself: the
        // manager's data dir is the workspace's PARENT, so handing it a root whose parent
        // is `/tmp` would make recovery canonicalize `/tmp` and report
        // `/tmp/mail-workspace` — a directory that is not this fixture's and whose
        // existence on a given runner is not this test's to depend on. A dir inside the
        // fixture keeps the workspace's parent inside the fixture too.
        let app_data = ScratchDir::in_env_temp("mail-workspace-", "appdata");
        let data_dir = app_data.path().join("archimedes");
        let manager = SessionManager::new(app_data.path().to_path_buf());
        manager.attach_chat_workspace(data_dir.clone());
        let keys = manager
            .mail_workspace_cwd_keys()
            .expect("a wired manager with a resolvable parent contributes the exclusion");
        assert!(
            keys.contains(&mail_workspace_dir(&data_dir).display().to_string()),
            "a wired manager whose workspace directory is absent still contributes the \
             raw configured spelling - the exclusion cannot be switched off by a deleted \
             directory: {keys:?}"
        );
        assert!(
            !mail_workspace_dir(&data_dir).exists(),
            "the recency read is a boot-path read and must not materialize the \
             directory it is asking about"
        );
    }

    #[test]
    fn an_unwired_manager_is_the_absent_directory_and_not_a_guess() {
        // The leg the filter block pushes is guarded by `if let Some(app_data)`, and
        // this is the half of that guard's contract that lives here: `None` in, `None`
        // out, so a manager whose builder was never handed a data dir contributes an
        // empty filter and hides nothing rather than panicking or excluding everyone.
        assert_eq!(manager_mail_workspace_cwd_keys(None), None);

        let app_data = ScratchDir::in_env_temp("mail-workspace-", "appdata");
        // NOT `vec![raw]`: the app data dir is the workspace's parent, so recovery
        // canonicalizes it and contributes BOTH spellings even though the workspace
        // itself is absent. Asserting the raw spelling is IN the answer, rather than
        // spelling the whole vector out, keeps this about the half the guard owns.
        let keys = manager_mail_workspace_cwd_keys(Some(app_data.path()))
            .expect("a wired data dir always contributes the raw spelling");
        assert!(
            keys.contains(&mail_workspace_dir(app_data.path()).display().to_string()),
            "a data dir that is wired contributes the raw configured spelling; only an \
             UNWIRED manager answers `None`, because then there is no dir to name at all: \
             {keys:?}"
        );
        assert!(
            !mail_workspace_dir(app_data.path()).exists(),
            "and answering created nothing"
        );
    }
}
