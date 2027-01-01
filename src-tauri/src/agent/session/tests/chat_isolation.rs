//! The Chat tenant's cross-resume isolation (ADR 0135), and the guard pair that
//! makes it true.
//!
//! The two resume paths apply OPPOSITE overrides, so each one resuming the other's
//! Session is a full inversion of the tenant: the coding path would hand a Chat
//! Session `bash`, `write`, `edit` and `codemode` and register `chat-workspace/` as
//! a Space (the directory the Chat Session's `Sandboxed` reads were confined TO
//! becomes a Space root), and the Chat path would rewrite a real coding Session's
//! `cwd` into `chat-workspace/` - `establish_worker_session` writes the resume `cwd`
//! through `Db::record_session`, whose `ON CONFLICT` arm is `cwd = excluded.cwd` -
//! and narrow it to the Chat allowlist. One id is enough for either, which is why
//! neither direction is allowed to fall through.
//!
//! THE TWO TESTS A MARKER-ONLY GUARD COULD NOT PASS are the ones about a missing
//! marker. The marker row is written AFTER the Worker exists (`chat_session.rs`
//! states the order), so a crash between `establish_worker_session` and
//! `record_chat_session` leaves a genuine Chat Session with no `chat_sessions` row.
//! Read from the coding side, that row is a Chat Session that must stay hidden and
//! unresumable, and its `cwd` is the only evidence left; read from the Chat side it
//! is a Chat Session that must STILL resume as Chat. Both directions therefore take
//! the `cwd` as a second marker, exactly as the Mail guard ADR 0132 specified for its
//! two (that guard left with the email surface; the rule it carried is restated in
//! `isolation.rs`'s header, and the surviving `cwd`-only half of it is pinned at the
//! bottom of this file).
//!
//! WHY A CHILD FILE: `tests/mod.rs` is ledgered at 3326 code lines with one line of
//! slack (ADR 0112's ratchet), so these pins land as ADR 0113's mirror child - the
//! shape `file_policy.rs` and `parent_link.rs` beside this file already use.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use super::{build_worker_manager, native_test_catalog, temp_config_dir, SessionManager};
use crate::agent::host_tools::{run_with_ctx, HostToolContext};
use crate::agent::worker::manager::WorkerManager;
use crate::agent::EventSink;
use crate::config::{write_settings, ChatSettings, Settings};
use crate::storage::Db;
use crate::test_support::ScratchDir;
use crate::types::SessionInfo;

/// A no-op sink - nothing here asserts on emitted frames; the load-bearing
/// observations are the `sessions` row's `cwd`, the `spaces` table, and the refusal.
struct NoopSink;

impl EventSink for NoopSink {
    fn emit(&self, _event: &str, _payload: Value) {}
}

/// The Chat fixture: `build_worker_manager` (the `tests/mod.rs` helper - a real
/// `Db`, the `fake_worker` factory, the `fake/m1` catalog) plus ONE thing, the app
/// data dir the Chat tenant joins `chat-workspace/` onto.
///
/// The late-wire is the same write `SessionManagerBuilder::with_chat_workspace`
/// performs for `lib.rs`, and it deliberately does NOT create `chat-workspace/` -
/// the start path must be what creates it, or a start path that never called
/// `create_dir_all` would stay green.
struct ChatEnv {
    /// The fixture root (the config dir + `archimedes.db`). Declared FIRST so it
    /// drops LAST - the `Db`'s SQLite file lives inside it.
    dir: ScratchDir,
    /// The stand-in app data dir; the workspace lives inside it.
    app_data: ScratchDir,
    manager: Arc<SessionManager>,
    /// The `WorkerManager` the sessions were started against. THE STORE OF A START
    /// ENVELOPE: `test_env_for` reads the `WorkerEnv` a started session's Worker was
    /// given, which is how these cases read a session's seq-0 system prompt. A local
    /// in `chat_env` would drop with it (the `Arc` inside `SessionManager` survives,
    /// the handle to the manager does not), and a case that needs the envelope cannot
    /// rebuild one — `attach_worker_manager` is a `OnceLock`.
    wm: Arc<WorkerManager>,
    db: Arc<Db>,
    sink: Arc<dyn EventSink>,
}

fn chat_env() -> ChatEnv {
    let dir = temp_config_dir();
    let app_data = ScratchDir::in_env_temp("chat-session-", "appdata");
    let sink: Arc<dyn EventSink> = Arc::new(NoopSink);
    let (manager, _wm, db) = build_worker_manager(&dir, native_test_catalog(), &sink);
    manager.attach_chat_workspace(app_data.path().to_path_buf());
    ChatEnv {
        dir,
        app_data,
        manager,
        wm: _wm,
        db,
        sink,
    }
}

// ── THE MEMORY SCOPE ACROSS A RESTART (done-when 1 of ADR 0148) ────────────────
//
// The card's first done-when is "a memory written in one chat is present in a
// DIFFERENT chat started after an app restart", and it has two halves. The
// PERSISTENCE half is true by construction — `chat_memories` carries no
// `session_id`, so a row belongs to the installation's workspace rather than to a
// transcript, and nothing deletes it when a chat closes. The KEY-AGREEMENT half was
// protected by six docblocks and no test: deleting the digest read from
// `chat_session.rs`, from `scratchpad.rs`, from `push_values::read_tenant_ids`, or
// the scope from `host_dispatch.rs` left the whole suite green, because every
// `chat_settings.rs` fixture runs with `memory_enabled: false`, every `push_values`
// memory case calls the PURE core with hand-built rows, and
// `host_tools/tests/memories.rs` uses a synthetic key that no resolution ever
// produces.
//
// The cases below close that with the SHARED FIXTURE: the manager is the one whose
// `chat_memory_workspace_key()` the production paths read, the key is taken FROM THE
// DOOR rather than spelled as a string constant, and the first chat's close is the
// restart boundary — the `Db` file outlives the Worker, so the table outlives the
// chat exactly as it does across a real app restart.
//
// WHY THE CASES LIVE HERE AND NOT IN `chat_settings.rs`: that file's fixture holds a
// `WorkerManager` as a local, so its binding drops at the end of `setup_env` and
// every test there re-builds one through `push_config_update`. That is the right
// shape for a routing test and the wrong one for the case that must prove a
// SESSION'S OWN START envelope carries the digest, so `ChatEnv` keeps the handle
// (`test_env_for` reads the envelope out of it).
//
// WHAT IS NOT PINNED HERE, AND WHY IT IS NOT A GAP IN THE DOOR: the two readers that
// cannot be reached from a unit test are `push_values::read_tenant_ids` (its function
// is `pub(super)`, so an integration test cannot name it) and the panel's four IPC
// commands (`tauri::State` has no public constructor — the reason
// `commands/history`, `commands/tasks` and `commands/agents` all split a PURE CORE
// out from under their command wrapper). Both now go through the door, so the index
// rule has one owner rather than five spellings, and the case below pins the rule on
// the two readers a test CAN reach.

/// The probe body, distinctive enough that a match can only be the row this case
/// wrote — and written THROUGH THE VERB in one case and through `Db` directly in
/// another, so neither half of the pair can be satisfied by the other's shortcut.
const PROBE: &str = "PROBE-A-MEMORY-WRITTEN-IN-A-DIFFERENT-CHAT";

/// The settings every case below writes: memory ON, and nothing else touched, so a
/// failure in these cases is about the scope and not about a tool toggle.
fn chat_memory_on() -> Settings {
    Settings {
        chat: ChatSettings {
            memory_enabled: true,
            ..ChatSettings::default()
        },
        ..Settings::default()
    }
}

/// The scope the manager resolves, and the one every read and write below goes
/// through.
///
/// THE WORKSPACE IS CREATED FIRST, and that is the fixture standing in for the app's
/// boot path: the door resolves the workspace out of `chat_app_data_dir` by
/// CANONICALIZING it, and a `canonicalize` only succeeds on a path that already
/// exists. In the app the first Chat session creates it (`ensure_chat_workspace`),
/// and this fixture does the same on the first write rather than making a case that
/// writes before any session has started depend on a directory nobody made.
///
/// It still answers `Option`, and the unwired case below pins the `None` arm.
fn memory_scope(env: &ChatEnv) -> String {
    let workspace = env.app_data.path().join("chat-workspace");
    std::fs::create_dir_all(&workspace).expect("the Chat workspace can be created");
    env.manager
        .chat_memory_workspace_key()
        .expect("a wired manager resolves the workspace it was handed")
}

/// A memory written the way the MODEL writes one: through the `remember` verb, over
/// the same production entry `host_dispatch.rs` calls, with the scope the DOOR
/// handed the frame. This is the write side of done-when 1, and it is the half the
/// synthetic-key fixture could not reach.
async fn remember_through_the_verb(env: &ChatEnv, fact: &str) {
    let answer = run_with_ctx(
        &HostToolContext {
            db: env.db.clone(),
            workspace_key: Some(memory_scope(env)),
            session: None,
        },
        Some("chat-session"),
        false,
        "remember",
        serde_json::json!({ "fact": fact }),
    )
    .await
    .expect("a Chat frame carrying the door's scope is accepted");
    let Some(crate::agent::tools::ContentBlock::Text { text }) = answer.content.first() else {
        panic!("`remember` answers a text block, got {:?}", answer.content);
    };
    assert!(
        text.contains("remembered"),
        "the verb's answer is the model-facing sentence: {text}"
    );
}

/// A memory written through storage directly — the same row the verb writes, by the
/// other door. Kept as its own helper because the prompt cases want a row that does
/// not depend on the verb compiling.
fn remember_directly(env: &ChatEnv, body: &str) {
    env.db
        .add_chat_memory(&memory_scope(env), body)
        .expect("a body under the writer's cap stores");
}

/// DONE-WHEN 1, END TO END, ACROSS THE RESTART BOUNDARY.
///
/// A chat keeps a memory, the session is closed (the `Db` file survives, which is
/// what a restart does to the table and nothing to the rows), and a SECOND chat —
/// a different session, started after that — begins its life with the memory inside
/// its seq-0 system prompt.
///
/// WHAT THIS PINS THAT NOTHING ELSE COULD: the read that carries it is
/// `start_chat_session`'s `list_chat_memories` call, keyed by the door above. Delete
/// that call, or change the index the door takes, or have the composer stop
/// appending the digest, and the assertion below reddens. The write side is the verb
/// rather than a hand-built row, so a scope the digest never queries — the silent
/// empty digest — is the failure this case shows rather than describes.
#[tokio::test]
async fn a_memory_written_in_one_chat_is_in_a_second_chat_started_after_the_first_closes() {
    let env = chat_env();
    let config_dir = env.dir.join("config");
    std::fs::create_dir_all(&config_dir).unwrap();
    write_settings(&config_dir, &chat_memory_on()).unwrap();

    let first = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("the first chat starts");
    // THE PREMISE: the door answers, and it answers with the workspace's own
    // canonical spelling — the same string the session's `cwd` carries. Without it,
    // "a different chat agrees with this one" would be true of two empty scopes.
    let scope = memory_scope(&env);
    assert_eq!(
        Path::new(&first.cwd),
        Path::new(&scope),
        "the scope the door names is the workspace the session runs in"
    );

    // The model asks for the fact, and the chat is closed: the restart boundary. The
    // Worker dies here and NOTHING in the table does — the `Db` file is the app's own
    // SQLite file across a restart, and the marker row is what a restart leaves behind
    // for the next boot to find.
    remember_through_the_verb(&env, PROBE).await;
    env.manager
        .close_session(&first.session_id)
        .await
        .expect("the first chat closes");
    assert!(
        env.db
            .chat_session_ids()
            .expect("the marker read")
            .contains(&first.session_id),
        "premise: the closed chat's marker row SURVIVED the close, so the table is not \
         torn down with the Worker - which is what makes the second chat's read a \
         cross-restart one"
    );

    let second = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("the second chat starts after the restart");
    assert_ne!(
        second.session_id, first.session_id,
        "a DIFFERENT chat, not the same one resumed"
    );
    // `system_prompt` is an `Option` on the envelope (a resume sends none), so the
    // read says which of the two a missing prompt would be.
    let prompt = env
        .wm
        .test_env_for(&second.session_id)
        .unwrap()
        .system_prompt
        .expect("a fresh chat starts with a prompt");
    assert!(
        prompt.contains(PROBE),
        "the memory the first chat was told is in the second chat's start prompt"
    );
    assert!(
        prompt.contains("<chat_memory>"),
        "inside the digest block the composer owns, so the model is told the text is \
         stored data rather than part of its instructions"
    );

    env.manager
        .close_session(&second.session_id)
        .await
        .expect("the second chat closes");
}

/// THE SAME SCOPE ON THE CHAT-SCRATCHPAD START PATH — the second reader of the table
/// inside `agent/session/`, and the one whose read a reader would least expect: the
/// Scratchpad re-attaches through `scratchpad.rs`, which resolves the scope itself.
///
/// A deleted or re-keyed read there leaves this prompt without the digest and nothing
/// else in the suite reddens, because every `push_values` memory case calls the PURE
/// core (`values_via`) with a hand-built rows array.
#[tokio::test]
async fn a_chat_scratchpad_start_carries_a_memory_stored_by_another_chat() {
    let env = chat_env();
    let config_dir = env.dir.join("config");
    std::fs::create_dir_all(&config_dir).unwrap();
    write_settings(&config_dir, &chat_memory_on()).unwrap();
    remember_directly(&env, PROBE);

    let scratch = env
        .manager
        .start_chat_scratchpad_session(&env.sink)
        .await
        .expect("the Chat Scratchpad starts");
    let prompt = env
        .wm
        .test_env_for(&scratch.session_id)
        .expect("the Scratchpad's start envelope is in the registry")
        .system_prompt
        .expect("a fresh Scratchpad starts with a prompt");
    assert!(
        prompt.contains(PROBE),
        "the Scratchpad's prompt carries the memory a plain chat stored, so both Chat \
         tenants read one scope"
    );
    assert!(prompt.contains("<chat_memory>"));

    env.manager
        .close_session(&scratch.session_id)
        .await
        .expect("the Scratchpad closes");
}

/// The scope is the TENANT's, and a manager no app data dir was ever attached to
/// resolves none: the door answers `None`, which is what makes every caller's empty
/// arm reachable rather than theoretical (an empty digest, an empty panel, a refused
/// `remember` frame).
#[test]
fn an_unwired_manager_resolves_no_memory_scope() {
    let dir = temp_config_dir();
    let sink: Arc<dyn EventSink> = Arc::new(NoopSink);
    let (manager, _wm, _db) = build_worker_manager(&dir, native_test_catalog(), &sink);
    assert_eq!(
        manager.chat_memory_workspace_key(),
        None,
        "no data dir means no Chat workspace, so there is no scope to read or write"
    );
}

/// THE INDEX RULE, spelled against a workspace whose two spellings DIFFER, which a
/// `TMPDIR` that is itself a symlink normally hides (macOS `/var` → `/private/var`,
/// and a redirected temp dir on any platform).
///
/// The rule is "the CANONICAL spelling", and the canonical one is what
/// `ensure_chat_workspace` returns — so what it returns and what the door answers
/// must be the SAME string, or a row written under one is read under the other and
/// the digest is silently empty. The workspace's real directory is reached through a
/// symlink here, so the pair the door is handed is [canonical, raw] and they are two
/// different strings: an index that changed from first to last reddens this case,
/// which no other case in the tree can do on a machine where the two agree.
///
/// WHAT MAKES THE TWO SPELLINGS DIFFER IS A REDIRECTING DIRECTORY, NOT A SYMLINK, so
/// only the redirect's MECHANISM is per-platform and NOTHING in the test is cfg'd. The
/// precondition this case needs is one app data dir whose configured spelling and
/// canonical spelling are different strings, and `std::fs::canonicalize` resolves
/// EVERY Windows redirect — a junction, a directory symlink, and a subst drive — so
/// each arm gets a real redirect and this pin runs on all three CI legs. The one
/// Windows-specific fact the arrangement rests on is asserted at the bottom rather
/// than assumed in prose: the link has to resolve to a directory the link is NOT
/// under, or there is one spelling and no index to pin.
///
/// (AGENTS.md's cfg rule — "if your macOS code holds a decision, the decision does
/// not belong behind the cfg", ADR 0061's `cfg`-free seam — is satisfied in the
/// stronger form: no arm is excluded, so no decision sits behind a cfg and no arm
/// loses the pin. The `#[cfg(unix)]` gate was the alternative, and it would have cost
/// exactly the thing this case exists to pin — macOS and Windows, two legs of three,
/// would have stopped proving the index rule.)
#[test]
fn the_memory_scope_is_the_canonical_spelling_the_workspace_itself_hands() {
    let base = ScratchDir::in_env_temp("chat-scope-", "appdata");
    let real = base.path().join("real-appdata");
    let redirected = base.path().join("redirected-appdata");
    std::fs::create_dir_all(&redirected).unwrap();
    std::fs::create_dir_all(&real).unwrap();
    // The redirect is a directory link whose OWN LAST COMPONENT does not exist yet,
    // which is why `redirected` is created above as a plain dir: `std::os::unix`
    // names the link by its new path, so a bare `symlink(&real, &redirected)` needs
    // `redirected` absent, while the app data dir a link sits INSIDE has to exist.
    // The spellings then differ at that component — `/…/redirected-appdata` is the
    // configured one and `/…/real-appdata` the canonical — for any dir under it.
    let link = redirected.join("chat-workspace-redirect");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&real, &link).expect("a symlink can be made");
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&real, &link).expect("a directory symlink can be made");
    let workspace = real.join("chat-workspace");
    std::fs::create_dir_all(&workspace).unwrap();

    let sink: Arc<dyn EventSink> = Arc::new(NoopSink);
    let dir = temp_config_dir();
    let (manager, _wm, _db) = build_worker_manager(&dir, native_test_catalog(), &sink);
    manager.attach_chat_workspace(redirected.join(link.file_name().expect("a link is named")));

    let keys = manager
        .chat_workspace_cwd_keys()
        .expect("a workspace that exists resolves two spellings");
    assert_eq!(
        keys.len(),
        2,
        "the fixture's premise: the two spellings are distinct here, so the index is \\
         observable at all - {keys:?}"
    );
    assert_ne!(
        keys[0], keys[1],
        "canonical FIRST, raw second, and the two differ on this machine"
    );
    // The door's answer must be a key of the SAME list it read. Spelled that way the
    // two halves of this case cannot drift into testing different workspaces: the
    // `canonicalize` below is a fixture's-eye view of what `ensure_chat_workspace`
    // returns, and `keys[0]` is what the manager says the canonical spelling is.
    assert_eq!(
        manager.chat_memory_workspace_key().as_deref(),
        Some(keys[0].as_str()),
        "the door answers the CANONICAL spelling - the one `ensure_chat_workspace` \\
         returns and therefore the one a stored row's `cwd` carries"
    );
    // ...and that it is the same string the fixture computed independently. `is_some`
    // rather than `is_some_and(|s| s == keys[0])`: the two must agree with each other,
    // not merely with whatever the door happened to answer.
    assert!(
        manager
            .chat_memory_workspace_key()
            .is_some_and(|scope| scope
                == std::fs::canonicalize(&workspace)
                    .unwrap()
                    .to_str()
                    .expect("a temp path is UTF-8")),
        "the door's scope is the canonical workspace path this fixture built"
    );
    // The ONE Windows-specific fact this arrangement rests on, asserted instead of
    // argued: a link only makes the two spellings differ if it resolves to a
    // directory the link is NOT under. If a redirect ever stopped redirecting, the
    // only thing that would say so is `len() == 2` collapsing to one spelling — a
    // message about the fixture's premise, from a pin whose name still claims the
    // index rule. This names the cause instead. (On `windows-latest` `symlink_dir`
    // needs Developer Mode or it fails where it is made — a panic at the call, not
    // here; a junction, the fallback that needs no privilege, would need
    // `std::os::windows`, which the mingw check cannot type-check, so it is not
    // invented here.)
    assert_eq!(
        std::fs::canonicalize(&link).unwrap(),
        std::fs::canonicalize(&real).unwrap(),
        "the link resolves to `real`, so the configured spelling the door was handed \\
         is not the canonical one - the redirect is what makes this case mean anything"
    );
}

/// A stored row with a chosen `cwd` and NO tenant marker - the shape a crash
/// between the Worker start and the marker write leaves behind.
fn seed_row(env: &ChatEnv, id: &str, cwd: PathBuf) {
    seed_row_in(env.db.as_ref(), id, cwd);
}

/// [`seed_row`] against any `Db` - the mail-leg test below has a `Db` and no Chat
/// workspace, so it cannot use the `ChatEnv` fixture.
fn seed_row_in(db: &Db, id: &str, cwd: PathBuf) {
    db.record_session(&SessionInfo {
        session_id: id.to_string(),
        cwd,
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("the seeded row writes");
}

/// The coding resume refuses a Chat Session, and refuses it BEFORE anything is
/// written: `chat-workspace/` must not become a Space, and the Chat row's `cwd`
/// must survive.
#[tokio::test]
async fn coding_resume_refuses_a_chat_session() {
    let env = chat_env();
    let space_dir = ScratchDir::in_env_temp("chat-session-", "space");

    let chat = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("start_chat_session");
    let coding = env
        .manager
        .start_session(space_dir.path().to_path_buf(), &env.sink)
        .await
        .expect("start_session");
    env.manager.close_session(&chat.session_id).await.unwrap();
    env.manager.close_session(&coding.session_id).await.unwrap();

    let err = env
        .manager
        .resume_session(&chat.session_id, space_dir.path().to_path_buf(), &env.sink)
        .await
        .expect_err("a Chat Session must not resume with the coding toolset");
    let message = err.to_string();
    assert!(
        message.contains(&chat.session_id),
        "the refusal names the id it refused: {message}"
    );
    assert!(
        message.contains("Chat Session"),
        "the refusal says which tenant the id belongs to: {message}"
    );

    // The coding resume registers the Space it resumes INTO, so the assertion is
    // specifically that the chat workspace is NOT among them.
    let workspace = std::fs::canonicalize(env.app_data.path().join("chat-workspace")).unwrap();
    let spaces = env.db.list_spaces().unwrap();
    assert!(
        spaces
            .iter()
            .all(|row| Path::new(&row.path) != workspace.as_path()),
        "the refused resume must not register the chat workspace as a Space: {spaces:?}"
    );
    assert_eq!(
        env.db
            .session(&chat.session_id)
            .unwrap()
            .expect("the chat row survives")
            .cwd,
        workspace.display().to_string(),
        "a refused coding resume must not move the Chat Session's cwd"
    );

    // The guard is not a blanket refusal: the ordinary coding resume still works.
    let resumed = env
        .manager
        .resume_session(
            &coding.session_id,
            space_dir.path().to_path_buf(),
            &env.sink,
        )
        .await
        .expect("a coding Session still resumes through the coding path");
    assert_eq!(resumed.session_id, coding.session_id);

    let _ = env.manager.close_session(&chat.session_id).await;
    let _ = env.manager.close_session(&coding.session_id).await;
}

/// The coding path ALSO refuses a Chat Session whose marker never landed - the
/// `cwd` backstop, and the reason the guard cannot read `chat_sessions` alone. A
/// Chat Session the coding path can resume is a Chat Session with `bash`.
#[tokio::test]
async fn coding_resume_refuses_an_unmarked_chat_session_by_its_cwd() {
    let env = chat_env();
    let space_dir = ScratchDir::in_env_temp("chat-session-", "space");

    // Create the workspace the way the start path does, then seed a row that IS in
    // it and carries NO marker.
    let chat = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("start_chat_session creates and canonicalizes the workspace");
    let workspace = chat.cwd.clone();
    env.manager.close_session(&chat.session_id).await.unwrap();
    seed_row(&env, "unmarked_chat_row", workspace.clone());

    assert!(
        !env.db
            .chat_session_ids()
            .unwrap()
            .contains("unmarked_chat_row"),
        "the fixture must model the crash window, not the normal path"
    );

    let err = env
        .manager
        .resume_session(
            "unmarked_chat_row",
            space_dir.path().to_path_buf(),
            &env.sink,
        )
        .await
        .expect_err("a chat-workspace row with no marker must not resume as coding");
    assert!(
        err.to_string().contains("unmarked_chat_row"),
        "the refusal names the id: {err}"
    );
    assert_eq!(
        env.db
            .session("unmarked_chat_row")
            .unwrap()
            .expect("the row survives")
            .cwd,
        workspace.display().to_string(),
        "the refused resume wrote nothing"
    );
}

/// The mirror direction: the Chat resume refuses a coding Session, and the coding
/// row's `cwd` survives the refusal (the `record_session` clobber the guard exists
/// to prevent). A row carrying NEITHER marker is refused too - the guard accepts
/// either marker, not any row.
#[tokio::test]
async fn chat_resume_refuses_a_coding_session() {
    let env = chat_env();
    let space_dir = ScratchDir::in_env_temp("chat-session-", "space");

    let coding = env
        .manager
        .start_session(space_dir.path().to_path_buf(), &env.sink)
        .await
        .expect("start_session");
    env.manager.close_session(&coding.session_id).await.unwrap();

    let err = env
        .manager
        .resume_chat_session(&coding.session_id, &env.sink)
        .await
        .expect_err("a coding Session must not resume in the chat workspace");
    assert!(
        err.to_string().contains(&coding.session_id),
        "the refusal names the id it refused: {err}"
    );
    assert_eq!(
        env.db
            .session(&coding.session_id)
            .unwrap()
            .expect("the coding row survives")
            .cwd,
        std::fs::canonicalize(space_dir.path())
            .unwrap()
            .display()
            .to_string(),
        "a refused Chat resume must not move the coding Session's cwd"
    );

    // A row that belongs to NO tenant is refused as well.
    let nowhere = ScratchDir::in_env_temp("chat-session-", "nowhere");
    seed_row(&env, "unmarked_coding_row", nowhere.path().to_path_buf());
    assert!(env
        .manager
        .resume_chat_session("unmarked_coding_row", &env.sink)
        .await
        .expect_err("a row with neither marker is not a Chat Session")
        .to_string()
        .contains("unmarked_coding_row"));
}

/// Guard B's other half: a Chat Session with NO `chat_sessions` row but a stored
/// `cwd` that IS the chat workspace still resumes as Chat. This is the
/// `cwd`-marker property ADR 0132 specified for Mail read from the resume side - the
/// Mail test that pinned it left with the email surface, and the `cwd`-only half of
/// that property is pinned for the surviving rows by
/// `a_mail_workspace_row_is_hidden_from_the_list_read_by_the_mail_leg` at the bottom of
/// this file - and it is the reason `assert_is_chat_session` accepts either marker
/// rather than only the table.
#[tokio::test]
async fn chat_resume_accepts_a_chat_session_with_no_marker_row_but_a_chat_cwd() {
    let env = chat_env();

    // The workspace has to EXIST for a Chat row to carry its cwd, and the start
    // path is what creates it.
    let chat = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("start_chat_session creates the workspace");
    let workspace = chat.cwd.clone();
    env.manager.close_session(&chat.session_id).await.unwrap();

    // The crash-window row: the `cwd` the start path would have written, no marker.
    seed_row(&env, "unmarked_chat_row", workspace.clone());
    assert!(
        !env.db
            .chat_session_ids()
            .unwrap()
            .contains("unmarked_chat_row"),
        "the premise: the marker write is the thing that never landed"
    );

    let resumed = env
        .manager
        .resume_chat_session("unmarked_chat_row", &env.sink)
        .await
        .expect("the chat-workspace cwd is the second marker - the session resumes as Chat");
    assert_eq!(resumed.session_id, "unmarked_chat_row");
    assert_eq!(
        resumed.cwd, workspace,
        "and it resumes in the chat workspace, not somewhere else"
    );
    assert!(
        env.db.list_spaces().unwrap().is_empty(),
        "resuming a Chat session must never register the chat workspace as a Space"
    );

    let _ = env.manager.close_session("unmarked_chat_row").await;
}

/// THE MAIL-LEG WIRING (ADR 0132), read from the side that reaches a user's disk: a
/// stored `sessions` row whose `cwd` is the mail workspace and which carries NO
/// marker of any kind is ABSENT from `SessionManager::list_sessions` - the sidebar's
/// snapshot - while an ordinary coding Session in the same database is still there.
///
/// WHY THIS IS A WIRING TEST AND NOT A FILTER TEST. The fold itself is pinned
/// independently in `storage/db/tests/tenant_filter.rs`, which drives
/// `apply_tenant_exclusions_by_cwd` with hand-built filters - including one keyed on
/// `/tmp/mail-workspace` - so the `cwd_matches` behaviour on this path is covered
/// without any mail code. What NO unit test can cover is `mod.rs`'s filter block
/// actually PUSHING the mail leg: delete that `filters.push` and every filter-level
/// test above still passes, because each of them hands the fold one tenant's evidence.
/// This test is the only thing that reddens when the leg stops being pushed, which is
/// the failure mode that shipped - the email strip removed the reader and nothing went
/// red.
///
/// THE PREMISE IS THE ROWS, NOT THE FILTER: they are seeded straight into `archimedes.db`
/// with no marker because that is the state a machine that used Mail Mode is in now -
/// the `mail_sessions` table and the start path that wrote both are gone, so the
/// `cwd` is the ONLY evidence left, exactly the crash window the Chat `cwd` backstop
/// covers except that here it is the permanent state.
///
/// WHAT THE DISCRIMINATING HALF IS. The second conjunct: the coding row SURVIVES. A
/// filter that answered "hide everything" when the workspace does not resolve, or one
/// that matched by PREFIX (`mail-workspace` is a prefix of nothing here, but a
/// `mail-workspace-room` Space would be caught by one), would pass the absence
/// assertion by emptying the list. Both halves together are what makes "absent"
/// evidence of exclusion rather than of a read that returned nothing.
#[tokio::test]
async fn a_mail_workspace_row_is_hidden_from_the_list_read_by_the_mail_leg() {
    let dir = temp_config_dir();
    let app_data = ScratchDir::in_env_temp("mail-workspace-", "appdata");
    let sink: Arc<dyn EventSink> = Arc::new(NoopSink);
    let (manager, _wm, db) = build_worker_manager(&dir, native_test_catalog(), &sink);

    // THE STATE ON DISK, and it is NOT this test's to invent beyond creating the
    // directory: the deleted Mail start path created `mail-workspace/` under the app
    // data dir and canonicalized it before `record_session`, so a row that ever
    // existed implies the directory does. The helper is non-creating on purpose, so
    // the create has to happen here.
    let mail_workspace = app_data.path().join("mail-workspace");
    std::fs::create_dir_all(&mail_workspace).unwrap();
    let canonical_workspace = std::fs::canonicalize(&mail_workspace).unwrap();

    let coding_space = ScratchDir::in_env_temp("mail-workspace-", "space");
    seed_row_in(
        db.as_ref(),
        "legacy_mail_session",
        canonical_workspace.clone(),
    );
    seed_row_in(
        db.as_ref(),
        "legacy_mail_session_raw_cwd",
        mail_workspace.clone(),
    );
    seed_row_in(
        db.as_ref(),
        "ordinary_coding_session",
        std::fs::canonicalize(coding_space.path()).unwrap(),
    );

    // THE PREMISE, asserted before the read under test: every row is in the TABLE, so
    // a snapshot that omits the mail rows is a snapshot that excluded them. Without
    // this, an empty list would satisfy the absence assertion below.
    let stored: Vec<String> = db
        .list_sessions(true)
        .unwrap()
        .into_iter()
        .map(|row| row.id)
        .collect();
    assert_eq!(
        stored,
        vec![
            "legacy_mail_session",
            "legacy_mail_session_raw_cwd",
            "ordinary_coding_session"
        ],
        "the table holds all three rows - absence from the snapshot below is therefore \
         the filter's doing and not the fixture's"
    );

    // The app data dir, wired the way `lib.rs` wires it: the SAME value the app
    // resolved from `dirs::data_dir()` for the crash log, the diagnostics dir and
    // `chat-workspace/`. The mail workspace was joined onto that same value while Mail
    // Mode existed, which is what makes one field able to reach both tenants' rows.
    manager.attach_chat_workspace(app_data.path().to_path_buf());

    let listed: Vec<String> = manager
        .list_sessions(true)
        .await
        .expect("the list read succeeds")
        .into_iter()
        .map(|info| info.session_id)
        .collect();

    // BOTH SPELLINGS, one row each. On this machine the two are the SAME path, so the
    // absence assertion below passes for either key alone — what it cannot pass for is
    // a leg that matched only ONE spelling on a machine where they differ (a redirected
    // data dir, a symlinked home, a path whose canonical form is not the configured
    // one), and there the canonical-only variant hides the well-behaved row and lets
    // the raw one through with nothing reddening. `storage/db/tests/tenant_filter.rs`
    // pins the fold on two spellings with hand-built keys; this is the same property
    // read off the wired leg, with two rows instead of a unit fixture.
    assert!(
        !listed
            .iter()
            .any(|id| id == "legacy_mail_session" || id == "legacy_mail_session_raw_cwd"),
        "a mail-workspace row with no marker must not reach the sidebar snapshot - \
         Settings -> Detached sessions would file it there, where Reopen Space opens \
         `mail-workspace` as a tab and Clear all wipes its transcripts (ADR 0132): \
         {listed:?}"
    );
    assert_eq!(
        listed,
        vec!["ordinary_coding_session".to_string()],
        "the exclusion is the mail rows and nothing else - an ordinary coding Session in \
         the same database is still the user's own"
    );
    assert!(
        listed.len() < stored.len(),
        "the snapshot is SMALLER than the table it was read from, so the absence above \
         is exclusion and not a read that returned nothing"
    );

    // AND THE CONTRAST THAT PROVES THE LEG IS NOT WHAT HIDES IT: with the same three
    // rows and NO app data dir wired, the mail leg contributes nothing (an unwired
    // manager answers `None` - "no evidence" - and the filter excludes nobody), so the
    // mail rows come back. A leg that hid them regardless of the wiring would be
    // hiding on a guess.
    let mut unwired = SessionManager::new(dir.to_path_buf());
    unwired.attach_db(db.clone());
    let unwired_listed: Vec<String> = unwired
        .list_sessions(true)
        .await
        .expect("the unwired list read succeeds")
        .into_iter()
        .map(|info| info.session_id)
        .collect();
    assert_eq!(
        unwired_listed,
        vec![
            "legacy_mail_session",
            "legacy_mail_session_raw_cwd",
            "ordinary_coding_session"
        ],
        "an unwired manager excludes nobody - the mail leg fails OPEN on its own filter \
         rather than turning 'no data dir' into 'hide everything'"
    );
}
