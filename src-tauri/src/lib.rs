pub mod agent;
// T5/S2: `skills.rs`, `agents.rs` and `roots.rs` moved to `fulcrum-core` (they
// are inside the `{tools, web, boundary}` closure — `boundary.rs` imports both
// `skills::{user_roots,space_roots}` and `agents::{user_roots,space_roots}`).
// These are RE-EXPORTS at the crate root rather than `pub mod` declarations, so
// every pre-existing `crate::skills::…` / `crate::agents::…` path inside the
// desktop and every `archimedes_lib::skills::…` path in `tests/` keeps resolving
// with ZERO edits — the same Step A.2 mechanism `agent/mod.rs` uses. `roots`
// stays crate-internal on BOTH sides (its only two callers moved with it), so it
// is absent here exactly as it was `pub(crate)` before.
pub use agent::{agents, skills};
pub mod attention;
pub mod commands;
// Task 4 (godfile decomposition): `ProductionWorkerFactory` moved to
// `commands::key_focus`, but `agent/session/mod.rs` reaches it as
// `crate::ProductionWorkerFactory`. This RE-EXPORT keeps that crate-root path
// resolving with zero edits at the call site — the same mechanism the two
// `pub use agent::…` lines beside this one use, and it keeps `lib.rs` as the
// place the crate's seams are named.
pub use commands::key_focus::ProductionWorkerFactory;
pub mod config;
pub mod linux_env;
// Alphabetical: `li` < `na`. `rustfmt` re-sorts the `pub mod` block on every run,
// so the position is not fragile — the comment is what stops a later reader
// reading the file as if `lever` had been added out of order, or "tidying" it by
// moving the line. See ADR 0147.
pub mod lever;
pub mod navigation_guard;
pub mod open;
pub mod storage;
#[doc(hidden)]
pub mod test_support;
pub mod text;
pub mod types;
mod window_title;

use std::{path::PathBuf, sync::Arc};

use tauri::Manager;

use crate::agent::worker::manager::{WorkerFactory, WorkerManager};
// Task 4 (godfile decomposition): the key-focus cluster moved to
// `commands::key_focus`, but the CALLER stays here — `run_event_callback`'s
// `Ready`/`Focused` arm and the attention focus probe both drive it, and they
// keep passing `cfg!(windows)` as DATA (the shape that lets a Linux test execute
// the Windows branch). Exactly the four items this file's non-test code names:
// `webview_focus_trace` and `worker_program_from` are reached only by the tests
// below, so importing them here would be an unused import.
use crate::agent::{
    crashlog, debuglog, diagnostics, provider_auth, SessionManagerBuilder, SubagentSessionManager,
    TranscriptPersister,
};
use crate::commands::key_focus::{
    focus_probe_trace, grab_webview_key_focus, key_focus_grab_needed, KeyFocusTrigger,
};
use crate::{lever::notify, storage::Db};

/// The provider-credential refresher's start seam: a factory turns the deps
/// into a live [`SupervisorRefresher`], or into `None` (no loop). A FUNCTION
/// POINTER (not a closure / trait object) because the choice is made by the
/// caller of `setup_dirs*`, once, at startup.
pub type RefresherFactory<R> =
    fn(&provider_auth::SupervisorRefresherDeps<R>) -> Option<provider_auth::SupervisorRefresher>;

/// The retention loop's start seam — the same shape as [`RefresherFactory`]: a FUNCTION POINTER,
/// because the choice is made by the caller of `setup_dirs*`, once, at startup; and `Option`
/// because the test-facing entries decline it. A loop that deleted rows during `cargo test` would
/// take other tests' transcripts with it, so `None` is the whole test-facing story.
pub type RetentionFactory =
    fn(&agent::retention::RetentionDeps) -> Option<agent::retention::RetentionLoop>;

/// The `setup_dirs` seam (the `test_support` pattern — the injectable
/// `WorkerFactory`): `None` = the production factory (`current_exe()`);
/// `Some(factory)` = the test factory (the `fake_worker` fixture — the
/// `tests/ipc.rs` headless command-surface test). This is the entry `run` would
/// call were it not for the credential refresher, so it is the whole-app path
/// every test drives.
///
/// Starts NO credential refresher (the `None` factory below): the signature is
/// the one `tests/ipc.rs` calls, and the tests that run this whole-app path must
/// not inherit a background loop. The production entry is
/// [`setup_dirs_with_factory_refresher`].
pub fn setup_dirs_with_factory<R: tauri::Runtime>(
    app: &tauri::App<R>,
    config_dir: PathBuf,
    app_data_dir: PathBuf,
    worker_factory: Option<Arc<dyn WorkerFactory>>,
) -> Result<(), Box<dyn std::error::Error>> {
    init_dir_deps(app, config_dir, app_data_dir, worker_factory, None, None)
}

/// The production entry: the shared core WITH the credential refresher started
/// through [`provider_auth::production_refresher_factory`]. Called by [`run`]'s
/// `setup` closure and by nothing that a test drives.
pub fn setup_dirs_with_factory_refresher<R: tauri::Runtime>(
    app: &tauri::App<R>,
    config_dir: PathBuf,
    app_data_dir: PathBuf,
    worker_factory: Option<Arc<dyn WorkerFactory>>,
) -> Result<(), Box<dyn std::error::Error>> {
    init_dir_deps(
        app,
        config_dir,
        app_data_dir,
        worker_factory,
        Some(provider_auth::production_refresher_factory),
        Some(agent::retention::production_retention_factory),
    )
}

/// The shared core of every `setup_dirs*` entry point (the body
/// [`setup_dirs_with_factory`] used to carry), plus the refresher seam as its
/// last parameter.
///
/// `refresher_factory`: `None` = no loop (every test-facing entry point);
/// `Some(factory)` = production. The started handle is stored in the managed
/// `Arc<Mutex<Option<SupervisorRefresher>>>` slot so it stays REACHABLE (a test
/// that wants the loop can `stop()` it) and so `Drop` is the census backstop.
fn init_dir_deps<R: tauri::Runtime>(
    app: &tauri::App<R>,
    config_dir: PathBuf,
    app_data_dir: PathBuf,
    worker_factory: Option<Arc<dyn WorkerFactory>>,
    refresher_factory: Option<RefresherFactory<R>>,
    retention_factory: Option<RetentionFactory>,
) -> Result<(), Box<dyn std::error::Error>> {
    // The persistence database lives in the app data directory.
    let db = Arc::new(
        Db::open(&app_data_dir.join("archimedes.db"))
            .map_err(|e| -> Box<dyn std::error::Error> { e.into() })?,
    );
    // NO BOOT PURGE OF `scratchpad_sessions`. A Scratchpad transcript now PERSISTS
    // across restarts and is re-attached on the next Space entry
    // (`commands::scratchpad::scratchpad_ensure_session` →
    // `SessionManager::start_scratchpad_session`), so purging here would delete
    // every transcript before the UI could reach it. The purge was load-bearing
    // BEFORE this change — it is what kept "rows exist" and "rows are reachable"
    // equivalent, and deleting these two lines without the re-attach would have
    // accumulated transcripts nothing could open. `Db::purge_scratchpad_sessions`
    // stays defined and tested as a verb production no longer calls.

    // The event sink (TauriSink) is managed state so commands — and the
    // headless IPC test — can obtain it without an `AppHandle` parameter.
    //
    // It must be managed under the TRAIT-OBJECT type `Arc<dyn EventSink>`:
    // the commands resolve it as `State<Arc<dyn EventSink>>` and Tauri's
    // state registry is keyed by TypeId — managing the concrete
    // `Arc<TauriSink<R>>` registers a different key, and `start_session`
    // fails at runtime with "state not managed for field `sink`".
    // (`Arc::<dyn EventSink>::new` doesn't compile because `dyn EventSink`
    // is unsized, so the coercion is spelled as an annotated binding.)
    //
    // ⚠ THE SINK IS NOW A TEE: `TeeEventSink` wraps the `TauriSink` and forwards
    // every event to BOTH the webview (inner sink) and the lever control plane's
    // `RemoteEventBus` (non-blocking). The webview path is byte-identical — the
    // tee's inner half IS the `TauriSink` — and the bus is a best-effort tap for
    // the later controller bridge. The tee is managed under the SAME trait-object
    // type, so every existing `State<Arc<dyn EventSink>>` resolution keeps working.
    let sink = lever::remote::manage_controller_state(app);
    // (#155, Task 3) The batching decorator, installed at the ONE production
    // seam the per-frame store writes flow through. `persister` holds it as
    // `Arc<dyn FulcrumPersistence>` (that is the field type
    // `TranscriptPersister::new` takes), so the SAME `Arc` is also managed under
    // its own concrete TypeId: `flush()` is not on the trait — putting it there
    // would teach the crate's seam about a `Db` it cannot name — and a
    // `dyn`-erased `Arc` has no way back to the concrete type. `RunEvent::Exit`
    // and the router's flush points reach it through that managed handle.
    let batched = Arc::new(crate::storage::BatchingPersistence::new(db.clone()));
    app.manage(batched.clone());
    let persister = Arc::new(TranscriptPersister::new(batched.clone()));
    // Cloned for the retention loop's deps BEFORE `batched` is MOVED into the
    // builder below (the same window the refresher's clone sits in).
    let retention_batched = batched.clone();

    let mut builder =
        SessionManagerBuilder::new(config_dir.clone(), db.clone(), sink.clone(), persister)
            // The decorator the router's flush points and `RunEvent::Exit` drain.
            .with_batched(batched)
            .with_crash_log_dir(app_data_dir.clone())
            // The Worker's `diagnostics.log` directory — THE SAME `app_data_dir`
            // the line above takes, and the same one `diagnostics::init` arms the
            // Supervisor with, so the Supervisor and its Workers write ONE file
            // (the point of the channel: a supporter is handed one log, not two
            // half-logs). A separate field from `crash_log_dir` on purpose — the
            // two share a VALUE, not a MEANING.
            .with_diagnostics_dir(app_data_dir.clone())
            // (Context-controls Task 4) The Supervisor's app-data root rides
            // every `start` envelope (`StartEnv::with_app_data_dir`) so the
            // Worker can resolve the session's saved-output directory
            // `<app_data_dir>/tool-results/<session-id>/` WITHOUT calling
            // `dirs::data_dir()` itself. The SAME `app_data_dir` the lines
            // above take — a fourth USE of the one value `setup()` resolved,
            // never a second `dirs::data_dir()` call.
            .with_app_data_dir(app_data_dir.clone())
            // The Chat tenant's workspace parent (ADR 0135): the SAME
            // `app_data_dir` again — `chat-workspace/` is joined onto it by
            // `agent/session/chat_workspace.rs`. This is a third USE of the one
            // value `setup()` resolved, never a second `dirs::data_dir()` call.
            .with_chat_workspace(app_data_dir.clone())
            .with_subagent_manager(Arc::new(SubagentSessionManager::new()))
            .with_dead_bound_secs(
                crate::config::load_settings(&config_dir).subagent_dead_bound_secs,
            );

    if let Some(wf) = worker_factory {
        builder = builder.with_worker_factory(wf);
    }

    let handle_any = Box::new(app.handle().clone()) as Box<dyn std::any::Any>;
    if let Ok(handle) = handle_any.downcast::<tauri::AppHandle<tauri::Wry>>() {
        builder = builder.with_app_handle(*handle);
    }

    let (manager, wm) = builder.build();

    // The `WorkerManager` is managed state (the `set_space_trusted`
    // command's running-Workers `Config` push + the `test_support`
    // registry accessor).
    // Cloned for the retention loop's deps BEFORE `wm` is MOVED below (the
    // retention gate reads `test_session_count` + `test_drive_count`).
    let retention_worker_manager = wm.clone();
    app.manage(wm);
    // The manager is `Sync` (its mutable state is `Arc<Mutex<…>>`
    // internally), so it is shared directly without an outer lock.
    //
    // Cloned for the refresher's deps BEFORE it is managed under its own
    // TypeId: the loop pushes to the SAME `Arc<SessionManager>` the commands
    // use, so a credential refresh reaches the live sessions without a state
    // lookup that could silently miss.
    let refresher_manager = manager.clone();
    let retention_manager = manager.clone();
    app.manage(manager);
    // Cloned for the retention loop's deps BEFORE `db` is MOVED below (one
    // `Arc<Db>` is enough: sweep, VACUUM and the latch are all its methods).
    let retention_db = db.clone();
    app.manage(db);
    app.manage(commands::skill_remotes::SkillRemotesState::new(
        app_data_dir.join("skill-remotes"),
    ));
    // The attention countdown (ADR 0038/0039): the renderer decides WHEN and
    // WHAT, Rust only counts down — a backgrounded webview is throttled
    // (tauri-apps/tauri#5250) and a hidden window is this feature's whole
    // customer, so the clock cannot live in the renderer. Both external facts
    // are boxed seams (the timer stays testable with no window and no OS
    // notification, and this fn stays generic over `R`).
    //
    // The focus probe FAILS OPEN for firing: a missing window or an
    // `is_focused()` error yields `false` = "not focused" → the alert fires. A
    // window that cannot report its focus is certainly not the window the user
    // is reading.
    //
    // The raw answer is reduced by [`focus_probe_trace`], which exists so the
    // three cases are DISTINGUISHABLE in the debug log: under GNOME/Wayland
    // "no window labelled main", "`is_focused()` refused" and "it answered
    // `true`" all produce the same silence today, and only one of them is the
    // probe working as designed. The ruling is unchanged — the log is the only
    // addition.
    let focus_handle = app.handle().clone();
    let focus: crate::attention::FocusProbe = std::sync::Arc::new(move || {
        let raw = focus_handle
            .get_webview_window("main")
            .map(|w| w.is_focused().map_err(|e| e.to_string()));
        let (focused, line) = focus_probe_trace(raw);
        debuglog::log(&line);
        focused
    });
    // The text is composed by the renderer and passed through verbatim; a
    // delivery failure (no notification server on this desktop session) is
    // silently swallowed — the alert is a courtesy, never an error to surface.
    // That promise is to the USER and stands unchanged; what changes is that the
    // `ARCHIMEDES_DEBUG` log now hears the `Display` of the failure instead of
    // nothing, which is the difference between "we tried and the OS said no" and
    // "we never tried".
    //
    // Which transport runs is the seam's own business (`attention::delivery`):
    // the session-bus desktops send it themselves over ONE process-lifetime
    // session-bus connection that carries every alert — opened with the first
    // alert and held, so there is no per-alert bus name for a desktop to watch
    // vanish (ADR 0103, superseding the per-alert retention ADR 0038 measured) —
    // and macOS/Windows go through the plugin.
    let deliver = attention::delivery::production(app.handle());
    app.manage(std::sync::Arc::new(attention::AttentionTimer::new(
        focus, deliver,
    )));

    // The provider-credential refresher (issue #125): the slot is managed so the
    // handle stays REACHABLE — a test that started a loop can `stop()` it, and
    // `Drop` on the `SupervisorRefresher` (cancel + abort) is the census
    // backstop for one that merely went out of scope. `None` in the slot is the
    // test-facing shape (no loop was started).
    let refresher_slot: Arc<std::sync::Mutex<Option<provider_auth::SupervisorRefresher>>> =
        Arc::new(std::sync::Mutex::new(None));
    // T7's budget ledger (issue #132). Constructed ONLY on the production
    // branch: a test-facing entry point (`setup_dirs_with_factory`)
    // manages NO poller at all, so `get_provider_budget` takes its documented
    // degrade (`Ok(vec![])`) in a test app, and no test inherits budget work
    // (the poller spawns nothing by itself — it is a passive ledger the refresher
    // loop drives, and that loop is suppressed on every test path).
    let budget_poller =
        std::sync::Arc::new(std::sync::Mutex::new(provider_auth::budget_poller_for(
            config_dir.clone(),
            provider_auth::store::auth_file_path(),
            provider_auth::budget::BUDGET_POLL_INTERVAL_MILLIS,
        )));
    if let Some(factory) = refresher_factory {
        let deps = provider_auth::SupervisorRefresherDeps {
            // Ruling R3: the loop reads the SAME path production resolution uses
            // — `provider_auth::store::auth_file_path()` (the platform DATA dir,
            // beside `mcp-auth.json`). Never a hand-rolled `dirs::data_dir()`
            // join here and never anything under `config_dir`: one resolver, one
            // path, so the loop and the dispatcher cannot drift apart.
            auth_file_path: provider_auth::store::auth_file_path(),
            session_manager: refresher_manager,
            app_handle: app.handle().clone(),
            // T7's budget poller (issue #132): the SAME `Arc<Mutex<…>>` managed
            // below (so the `get_provider_budget` command reads the facts this
            // loop writes). The cadence is the default 15 s; the settings home
            // and the DATA-dir store path are INJECTED into the poller, which
            // never resolves either of them itself. Since S7.2 the settings home
            // crosses as a `ProviderSource` (`budget_poller_for` wraps
            // `load_settings` here) — the crate's poller holds no directory and
            // reads no `settings.json`.
            budget_poller: Some(budget_poller.clone()),
        };
        // The factory is SYNC and DECLINES (returns `None`) when it cannot get a
        // runtime to hold the loop, so a start failure here is a `None` in the
        // slot — never a panic inside `tokio::spawn`. Which runtime it uses (and
        // why the `setup` hook is not itself a tokio context) is
        // `production_refresher_factory`'s documented decision; the test-facing
        // entries pass `None` for the factory and never reach this block.
        if let Some(refresher) = factory(&deps) {
            *refresher_slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(refresher);
        }
    }
    app.manage(refresher_slot);
    // The ledger is managed under its OWN TypeId so the command can
    // `try_state` it (and degrade to `Ok(vec![])` when it is absent).
    if refresher_factory.is_some() {
        app.manage(budget_poller);
    }
    // The transcript retention loop (docs/research/database-size-unbounded-transcript-growth.md
    // §"Approved design (2026-11-22)", parts 5 and 6). THE SAME DISCIPLINE as the refresher above:
    // `None` on every test-facing entry point, because a loop that deleted rows during `cargo test`
    // would take other tests' transcripts with it. The started handle is managed so it stays
    // REACHABLE (a test can `stop()` it) and so `Drop` is the census backstop; `None` in the slot is
    // the test-facing shape, so the absence is DETECTABLE and not merely true.
    let retention_slot: Arc<std::sync::Mutex<Option<agent::retention::RetentionLoop>>> =
        Arc::new(std::sync::Mutex::new(None));
    if let Some(factory) = retention_factory {
        // FOUR clones, all inside the window in which every one of them is still a live owned
        // value: `retention_db` (before `app.manage(db)`), `retention_manager` (before
        // `app.manage(manager)`), `retention_worker_manager` (where `wm` MOVES), `retention_batched`
        // (where `batched` MOVES). One `Arc<Db>` is enough: the sweep, the VACUUM and the
        // `user_version` latch are all inherent methods on it.
        let deps = agent::retention::RetentionDeps::new(
            retention_db,
            retention_manager,
            retention_worker_manager,
            retention_batched,
        );
        // SYNC, and it DECLINES (returns `None`) rather than panicking when there is no runtime to
        // hold the loop — which runtime it picks and why the `setup` hook is not a tokio context is
        // `production_retention_factory`'s documented decision.
        if let Some(handle) = factory(&deps) {
            *retention_slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(handle);
        }
    }
    app.manage(retention_slot);
    Ok(())
}

/// The Worker mode (ADR 0025): the thin desktop shim over the crate's Worker
/// entry (`archimedes_codes_harness::worker::run_worker`, which builds the tokio runtime and
/// runs the stdio JSONL `run_worker_inner`). Checked BEFORE Tauri init in `main`
/// — the Tauri runtime never starts in a Worker.
///
/// Since T8/S8.4 the runtime construction and the whole Worker live in
/// `fulcrum/src/worker/`; this function's ONLY job is to hand the crate the two
/// desktop-only behaviours it may not name (ADR 0091 — the shape crosses, the
/// substance stays):
///
///   * `crate::open::desktop_open_requester()` — the tauri-backed browser opener
///     (`open.rs` is `tauri`, so it cannot move into the crate). It reaches
///     `AgentLoop::new` through `WorkerCore::new` → `default_build_loop`. Passing
///     anything else here still COMPILES — that is exactly the silent failure
///     `open.rs::the_production_loop_caller_passes_the_desktop_opener` pins, and
///     since S8.4 that pin reads THIS function: this is the one desktop → crate
///     hand-off the Worker boundary exists to prove.
///   * the crash hook — `agent/crashlog.rs` stays desktop (the crate needs none
///     of it), so the desktop passes the install closure. The tag (`"worker"`)
///     and the `base.join("archimedes")` layout are unchanged; the directory is
///     resolved inside the crate at install time and handed to the hook, so the
///     hook resolves nothing during the panic.
///
/// The signature stays parameterless — `archimedes_lib::run_worker()` is
/// `main.rs`'s contract for the `--worker` flag, and `main.rs` is untouched.
pub fn run_worker() {
    archimedes_codes_harness::worker::run_worker(
        crate::open::desktop_open_requester(),
        Some(std::sync::Arc::new(|dir: std::path::PathBuf| {
            crate::agent::crashlog::install_panic_hook("worker", dir)
        })),
    );
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Linux compatibility env vars (Settings → General). GTK / WebKitGTK read them
    // once during `Builder::build`, so they are exported FIRST, while still
    // single-threaded. See `linux_env` for the precedence rules.
    #[cfg(target_os = "linux")]
    linux_env::apply_saved();
    // The Supervisor's crash hook (ADR 0025 Task 6 — the Task-2 shared
    // hook, tag `"supervisor"`): a Supervisor panic STILL kills the app
    // (it IS the app — the `release` profile's `panic = "unwind"` only
    // protects the WORKERS), but a `crash-<ts>-supervisor-<pid>.log` now
    // exists; the live Workers exit cleanly on the stdin EOF (the
    // `worker_smoke` test's EOF case). The `ARCHIMEDES_DEBUG` init
    // reads the var ONCE (the cached check — `log` is a free no-op when
    // unset).
    //
    // The directory is resolved HERE, at install time, and handed to the
    // hook: the hook must never resolve anything during the panic, or the
    // closure occupying the single process-global hook slot decides where
    // every thread's crash log goes.
    //
    // A `None` data dir is not a supported state — `setup()` hard-fails
    // on it (`lib.rs`, "could not resolve the platform data dir"), so
    // skipping the hook here is belt-and-braces, not a mode.
    if let Some(base) = dirs::data_dir() {
        crashlog::install_panic_hook("supervisor", base.join("archimedes"));
        // The always-on diagnostics channel (ADR 0110): armed HERE, beside the
        // two inits it sits with, because the engine's channel is UNARMED until
        // a host injects the directory — and unlike `debuglog` there is no env
        // var to flip, by design (the gated log is the protocol transcript; this
        // one carries the refusal lines that explain a silence, and it is read
        // by a supporter for a user who never set anything). The directory is
        // the SAME one the crash hook and the protocol log already use, resolved
        // once here — this line adds no second `dirs::data_dir()` call.
        diagnostics::init(Some(base.join("archimedes")));
    }
    debuglog::init_from_env();
    // The navigation guard (ADR 0051 Task 3): a navigation to anything that is
    // not the app's OWN page is refused, so an anchor nobody wrote a handler
    // for cannot replace this frameless window (no back, no reload). It is a
    // `plugin::Builder` hook rather than a window-builder one because the app
    // window is declared in `tauri.conf.json`, and a plugin's hook IS consulted
    // for a config-created webview; any plugin that says no wins
    // (`tauri-2.12.2/src/plugin.rs:953-962`). `TAURI_DEV_HOST` is read ONCE
    // here so the predicate itself stays pure — see `crate::navigation_guard`
    // for what is allowed, and why (the app's own url, and IPC, must not be
    // refused).
    let dev_host = std::env::var("TAURI_DEV_HOST").ok();
    // The turbofish is load-bearing: nothing else pins the plugin's `R` nor
    // the config type `C`, so inference gives up.
    let navigation_guard = tauri::plugin::Builder::<tauri::Wry>::new("navigation-guard")
        .on_navigation(move |webview, url| {
            crate::navigation_guard::is_render_webview(webview.label())
                || crate::navigation_guard::is_app_url(url, dev_host.as_deref())
        })
        .build();
    let app = tauri::Builder::default()
        // Single-instance FIRST, and the order is load-bearing rather than
        // stylistic. A plugin's `setup` hook runs during `Builder::build`, before
        // the event loop AND before this app's own `.setup()` closure — so a
        // plugin placed after dialog/opener/window-state/notification/updater
        // would exit-on-second-instance AFTER all of those had already run. The
        // callback is the "a human opened it" signal; the plugin hands it the
        // second instance's argv and cwd, and the second instance never reaches
        // `Builder::run`.
        //
        // ⚠ `args` is an OWNED `Vec<String>` (the bound is
        // `FnMut(&AppHandle<R>, Vec<String>, String)`), so the slice is spelled
        // `&args[..]`. The closure captures nothing, which is what satisfies the
        // bound's `+ Send + Sync + 'static`.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            commands::autostart_launch::reveal_on_second_launch(app, &args[..]);
        }))
        .plugin(navigation_guard)
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            // issue #91: the render webview for a `fetch_content` escalation
            // is built `visible(false)`, but this plugin's default flags are
            // `StateFlags::all()` — including `VISIBLE` — and its
            // `on_window_ready` restore `show()`s + `set_focus()`es any label
            // with NO saved state. Every render label embeds a fresh uuid, so
            // it never has one: the plugin was revealing a window the app
            // deliberately hid, and stealing focus. The filter (a prefix test,
            // not `with_denylist`'s exact labels — the render label set is not
            // enumerable in advance) also keeps those labels from permanently
            // growing `.window-state.json`. `main` stays tracked: `tauri.conf.json`
            // ships `"visible": false` and ADR 0021 relies on this plugin to
            // reveal it, so no `with_state_flags` change here.
            tauri_plugin_window_state::Builder::default()
                .with_filter(crate::navigation_guard::should_track_label)
                .build(),
        )
        // The OS notification for an attention alert (ADR 0038) — called from
        // Rust only, so no capability entry and no npm package (the plugin's
        // `request_permission` is a documented no-op on desktop).
        .plugin(tauri_plugin_notification::init())
        // The auto-updater (ADR 0053) — a BUILDER, not `init()`. Registered for
        // the Rust side only: nothing in `capabilities/default.json` refers to it,
        // so the webview reaches it through our three commands and never holds
        // updater or restart rights. It is also the ONE target-gated plugin here
        // (its dep is gated to the three desktop OSes, which is all this app
        // builds); a mobile port would gate this registration and `commands::update`
        // with the same `cfg` — `generate_handler!` takes no per-entry `cfg`, so it
        // would be a second handler list, not an attribute.
        .plugin(tauri_plugin_updater::Builder::new().build())
        // Launch at login (card #106). BUILDER, not `init()`, because the argv
        // marker is baked at build time: `.arg(..)` feeds `Builder::arg` →
        // `setup` → `set_args`, and NOTHING is written to the OS until `enable()`
        // runs — which is what makes the default-OFF constraint cheap.
        // `MacosLauncher` has exactly two variants (`LaunchAgent` `#[default]`,
        // `AppleScript`) and neither is `SMAppService`, so macOS gets a
        // `~/Library/LaunchAgents` plist with no app identity — the entry carries
        // no app identity and never appears under "Open at Login". Recorded in
        // `docs/features/autostart-into-tray-known-gaps.md`.
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg(crate::commands::autostart_launch::LAUNCH_MARKER)
                .build(),
        )
        .invoke_handler(crate::remote_invoke_handler![
            commands::app_info,
            commands::sessions::start_session,
            commands::sessions::send_prompt,
            commands::sessions::close_session,
            commands::sessions::respond_permission,
            commands::sessions::respond_interactive_request,
            commands::sessions::resume_session,
            commands::sessions::rewind_session,
            commands::sessions::set_session_config_option,
            commands::sessions::cancel_session,
            commands::sessions::compact_session,
            commands::sessions::get_stalled_info,
            commands::history::list_sessions,
            commands::history::load_history,
            commands::history::delete_session,
            commands::history::set_session_archived,
            commands::history::session_recency,
            commands::history::reorder_sessions,
            commands::execution_directory::change_session_execution_directory,
            commands::execution_directory::get_session_execution_directory,
            commands::git::get_session_git_summary,
            commands::worktree::create_session_worktree,
            commands::settings::get_settings,
            // The spend/budget read (issue #132) — the Settings page's mount
            // fetch. Platform-neutral Rust, `cfg`-blind like the rest of the
            // list; joins `get_settings`/`save_settings` in the default
            // window's IPC surface (no capability entry: `default.json` lists
            // plugin permissions only and never enumerates `#[tauri::command]`s).
            commands::settings::get_provider_budget,
            commands::acp::get_external_harness_usage,
            commands::settings::save_settings,
            commands::settings::list_models,
            commands::settings::list_tools,
            commands::settings::list_known_providers,
            commands::settings::shell_sandbox_available,
            commands::settings::test_mcp_server,
            commands::settings::auth_mcp_server,
            commands::settings::test_search_provider,
            // The interactive provider login (issue #126). The `generate_handler!`
            // list is `cfg`-blind (the updater comment above says so verbatim) and
            // all four are platform-neutral Rust, so no second list is needed.
            commands::settings::provider_login_oauth,
            commands::settings::provider_login_sso_poll,
            commands::settings::provider_login_sso_choose_team,
            commands::settings::provider_login_paste_token,
            // The direct OIDC PKCE login (issue #127) — the command T8's "log in
            // with OIDC" button calls. Platform-neutral Rust, one entry.
            commands::settings::provider_login_oidc,
            // The desktop-owned Search-provider key (ADR 0121, Task 5): the read that
            // answers its STATE and the write that stores or clears it. Both take
            // `Arc<Db>` alone — one SELECT of the ids that have a row, one upsert — no
            // SessionManager, no sink. They are NOT settings-document commands: the key
            // lives in `search_provider_keys` because `WebSettings` is the crate's type
            // and a new field on it is the crate release this whole route exists to
            // avoid, so the value is QUERIED by the Settings row rather than carried in
            // `get_settings`. The read answers `configured` / `hasEnvOverride` and never
            // the secret, which is why the row is write-only. Consumed by
            // `src/lib/tauri/commands/searchProviders.ts` in this same commit —
            // `scripts/check-commands.sh` refuses either half alone, and `make check`
            // runs neither it nor any other `scripts/*.test.sh`.
            commands::search_providers::get_search_provider_keys,
            commands::search_providers::set_search_provider_key,
            commands::agents::list_agent_definitions_for_space,
            commands::agents::list_agent_definition_reports,
            commands::spaces::list_spaces,
            commands::spaces::delete_space,
            commands::spaces::space_for_path,
            commands::spaces::set_space_trusted,
            commands::spaces::reorder_spaces,
            commands::spaces::ensure_agents_dir,
            // The per-Space Task board (spec §2, ADR 0090). This block states no
            // entry total, on purpose: a prose total here is true for exactly one
            // commit, and this comment spent its life chasing figures it had
            // already rotted out of — and the instrument it used to re-count was
            // itself wrong, because the bracketed `#[tauri::command]` grep also
            // matches doc-comment prose.
            // `docs/agents/test-counts-and-splits.md` states the rule this comment
            // now follows: run the instrument, do not record the number.
            // What the registration list actually guarantees is not a count. There
            // is no capability change here: `default.json` lists plugin permissions
            // only and never enumerates `#[tauri::command]`s (the
            // `get_provider_budget` comment above states the rule), so the webview
            // reaches these commands through this list ALONE — a name missing below
            // compiles clean and is simply unreachable, which is the rot this
            // file's gate exists to refuse (`workflow_run_open` was deleted as dead
            // IPC precisely because its only "consumer" was the TS wrapper that
            // wrapped it). `move_task` and `start_task_session` are the entries
            // that need a second managed type — `Arc<SessionManager>`, managed
            // above for the session commands already — because a `compact` stage's
            // boost is delivered through it and a Task's Session is started through
            // it. Every other entry in this block takes `Arc<Db>` alone, the #179
            // Stage verbs and the Strict-workflow pair included: none of them
            // starts or compacts a Session.
            commands::tasks::get_board,
            commands::tasks::create_task,
            commands::tasks::get_task,
            commands::tasks::edit_task,
            commands::tasks::move_task,
            commands::tasks::reorder_tasks,
            commands::tasks::link_session,
            // issue #179 (spec §4, ADRs 0098 + 0099): the Stage row becomes
            // editable data. Six verbs edit one column, and the flag pair decides
            // whether the graph those columns describe binds a drag or merely
            // describes one. The two workflow entries below extend the same row.
            commands::tasks::create_stage,
            commands::tasks::rename_stage,
            commands::tasks::set_stage_skill,
            commands::tasks::set_stage_next,
            // The two per-Stage workflow fields the graph editor writes: the
            // auto-advance flag and the extra prompt. Both delegate in the shape
            // the six above set — `Arc<Db>` alone, `BoardError` out, the refreshed
            // `StageRow` back — and neither acts on the value here.
            commands::tasks::set_stage_auto,
            commands::tasks::set_stage_prompt_prefix,
            // The third per-Stage workflow field, and the one the Workflows CANVAS
            // writes: the node's hand-arranged position. It rides the same
            // `StageRow`, delegates in the same shape, and refuses one thing above
            // the hop — a half-set coordinate pair (`require_position_pair`).
            // Registered here because it is a Stage verb; the store action that
            // calls it is `useTasks.setStagePosition`, and the surface that calls
            // THAT is the canvas's node drag.
            commands::tasks::set_stage_position,
            commands::tasks::reorder_stages,
            commands::tasks::delete_stage,
            // The Strict-workflow toggle and its read twin. Both write/read the
            // `spaces` table but live here because they gate `move_task` and
            // co-terminate with the eight Stage commands (spec §4 spells the
            // signature in the board's list); the read exists so the editor's
            // Switch can be SEEDED from the flag the gate actually enforces.
            commands::tasks::set_board_strict,
            commands::tasks::get_board_strict,
            // The two per-Space auto-chain guards. Both write/read the `spaces`
            // table and both take `Arc<Db>` alone — no SessionManager, no sink:
            // one UPDATE and one SELECT. They land here rather than in
            // `commands/spaces.rs` for the reason `set_board_strict` two entries
            // above gives for the same choice: which table a command writes is not
            // what groups commands, and these bound the board's auto-advancing
            // columns. Neither acts on a value: the runtime that acts is
            // `src/store/workflowChain.ts` (`advanceWorkflowChainOnSettle`), which
            // reads the bound through `workflow_run_step`'s verdict, and the storage
            // layer owns both the guard and the record it is measured against.
            commands::tasks::get_auto_guards,
            commands::tasks::set_auto_guards,
            // The `workflow_runs` record: the TWO commands the auto-advance
            // runtime counts its chain against. Both take `Arc<Db>` alone and
            // both ride `db_call` — `workflow_runs` is its own table and
            // answers `DbError`, not `BoardError`. They are registered because the
            // runtime is TypeScript: the verbs shipped in the commit before last
            // with no command layer on the theory that an in-process caller would
            // reach them through `Arc<Db>`, and the caller turned out to be on the
            // other side of the wire. A step bound and a USD ceiling on a table no
            // caller can reach are a guard that cannot be enforced. Neither starts
            // or compacts a Session, and the record's own absences stay lenient —
            // a `None` or a silent `Ok(())` — because a bookkeeping failure must
            // never fail a Session. `workflow_run_step` DOES refuse, and only at
            // arguments rather than absences: a `space_path` that is not the card's
            // own, and a `task_id` that names no card. A THIRD entry,
            // `workflow_run_open`, was deleted here as dead IPC: the runtime asks no
            // "is this card mid-chain" question (`workflow_run_step` is the upsert,
            // so opening is what the step does) and the command's only consumer was
            // the TS wrapper that wrapped it — a command paying for its own
            // registration, which is what this block's gate cannot see. The `Db`
            // verb went with it.
            commands::tasks::workflow_run_step,
            commands::tasks::workflow_run_close,
            // The settle fallback's question: "this Session settled — does its card
            // advance, and where to?" The SAME decider the model's `mark_done` runs
            // inside `agent/host_tools/exec/session.rs`, exposed because the
            // instruction that rides a tool result is consumed once by the turn that
            // made it and a model that ignores it leaves nobody to act. Unregistered,
            // the TypeScript fallback throws at runtime while every mocked test stays
            // green — the "looks configured, does nothing" failure this whole feature
            // exists to remove, and the reason `scripts/check-commands.sh` is run by
            // hand on a commit that adds a command (`make check` runs neither it nor
            // any other `scripts/*.test.sh`).
            commands::tasks::workflow_advance_advice,
            commands::workflow_v2::get_workflow_graph,
            commands::workflow_v2::upsert_workflow_edge,
            commands::workflow_v2::update_workflow_edge,
            commands::workflow_v2::delete_workflow_edge,
            commands::workflow_v2::create_workflow_action,
            commands::workflow_v2::update_workflow_action,
            commands::workflow_v2::delete_workflow_action,
            commands::workflow_v2::set_workflow_action_position,
            commands::workflow_v2::update_task_session_stage,
            commands::workflow_v2::step_workflow_loop,
            commands::workflow_v2::record_workflow_loop_failure,
            commands::workflow_v2::release_workflow_loop_pick,
            commands::workflow_v2::workflow_loop_run_for_session,
            commands::workflow_v2::credit_workflow_loop_task_for_session,
            commands::workflow_v2::close_workflow_loop,
            commands::workflow_v2::replace_workflow_graph,
            commands::workflow_files::list_workflow_files,
            commands::workflow_files::save_workflow_file,
            commands::workflow_files::delete_workflow_file,
            // issue #180 D1 (spec §1/§2, ADR 0100): a Task's named markdown
            // artifacts. Both take `Arc<Db>` alone — pure database writes, no
            // Session, no sink. D1 ships these as the HUMAN surface only; the
            // model-facing verbs are D2's step and nothing here advertises one.
            commands::tasks::write_artifact,
            commands::tasks::get_artifact,
            // A4 (spec §3): the ONE command in this block that also takes the
            // `Arc<dyn EventSink>` managed state — the same trait-object type
            // `start_session` takes above (`lib.rs`'s sink comment records why it
            // must be the trait object, not the concrete `TauriSink`). Like
            // `move_task` it takes `Db` AND `SessionManager`: the manager starts
            // the Session through the SAME path plain `start_session` uses, the
            // `Db` records the `task_sessions` link.
            commands::tasks::start_task_session,
            // The card's TAGS (spec: the tags column). A card's tag set, replaced
            // wholesale, and it is a SEPARATE command rather than a fourth `edit_task`
            // parameter for two reasons the file's own header states: a tag set is
            // replaceable as a unit where a title is not (so the clear posture differs —
            // `""` means "no tags", with no KEEP/CLEAR/WRITE three-state for
            // `tauri::ipc::Request` to disambiguate), and `commands/tasks.rs` sits at
            // its 735-code-line size baseline, so growing it needs a ledger diff rather
            // than a commit. Registered HERE because a name missing from this list
            // compiles clean and is simply unreachable — the trap `workflow_run_open`
            // shipped as, above. The `tag_task` host verb is the model's door to the
            // SAME cell (`Db::set_task_tags`); neither door normalises the string.
            commands::task_tags::set_task_tags,
            // The Session→Task badge read (spec D3). Takes `Arc<Db>` alone — no
            // SessionManager, no sink: it is one app-wide SELECT and nothing else.
            commands::tasks::task_numbers,
            commands::task_assistant::task_assistant_start_session,
            commands::task_assistant::task_assistant_resume_session,
            commands::task_assistant::task_assistant_list_sessions,
            // (ADR 0135) The third narrowed session tenant: the Chat Client Mode's
            // own two session commands plus its marker-row list. Same managed
            // `Arc<dyn EventSink>` + `Arc<SessionManager>` pair as the Task
            // Assistant above (`start_chat_session` takes NO path — the tenant owns
            // its cwd), and `chat_list_sessions` takes `Arc<Db>` alone. All three
            // land in THIS commit together with their `src/lib/tauri/commands/
            // chat.ts` wrappers, because `scripts/check-commands.sh` reddens either
            // half alone.
            commands::chat::chat_start_session,
            commands::chat::chat_resume_session,
            commands::chat::chat_list_sessions,
            commands::chat::chat_ensure_scratchpad_session,
            commands::chat::chat_promote_scratchpad_session,
            // The Chat MEMORY PANEL's four commands: see, edit, delete, clear. A
            // new subject file (ADR 0113's split-on-a-subject-boundary rule — the
            // rule that gave `task_tags` its file beside `tasks` above), NOT four
            // more names in `commands/chat.rs`, whose subject is the session
            // lifecycle. Registered HERE in the SAME commit as their
            // `src/lib/tauri/commands/chat_memories.ts` wrappers, because
            // `scripts/check-commands.sh` reddens either half alone — and at this
            // wave only the Rust half has landed, so it reports these four as
            // registered-but-unconsumed on purpose until the panel ships.
            commands::chat_memories::chat_list_memories,
            commands::chat_memories::chat_update_memory,
            commands::chat_memories::chat_delete_memory,
            commands::chat_memories::chat_clear_memories,
            commands::scratchpad::scratchpad_ensure_session,
            commands::scratchpad::scratchpad_clear_session,
            commands::scratchpad::scratchpad_promote_session,
            commands::skills::list_skills,
            commands::skill_remotes::list_skill_remotes,
            commands::skill_remotes::install_skill_remote,
            commands::skill_remotes::update_skill_remote,
            commands::skill_remotes::remove_skill_remote,
            commands::clipboard::read_clipboard_image,
            commands::files::read_file_bytes,
            commands::files::inspect_attached_file,
            commands::files::list_space_listing,
            commands::files::list_completion_entries,
            commands::git::get_git_summary,
            commands::attention::attention_arm,
            commands::attention::attention_disarm,
            commands::attention::play_alert_sound,
            // The lever notification command (card #115, plan D6). ONE entry, and
            // the whole Rust half of the two notification signals: the renderer
            // decides WHEN a Session owes a "question" or a "finished" signal and
            // relays that decision here, and this command holds no policy — it
            // validates lever's two-value vocabulary, checks the Session id's shape,
            // logs the Session id the plan says to log, and hands the send to the
            // seam in `commands::lever`.
            //
            // It takes the managed `Arc<SessionManager>` for the Session id's sake:
            // the read that proves an id names a Session this app HOLDS lives on the
            // manager (the map is private to it), and that file is baselined at 1506
            // code lines, so adding the method there would redden the size ratchet —
            // see `session_id_is_wellformed` in `commands/lever.rs` for what the
            // check does instead and what it leaves open. The state is already
            // managed for the session commands above, so no new `app.manage(...)`
            // line comes with this entry.
            //
            // ⚠ THE SEND **IS** WIRED, and the comment that said otherwise was stale:
            // `lever::notify::install(&lever_notify_credential_dir,
            // &lever_notify_config_dir)` runs in `.setup()` BELOW (search
            // `notify::install`), and it either installs an `impl Notifier` over
            // `LeverClient::post_notification` or logs why it did not. The two
            // refusals a notify can still answer are therefore both about the DEVICE,
            // not about this file: `lever_not_paired` (no credential on disk — the
            // ordinary fresh-install state) and `lever_not_wired` (the slot is empty
            // because startup never ran, or a test cleared it).
            commands::lever::lever_notify,
            // ⚠ THE PAIRING ENTRY POINT, and the reason a stock install can reach ANY
            // lever route: it claims a code the user minted on lever's `/mint`, reads
            // the device's owner from `GET /v1/devices/current` (lever `0c02770`), and
            // writes `lever-device.json` 0600 — REFUSING an ownerless device, because
            // the owner is the AAD's user half and the wrong AAD is permanent.
            //
            // It takes the managed `Arc<LeverCredentialDir>` rather than re-resolving
            // `dirs::data_dir()`, on the rule stated above this block (`lib.rs:190`):
            // the on-disk dirs are resolved ONCE in `setup()` and the command is
            // handed the one `setup()` resolved. `setup()` manages it just above the
            // `notify::install` call; a doubled `archimedes/` component made a paired
            // device answer `NotPaired` and shipped once.
            //
            // ⚠ THE STATE ARGUMENT IS SYNTHETIC AND NOT A WIRE ARGUMENT: Tauri
            // resolves `State<…>` from the registry and the renderer sends only
            // `{baseUrl, code}`. So `src/lib/tauri.test.ts`'s `leverPair` pin
            // (command name + the two camelCase keys) is the other half of this
            // contract, and `scripts/check-commands.sh` counts its literal
            // `invoke("lever_pair")` as this command's consumer.
            commands::lever::lever_pair,
            // ⚠ THE VAULT ENROLMENT COMMAND, and the reason a paired device can turn
            // sync ON: it generates a random 32-byte vault key, seals it under a
            // PBKDF2 key derived from the password the user typed (ADR 0149), and
            // `PUT`s the wrap to `GET /v1/sync/vault`.
            //
            // ⚠ **THE KEY IT SEALED LEAVES THIS COMMAND, and that is a REQUIREMENT
            // rather than an implementation detail.** `new_vault_key()` runs exactly
            // ONCE per install and its output is never re-derived: the sealed row is
            // the only durable copy, no lever route returns a wrapped key, and
            // `vault_unwrap` needs the password whose whole point is that this
            // machine did not keep it. So the command writes the fresh key into the
            // process's session store under `credential.owner_hint` BEFORE returning,
            // and Task 5's reader `commands::lever::take_vault_key` is what hands it
            // to `lever_sync_now` and to the sync loop's corpus cycle. See
            // `commands/lever/enrol.rs`'s header for the whole sentence and ADR 0149
            // for why an enrolment that skipped it deadlocks the enrol-then-enable
            // path on a password prompt it cannot satisfy.
            //
            // ⚠ THE STATE ARGUMENT IS SYNTHETIC AND NOT A WIRE ARGUMENT: Tauri
            // resolves `State<…>` from the registry — the SAME
            // `Arc<LeverCredentialDir>` `lever_pair` takes, managed once above — and
            // the renderer sends only `{password}`. The password reaches the KDF and
            // nothing else: no log line, no error variant, no field of the outcome.
            commands::lever::enrol::lever_enrol,
            commands::lever::unlock::lever_unlock,
            commands::lever::unlock::lever_lock,
            commands::lever::unlock::lever_status,
            // ⚠ THE TRIGGER (Task 5), and the reason a paired device ever syncs at all:
            // `"seed"` pushes the whole corpus and does NOT move the cursor, `"cycle"`
            // drains the park, pushes the dirty set and applies every page that comes
            // back. It is the LAST of the four lever commands and the one that makes the
            // other three mean something.
            //
            // ⚠ **IT REFUSES AN UNENROLLED USER, and the refusal is the reason this
            // command's first check exists.** `GET /v1/sync/vault` answers **200** with
            // `has_vault_key: false` for every user who never wrapped a key, and NEITHER
            // push route is vault-gated — so without the check a device can push a whole
            // corpus having never wrapped one, with no warning that recovery will not
            // work, and lever has no delete verb and no GC. The residue report calls that
            // "the worst UX shape available"; `lever_not_enrolled` is what the panel
            // renders instead.
            //
            // ⚠ **THE UNWRAPPED KEY IS IN THIS PROCESS'S MEMORY AND NOWHERE ELSE**, read
            // through `commands::lever::take_vault_key` — the same store `lever_enrol`
            // writes — so a process restart re-prompts. It is NEVER written to disk, which
            // is the honest cost ADR 0149 buys, and `SyncEngine::new`'s doc says why a key
            // is not a field of any store.
            //
            // ⚠ THE STATE ARGUMENTS ARE SYNTHETIC AND NOT WIRE ARGUMENTS: Tauri resolves
            // `State<…>` from the registry — the SAME `Arc<LeverCredentialDir>` and
            // `Arc<Db>` every other command here takes, managed once above — and the
            // renderer sends only `{mode}`. See `commands/lever/sync.rs` for the body, the
            // driver seam and the four refusals the panel branches on.
            // ⚠ **THE PATH NAMES `sync` AND NOT THE PARENT'S RE-EXPORT, and the reason is
            // the E0433 the enrolment entry above records: `generate_handler!` looks for
            // `__cmd__<name>` / `__tauri_command_name_<name>` IN THE MODULE THE PATH NAMES,
            // and a `pub use` does not carry either. `commands/lever.rs` re-exports the
            // command for CALLERS; this line has to name the declaring module.
            commands::lever::sync::lever_sync_now,
            commands::lever::replace::lever_replace_corpus,
            // The remote-switcher controller commands.
            commands::remote::remote_list_targets,
            commands::remote::remote_get_active_target,
            commands::remote::remote_connect,
            commands::remote::remote_disconnect,
            commands::remote::send_session_to_remote,
            commands::remote_tasks::dispatch_task_to_remote,
            commands::remote_tasks::list_remote_task_sessions,
            // Portable Space identity commands.
            commands::lever::space_links::lever_list_space_links,
            commands::lever::space_links::lever_set_space_sync_key,
            commands::open::external_open,
            commands::window_state::get_window_state,
            commands::window_state::raise_attention_window,
            commands::update::check_update,
            commands::update::install_update,
            commands::update::relaunch_app,
        ])
        .setup(|app| {
            // The on-disk dirs are named `archimedes` (NOT the bundle
            // identifier — Tauri's `config_dir()` / `app_data_dir()`
            // append the identifier, which would give
            // `…/codes.archimedes.desktop`): `~/.config/archimedes` +
            // `~/.local/share/archimedes` (Linux), `~/Library/Application
            // Support/archimedes` (macOS), `%APPDATA%/archimedes` +
            // `%LOCALAPPDATA%/archimedes` (Windows). `dirs` resolves the
            // platform base dirs the same way Tauri does; a `None` base
            // means the platform home is undeterminable — a hard error
            // (the app has nowhere to persist state).
            let config_dir = dirs::config_dir()
                .map(|p| p.join("archimedes"))
                .ok_or("could not resolve the platform config dir")?;
            let app_data_dir = dirs::data_dir()
                .map(|p| p.join("archimedes"))
                .ok_or("could not resolve the platform data dir")?;
            // Cloned BEFORE `config_dir` moves into `setup_dirs_with_factory_refresher`
            // below: the settings sync loop and the lever notifier read the SAME
            // directory, and the resolver runs once so the three cannot disagree about
            // which one it is.
            let lever_config_dir = config_dir.clone();
            // Cloned again for the notifier below, which reads the same document AFTER
            // `sync_loop::install` has taken the first clone by value.
            let lever_notify_config_dir = lever_config_dir.clone();
            // And the CREDENTIAL dir, cloned for the same reason: `app_data_dir` moves
            // into `setup_dirs_with_factory_refresher` above. It is a DIFFERENT
            // directory from the config dir (on Linux `config_dir` is
            // `~/.config/archimedes`) and `install` takes both. `app_data_dir` is
            // ALREADY `dirs::data_dir()/archimedes`, which is exactly the credential
            // dir — no component is added here, because the helper that builds the
            // path appends only the filename and a second `archimedes` would send
            // `install` to a path nothing writes.
            let lever_notify_credential_dir = app_data_dir.clone();
            // The CREDENTIAL DIR as MANAGED STATE, for the commands that write and
            // read `lever-device.json` rather than being handed to it at startup:
            // `lever_pair` takes it as `State<Arc<LeverCredentialDir>>` because
            // pairing CREATES the credential, so it cannot be given to an installer at
            // setup time the way the notifier is. Same value as the clone above — one
            // resolution, no second `dirs::data_dir()` call — and a newtype so the
            // TypeId is unambiguous beside the bare `PathBuf`s this file manages.
            let lever_credential_dir =
                commands::lever::LeverCredentialDir(lever_notify_credential_dir.clone());
            app.manage(std::sync::Arc::new(lever_credential_dir));
            // The production entry: the shared core WITH the credential
            // refresher (`setup_dirs_with_factory` is the test-facing entry
            // and starts NO loop — see the seam's docs).
            setup_dirs_with_factory_refresher(app, config_dir, app_data_dir, None)?;
            window_title::sync_main_window_title(app);

            // THE LEVER PAIRER, and its ONLY construction site. One line, because a
            // pairer needs no dirs and no credential: pairing is what CREATES the
            // credential, the base URL arrives as the user's argument, and the
            // credential dir arrives as the managed state above.
            commands::lever::install_pairer();
            // THE LEVER VAULTER, and its ONLY construction site — the seam
            // `commands::lever::enrol::lever_enrol` reads the vault row through and
            // writes the wrap to. Beside the pairer because the two are the same shape
            // of install and the same reason: a vaulter needs no dirs and no credential
            // either, because `commands/lever/enrol.rs`'s `HttpVaulter` reads the
            // credential from the managed dir at the point of use and never takes a
            // path. An install is IDEMPOTENT and cannot fail: the slot is a
            // `Mutex<Option<…>>` and the second registration overwrites the first, so
            // a re-entrant `setup()` on a mock runtime does not panic.
            commands::lever::install_vaulter();
            // THE OS KEYRING SEAM (Task 3), and its ONLY construction site. The
            // keyring stores the remembered vault key `WK` in the OS credential
            // store so a restart does not ask for the password again. An install
            // is IDEMPOTENT and cannot fail — same slot shape as the vaulter.
            commands::lever::install_keyring();

            #[cfg(target_os = "linux")]
            commands::window_state::install_gtk_bridge(app);

            // The system tray's initial construction site. Initial creation happens
            // in `setup()`; a Linux recovery path later reuses the same guarded
            // builder after a measured watcher absence. The event loop must be
            // running: tray-icon's docs require it, and tauri#11462 reports an
            // icon created asynchronously that "does not react to mouse at all".
            //
            // An `Err` is "no tray", never fatal — `install` logs the reason and
            // the app runs on. A desktop with no StatusNotifier watcher owns no
            // initial tray icon, and that is a normal state, not a startup failure.
            if let Err(reason) = commands::tray::install(app) {
                crate::agent::debuglog::log(&format!(
                    "tray: not installed ({reason}) — the app is unaffected"
                ));
            }

            // The lever settings sync loop (Task 7), and its ONLY construction site.
            // The SAME DISCIPLINE as the tray block above: an `Err` is "no loop",
            // never fatal — the reason is logged and the app runs on. A settings sync
            // that cannot start is a degraded feature, and every other setting still
            // applies, so startup must not fail over it.
            //
            // ⚠ `install` is SYNC and DECLINES rather than spawning blind, following
            // `provider_auth::production_refresher_factory`'s documented decision:
            // `tokio::spawn` PANICS with no reactor current, so the runtime is checked
            // BEFORE the spawn and the check's failure is the `Err` this arm logs. The
            // handle is dropped on purpose — the loop is a daemon with nothing to
            // cancel it, and a stored `JoinHandle` would only invite a `join().await`
            // that never returns.
            // ⚠ THE LIVE `Arc<Db>` IS PASSED RATHER THAN RE-OPENED: `Db::open` runs the
            // full migration set, so a loop that opened its own connection re-ran them
            // against the file the UI is writing on every tick. `state` is the same
            // handle `app.manage(db)` stored above and the retention loop is given.
            let lever_db = app.state::<Arc<Db>>().inner().clone();
            // THE TARGET LAN PRESENCE LOOP (Task 3): setup lives in the remote
            // module so lib.rs stays within its size baseline. Err = "no loop".
            if let Err(r) = lever::remote::install_presence(app) {
                crate::agent::debuglog::log(&format!("lever remote: not started ({r})"));
            }
            // RESTORE THE REMEMBERED VAULT KEY (Task 3) BEFORE THE SYNC LOOP STARTS.
            commands::lever::restore_remembered_key_at_startup(
                &lever_config_dir,
                &lever_notify_credential_dir,
            );
            if let Err(reason) = lever::sync_loop::install_tauri(lever_config_dir, lever_db, app) {
                crate::agent::debuglog::log(&format!(
                    "lever sync: not started ({reason}) — the app is unaffected"
                ));
            }

            // THE LEVER NOTIFIER (card #115's wiring half), and its ONLY construction
            // site. The SAME DISCIPLINE as the two blocks above: an `Err` is "no
            // notifier", never fatal — and `install` does not even return one, because
            // every state it can decline in (integration off, device unpaired, stored
            // base URL not a URL) is a normal or degraded state rather than a failed
            // startup. `install`'s own answer carries the sentence, so the log line is
            // the ONE place the three states stay distinguishable: an empty slot that
            // said nothing would read as "the feature is off" whether the cause was
            // pairing or code, which is what the review found.
            //
            // ⚠ `install` reads ONE small file and parses ONE URL — no runtime, no
            // request, no lock across an await — so startup is not blocked on it, and
            // the credential may legitimately be absent at this instant (a first run
            // is unpaired).
            debuglog::log(
                &notify::install(&lever_notify_credential_dir, &lever_notify_config_dir).log_line(),
            );

            // The login launch (card #106). Reads the marker `LAUNCH_MARKER` was
            // baked into the OS entry with at build time, and hides only when
            // every clause of `should_hide_at_login` holds. A false conjunction
            // returns without either hiding or explicitly showing the window;
            // existing window state is left alone. AFTER the tray block above
            // on purpose: the hide reads the decision-time tray handle.
            //
            // ⚠ `app.handle()`, NOT `app`: the `.setup()` closure binds
            // `&mut App<R>`, and `App<R>` / `AppHandle<R>` have no `Deref` between
            // them. `commands::tray::install(app)` on the line above looks identical
            // and works only because ITS parameter is `&App`.
            commands::autostart_launch::apply_login_launch(app.handle());
            #[cfg(target_os = "linux")]
            commands::tray_watcher::start_after_login(app.handle());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application");
    // The `run` callback form (ADR 0025 — the `RunEvent` hook): on
    // `Exit` (the event loop is exiting — the Tauri 2 name for the
    // `Exited` event; the app is about to terminate), reap the live
    // Workers (the graceful `close` + grace + `kill` — the Workers'
    // stdin EOF → clean exit 0). The `reap_all` is async (the `close`
    // + grace + `kill` select) — the `Exit` callback is NOT in a tokio
    // context (the event loop is Tauri's own), so a fresh
    // current-thread runtime drives it (a short-lived, bounded block —
    // the process is exiting anyway).
    app.run(run_event_callback);
}

/// The `app.run` callback, EXTRACTED from `run` so the `Exit` arm is reachable
/// from a test.
///
/// `App::run` never returns and ends in `std::process::exit`
/// (`tauri-2.12.2/src/app.rs:1364`), so nothing can drive the real `run()` from a
/// test — but `tauri::test::MockRuntime`'s own `run` loop DOES deliver
/// `RunEvent::Exit` (closing the last window breaks its loop and calls the
/// callback with `Exit`, `mock_runtime.rs:1419`). So a test that runs a mock app
/// with THIS function as its callback reaches the exit arm for real, which is
/// what makes the quit-durability claim testable at all rather than asserted in
/// a comment. That is `tests/ipc.rs::the_exit_run_event_flushes_the_buffered_rows`.
///
/// The key-focus arm is the callback `run` used to carry inline, MOVED VERBATIM.
/// The `Exit` arm is that arm plus the two `flush_batched` calls (#155, Task 3) —
/// the only behavioural change, and the one the test above exists to pin.
pub fn run_event_callback<R: tauri::Runtime>(handle: &tauri::AppHandle<R>, event: tauri::RunEvent) {
    // The webview, not the window, must hold key focus or no key event reaches
    // JS. `Ready` does that on every platform; the `Focused(true)` re-assert is
    // withheld on Windows, and that withholding is the fix for "nothing is
    // clickable on Windows" (ADR 0061, superseding ADR 0057's platform matrix).
    // `&event`: RunEvent is owned here and `label` is a String, so a by-value
    // `if let` partially moves `event` and the `Exit` arm below stops compiling
    // (E0382). `..` is required — the variant is `#[non_exhaustive]`.
    //
    // The decision is `key_focus_grab_needed`, NOT a hand-written match here:
    // the platform is passed in as `cfg!(windows)` DATA so the Windows branch
    // is executed by a test on Linux (`tests::windows_never_grabs_key_focus_*`).
    // A `cfg`-gated match here would compile that branch out of the Linux test
    // binary, which is exactly how ADR 0057's Windows claim went unexamined
    // while this repo's CI was green.
    //
    // THREE facts, each of which reads wrong without them:
    //
    // 1. `Ready` is here because tauri's OWN `setup()` — the one that creates
    //    the config window — runs inside the `Ready` arm before this callback,
    //    so the grab cannot precede the window's existence. ⚠ Do NOT also
    //    claim it is ordered after the window-state plugin's reveal: the
    //    plugin's `on_window_ready` goes through `run_on_main_thread`, which
    //    executes inline, so that ordering is a coincidence of the inline
    //    queue and not a guarantee.
    //
    // 2. ⚠ `Focused(true)` DOES arrive on Windows. ADR 0057 recorded the
    //    opposite after reading only `WindowEventWrapper::map_from_tao`, where
    //    the `#[cfg(windows)]` path really does return `Self(None)` for our
    //    shape. It missed the SECOND, Windows-only source: the WebView2
    //    controller's `add_GotFocus` handler synthesises
    //    `SynthesizedWindowEvent::Focused(true)`
    //    (`tauri-runtime-wry-2.11.4/src/lib.rs:5293-5310`), and that dispatches
    //    straight into the `RunEvent::WindowEvent` matched below (`:4237-4252`).
    //    So on Windows this event means WEBVIEW WIDGET focus — the very case
    //    0057 argued was impossible — and re-asserting it moves the DOM caret
    //    off the element the user just clicked. On Linux/macOS the only source
    //    is window activation (`connect_focus_in_event` / `windowDidBecomeKey`),
    //    so the re-assert is safe there and is what fixes minimise/restore.
    //
    // 3. The macOS `Webview::focus()` implementation runs
    //    `self.webview.window().unwrap()` before `makeFirstResponder`
    //    (`wry-0.57.0/src/wkwebview/mod.rs:1057-1064`) — so a webview that
    //    was ever detached from its window turns this arm into a PANIC inside
    //    the event-loop callback. Accepted (tauri's own macOS build attaches
    //    the webview to the window), but it is why this arm is not free.
    let trigger = match &event {
        tauri::RunEvent::Ready => Some(KeyFocusTrigger::Ready),
        tauri::RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::Focused(focused),
            ..
        } => Some(KeyFocusTrigger::WindowFocused(*focused, label)),
        _ => None,
    };
    if let Some(trigger) = trigger {
        if key_focus_grab_needed(cfg!(windows), &trigger) {
            grab_webview_key_focus(handle);
        }
    }
    // THE CLOSE-TO-TRAY GATE. `CloseRequested` is the only window event that can be
    // refused, and `api` is the ONLY handle on that refusal — a `RunEvent` arm has
    // it, and nothing else in this callback does.
    //
    // `&event`, never by value: the `Exit` arm below is `if let tauri::RunEvent::Exit
    // = event`, which MOVES. A by-value arm here would partially move `event` and
    // redden that line with E0382 (ADR 0056:30, ADR 0057:40 — both record it). The
    // nested `if let` inside a match arm is written as a guard rather than a
    // nested `if` because `clippy::collapsible_match` rejects the nesting under CI's
    // `-D warnings`.
    //
    // `commands::tray::handle_close_requested` holds the whole decision, and it is
    // the fail-closed half that matters: the close is refused and the window hidden
    // ONLY when the `closeToTray` setting is on AND a tray is provably there. The
    // setting read goes through `commands::tray::close_to_tray_setting`, which reads
    // `Settings::close_to_tray` from the settings document on every close. That field
    // defaults to `false`, so a default install still quits on Close exactly as it
    // did before this arm existed — the hide path is reachable only for someone who
    // turned the Settings → General switch on.
    if let tauri::RunEvent::WindowEvent {
        label,
        event: tauri::WindowEvent::CloseRequested { api, .. },
        ..
    } = &event
    {
        if commands::tray::handle_close_requested(handle, api, label) {
            // Refused and hidden — the window is still alive and the app is still
            // running. Nothing else here has anything to do.
            return;
        }
    }
    // The macOS Dock door. ADR 0141's Known gaps recorded this as unhandled and left the tray as
    // the ONLY way back once the window is hidden; the product decision is now made and the door
    // is open. `Reopen` is `#[cfg(target_os = "macos")]` at tauri 2.12.2
    // (`tauri-2.12.2/src/app.rs`), so the arm is gated to match — on Windows and Linux the
    // variant does not exist and this code is not compiled.
    //
    // ⚠ `&event`, NEVER by value: the `Exit` arm below is `if let tauri::RunEvent::Exit = event`,
    // which MOVES. A by-value arm here partially moves `event` and reddens that line with E0382
    // (ADR 0056 and ADR 0057 both record it, and the `CloseRequested` arm above cites them).
    #[cfg(target_os = "macos")]
    if let tauri::RunEvent::Reopen {
        has_visible_windows,
        ..
    } = &event
    {
        // ADR 0061's cfg-free seam: the DECISION now lives in
        // `commands::window_state::reopen_action` and is tested on every platform —
        // only the pattern match below stays macOS-gated.
        //
        // Same reveal path the tray's left click uses, so the two doors cannot disagree
        // about what "show the window" means.
        //
        // NOT routed through `commands::tray::restore_window`: that helper is private, and
        // reaching it would mean widening visibility into a module whose source text is
        // pinned by `include_str!("tray.rs")`, plus a THIRD `set_toggle_label` call in a
        // file whose own pin counts exactly two. The accepted consequence is a stale tray
        // label after a Dock reveal — recorded in ADR 0141's Amendment, not "fixed" here.
        //
        // NOT `grab_webview_key_focus`: tauri's macOS `Webview::focus()` runs
        // `self.webview.window().unwrap()` before `makeFirstResponder`, so a webview ever
        // detached from its window makes that a PANIC inside the event-loop callback.
        //
        // THE `_inner` FORM, NOT THE COMMAND: this callback is generic in `R:
        // tauri::Runtime`, so it holds an `AppHandle<R>` and cannot pass one to
        // the CONCRETE `AppHandle<Wry>` the `#[tauri::command]` wrapper takes.
        // `_inner` is generic for exactly this; the command stays concrete
        // because a `#[tauri::command]` CANNOT be generic, and the split leaves
        // the IPC surface unchanged.
        match crate::commands::window_state::reopen_action(*has_visible_windows) {
            crate::commands::window_state::ReopenAction::Reveal => {
                let _ = crate::commands::window_state::raise_attention_window_inner(handle);
            }
            crate::commands::window_state::ReopenAction::Ignore => {}
        }
    }
    if let tauri::RunEvent::Exit = event {
        // (#155, Task 3) THE QUIT FLUSH — the one flush point that makes
        // buffered persistence durable across a quit, because `Drop` cannot:
        // `App::run` never returns and exits through `std::process::exit`,
        // which runs NO destructors, so the last `Arc<BatchingPersistence>`
        // is never dropped and its `Drop` backstop never fires. Flushing here
        // is what stops a quit from discarding the newest rows in the buffer.
        //
        // BEFORE the reap, on purpose: `reap_all` drives the Workers' clean
        // `close`, and a closing Worker emits frames — which the pump hands
        // to `route_event`, which BUFFERs them. So the reap is a producer,
        // not just a consumer, and the flush after it is what catches what it
        // produced. Both are bounded and both are logged on failure; a failed
        // flush at quit loses rows, which is the one outcome this module was
        // built to avoid, so it says so rather than returning silently.
        flush_batched(handle, "exit");
        if let Some(wm) = handle.try_state::<Arc<WorkerManager>>() {
            let wm = wm.inner().clone();
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("the exit reap runtime");
            rt.block_on(wm.reap_all());
        }
        flush_batched(handle, "exit-after-reap");
    }
}

/// Flush the batching decorator through managed state (issue #155, Task 3).
///
/// Managed under the CONCRETE `Arc<BatchingPersistence>` type rather than reached
/// through the `TranscriptPersister`: the flush method is not on
/// `FulcrumPersistence` (adding it there would put batching into the crate's
/// seam, which has no `Db` and no business knowing about one), and the persister
/// holds its `Arc` as `Arc<dyn FulcrumPersistence>` with no way back to the
/// concrete type. Same reason `lib.rs` manages `Arc<dyn EventSink>` and the
/// `Arc<Db>` under their own TypeIds.
///
/// A missing state is a no-op, not an error: `Exit` also fires on a `tauri::test`
/// app that never ran `setup_dirs`, and on a build with no database.
///
/// `pub(crate)` rather than private because the update-relaunch path replays this
/// teardown by hand and must reach the decorator the SAME way (`commands/update.rs`
/// — `std::process::exit` there runs no destructors either, so it needs the same
/// flush; duplicating the downcast there is how the two would drift).
pub(crate) fn flush_batched<R: tauri::Runtime>(handle: &tauri::AppHandle<R>, where_: &str) {
    let Some(batched) = handle.try_state::<Arc<crate::storage::BatchingPersistence>>() else {
        return;
    };
    if let Err(e) = batched.flush() {
        debuglog::log(&format!(
            "batching flush ({where_}) FAILED — buffered rows this interval are lost: {e}"
        ));
    }
}

#[cfg(test)]
mod tests {
    // Task 4 (godfile decomposition): these five moved to
    // `commands::key_focus`. The TESTS stay here in `lib.rs`'s inline
    // `mod tests` (this is the file the seven source-text lints read, and the
    // plan keeps them where the reader is); only the path they import by
    // changes — `super::` is the crate root, which no longer names them.
    use crate::commands::key_focus::{
        focus_probe_trace, key_focus_grab_needed, webview_focus_trace, worker_program_from,
        KeyFocusTrigger,
    };

    // ── The Worker binary path after a `tauri dev` rebuild ─────────────────
    //
    // A card's `Discuss` button starts a Session, and a Session is a spawned
    // Worker (`WorkerHandle::spawn(current_exe())`, ADR 0022 — no in-process
    // fallback). Cargo relinks `target/debug/<bin>` by UNLINKING and re-linking,
    // so once the app is running against the old inode, `current_exe()` returns
    // the old name with the literal suffix `" (deleted)"` appended by the kernel —
    // and `execve` on that string is `ENOENT`. The app keeps running (its image is
    // already mapped), so this surfaced as "only Discuss is broken".
    //
    // These pin the resolution rule. The behaviour itself — spawning a Worker from
    // a deleted inode — is NOT reproducible inside a test binary: a test process
    // cannot replace its own executable while holding it. It was reproduced out of
    // band instead, with a Rust program that sleeps, is rebuilt under itself, and
    // then reports both `current_exe()` (`"/tmp/exeverify/v (deleted)"`,
    // `.exists() == false`, spawn fails) and the `/proc/self/exe` fallback (spawn
    // succeeds). So the tests here are the DECISION table, and the reproduction
    // above is the evidence that the table's branches are the real ones.

    /// A live path is handed through untouched. This is every healthy start —
    /// installed builds, and the AppImage case whose `/tmp/.mount_*` path the env
    /// scrub in `archimedes_codes_harness::hostenv` depends on.
    #[test]
    fn a_live_exe_path_is_returned_unchanged() {
        let this = std::env::current_exe().expect("a test binary has a path");
        assert!(this.exists(), "the test binary is live: {this:?}");
        assert_eq!(worker_program_from(this.clone()), this);
    }

    /// A missing path is NOT handed through. This is the whole bug: the old code
    /// was `WorkerHandle::spawn(exe.as_path())` with no check, so the dead name
    /// went straight to `execve`.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_deleted_exe_path_falls_back_to_the_magic_link() {
        // The literal `/proc/self/exe`, NOT a readlink of it: readlinking is the
        // call that produced the poisoned `" (deleted)"` string in the first
        // place, so a fallback built from `current_exe()`'s value would reproduce
        // the bug rather than escape it.
        let dead = std::path::PathBuf::from("/home/user/proj/target/debug/archimedes (deleted)");
        assert!(
            !dead.exists(),
            "the fixture must be a path that is not there"
        );
        assert_eq!(
            worker_program_from(dead),
            std::path::Path::new("/proc/self/exe"),
        );
    }

    /// The fallback is the literal path and not the fixture's own name with the
    /// suffix trimmed. Trimming `" (deleted)"` looks equivalent and is a trap: it
    /// re-creates a path that exists ONLY if nothing else was written to that name
    /// since, and after a rebuild that name is the NEW binary — so the Worker would
    /// spawn a different build than the one running, silently.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_fallback_never_resembles_a_trimmed_deleted_name() {
        let got = worker_program_from(std::path::PathBuf::from(
            "/home/user/proj/target/debug/archimedes (deleted)",
        ));
        assert_eq!(got.as_os_str(), "/proc/self/exe");
        assert!(
            !got.to_string_lossy().contains("archimedes"),
            "trimming the suffix would hand the spawner the NEW binary at that              name, i.e. a Worker from a different build than this one",
        );
    }

    /// The magic link is real and resolvable, so the fallback is not a hopeful
    /// string. This runs under `cargo test`, where the test binary IS live, which
    /// is exactly why the link resolves.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_magic_link_resolves_from_inside_a_running_process() {
        let link = std::path::Path::new("/proc/self/exe");
        assert!(
            link.exists(),
            "/proc/self/exe must resolve for a running process",
        );
        assert!(
            std::fs::metadata(link).map(|m| m.is_file()).unwrap_or(false),
            "the magic link must describe a file, so `Command::new` on it has an              executable to load",
        );
    }

    // ── The platform gate (`key_focus_grab_needed`) ─────────────────────────
    //
    // The Windows input failure (a user with a real machine: nothing clickable,
    // no typing, the composer visibly gaining and losing focus) is caused by the
    // focus-in arm running ON WINDOWS. ADR 0057's delivery matrix asserts that
    // cannot happen — "Windows routes webview focus through
    // `add_GotFocus`/`add_LostFocus` INSTEAD", i.e. never reaches this arm. It
    // does reach it: that handler sends
    // `SynthesizedWindowEvent::Focused(true)` (`tauri-runtime-wry-2.11.4/src/lib.rs:5293-5310`)
    // and the dispatcher turns it into exactly the `RunEvent::WindowEvent` this
    // arm matches (`:4237-4252`). So on Windows the arm fires on WEBVIEW widget
    // focus, and `Webview::set_focus()` there is `MoveFocus(PROGRAMMATIC)`
    // (`wry-0.57.0/src/webview2/mod.rs:1583-1590`) — it yanks DOM focus away from
    // the element the user just clicked. Hence the flicker and the dead clicks.
    //
    // These pin the matrix so the false premise cannot be re-introduced by a
    // reader who trusts the comment over the crate.

    /// Windows must never grab **from the focus-in arm**. That event means
    /// WEBVIEW WIDGET focus there, and `set_focus()` on Windows is
    /// `MoveFocus(PROGRAMMATIC)`, which re-assigns DOM focus — so answering a
    /// click with it is what made clicks vanish and the caret flicker.
    #[test]
    fn windows_never_grabs_from_the_focus_in_arm() {
        assert!(
            !key_focus_grab_needed(true, &KeyFocusTrigger::WindowFocused(true, "main")),
            "on Windows Focused(true) is a WIDGET focus change — grabbing there \
             steals the caret from whatever was just clicked"
        );
    }

    /// `Ready` stays on Windows. It fires once at launch before any interaction,
    /// so it cannot be part of the click/focus loop, and removing it would alter
    /// a Windows path that has shipped since v0.3.0 uncomplained — on the one
    /// platform this repo has no way to test. Pinned so a later "simplify by
    /// disabling Windows entirely" change has to answer this test.
    #[test]
    fn windows_still_grabs_once_at_ready() {
        assert!(
            key_focus_grab_needed(true, &KeyFocusTrigger::Ready),
            "fresh launch needs the grab on Windows too — it precedes any click"
        );
    }

    /// Linux and macOS keep BOTH triggers: `Ready` for fresh launch, and
    /// `Focused(true)` for minimise/restore and ⌘-tab, which re-map the window
    /// with nothing re-asserting the widget. ADR 0057 got this half right.
    #[test]
    fn linux_and_macos_keep_both_triggers() {
        assert!(
            key_focus_grab_needed(false, &KeyFocusTrigger::Ready),
            "fresh launch: the revealed window holds no key focus"
        );
        assert!(
            key_focus_grab_needed(false, &KeyFocusTrigger::WindowFocused(true, "main")),
            "activation: minimise/restore needs the re-assert too"
        );
    }

    /// A blur is not a focus-in: grabbing on `Focused(false)` would move focus
    /// at the exact moment the user is leaving the window.
    #[test]
    fn a_focus_loss_never_grabs_on_any_platform() {
        for windows in [true, false] {
            assert!(
                !key_focus_grab_needed(windows, &KeyFocusTrigger::WindowFocused(false, "main")),
                "Focused(false) must not grab (windows={windows})"
            );
        }
    }

    /// The `label == "main"` filter is behavioural, not cosmetic: a second window
    /// (a future Settings window, a WebviewWindow per Space) activating must not
    /// yank key focus into the main webview.
    #[test]
    fn only_the_main_window_focus_in_grabs() {
        assert!(
            !key_focus_grab_needed(false, &KeyFocusTrigger::WindowFocused(true, "settings")),
            "another window's focus-in must not grab the MAIN webview's focus"
        );
    }

    /// A window that cannot be FOUND is not a window the user is reading, so
    /// the probe fires (fail open) — and says it never got a window, BY LABEL,
    /// because under GNOME/Wayland `get_webview_window("main")` returning `None`
    /// is a live candidate for "the countdown ran and no notification followed".
    #[test]
    fn a_missing_window_fires_and_says_which_window_was_missing() {
        let (focused, line) = focus_probe_trace(None);
        assert!(!focused, "no window means unfocused, so the alert fires");
        assert!(
            line.starts_with("attention:"),
            "the greppable prefix: {line}"
        );
        assert!(line.contains("main"), "the line names the label: {line}");
        assert!(
            line.contains("no window"),
            "and says the lookup failed: {line}"
        );
    }

    /// `is_focused()` refusing is the OTHER Wayland candidate; the ruling must
    /// name the error, or the log cannot tell it apart from a real `false`.
    #[test]
    fn an_is_focused_error_fires_and_names_the_error() {
        let (focused, line) = focus_probe_trace(Some(Err("focus probe boom".into())));
        assert!(
            !focused,
            "a window that cannot answer is treated as unfocused"
        );
        assert!(
            line.contains("is_focused()"),
            "the line names the call: {line}"
        );
        assert!(line.contains("focus probe boom"), "and its Display: {line}");
    }

    /// The unremarkable case still has to say what it returned: `false` from a
    /// probe that worked reads differently from `false` from a probe that gave up.
    #[test]
    fn the_probe_reports_the_boolean_it_handed_back() {
        let (focused, line) = focus_probe_trace(Some(Ok(true)));
        assert!(focused, "a focused window suppresses the alert");
        assert!(line.contains("is_focused()=true"), "{line}");
        let (focused, line) = focus_probe_trace(Some(Ok(false)));
        assert!(!focused);
        assert!(line.contains("is_focused()=false"), "{line}");
    }

    // The delivery line moved to `attention::delivery::tests` with the delivery
    // itself (`the_success_line_carries_the_id_the_server_gave`,
    // `the_failure_line_names_the_error`, `the_plugin_line_admits_it_knows_nothing`)
    // — the claim it pins is now per-transport, so it lives with the transports.

    // ── The webview KEY-focus seam (`webview_focus_trace`) ──────────────────
    //
    // The same pure-reduction shape as `focus_probe_trace` above, and for the
    // same reason: the mock runtime has no widget, so the only half a headless
    // test can pin is what the attempt SAYS. A second `generate_context!()` in
    // this binary duplicates `embed_plist`'s `_EMBED_INFO_PLIST` and reddens
    // macOS `cargo test` while clippy stays green — so there is deliberately no
    // `App`/`mock_builder` here, and the behaviour itself belongs to the
    // `#[ignore]`d human-read check in `tests/webview_key_focus.rs`.

    /// A window that is not in the map means the grab never happened, and the
    /// line has to say WHICH window it went looking for — `main` is the label
    /// the config declares, so a mismatch there is the whole diagnosis.
    #[test]
    fn a_missing_window_says_which_window_was_missing() {
        let line = webview_focus_trace(None).expect("a failed lookup always has something to say");
        assert!(line.starts_with("focus:"), "the greppable prefix: {line}");
        assert!(line.contains("main"), "the line names the label: {line}");
        assert!(
            line.contains("no window"),
            "and says the lookup failed: {line}"
        );
    }

    /// The widget refusing the grab is a DIFFERENT failure from there being no
    /// widget to ask, so the line names the call and carries its `Display`.
    #[test]
    fn a_refused_focus_names_the_error() {
        let line = webview_focus_trace(Some(Err("focus boom".into())))
            .expect("a refused grab always has something to say");
        assert!(line.starts_with("focus:"), "the greppable prefix: {line}");
        assert!(
            line.contains("set_focus"),
            "the line names the call that refused: {line}"
        );
        assert!(line.contains("focus boom"), "and its Display: {line}");
    }

    /// The success case is NARRATED, and that is the deliberate divergence from
    /// the plan, which had this arm silent. Three reasons, all real: a fix
    /// justified by a measurement has to be readable in the field ("keys dead
    /// and no `focus:` line" cannot tell "the arm never ran" from "it ran and
    /// worked"); `focus_probe_trace` in this very file already narrates its
    /// boring case for exactly that reason ("the boring case, still narrated");
    /// and the deferred manual measurement in `tests/webview_key_focus.rs` is
    /// only self-reading if a success leaves a trace. So NO arm of
    /// `webview_focus_trace` is silent — an absent line always means the arm
    /// never ran.
    #[test]
    fn a_successful_grab_says_so() {
        let line = webview_focus_trace(Some(Ok(())))
            .expect("a successful grab is narrated too — that line is the measurement's evidence");
        assert!(line.starts_with("focus:"), "the greppable prefix: {line}");
        assert!(line.contains("grabbed"), "and says the lever fired: {line}");
    }

    // ── The window-state registration (`tauri_plugin_window_state`) ─────────
    //
    // issue #91: the `fetch_content` render webview is built `visible(false)`,
    // but this plugin's DEFAULT flags are `StateFlags::all()` — `VISIBLE`
    // included — and its `on_window_ready` restore answers a label with no
    // saved state by calling `show()` + `set_focus()`. Every render label
    // carries a fresh uuid, so it NEVER has saved state: the plugin revealed a
    // window the app deliberately hid, and stole focus to do it.
    // `navigation_guard::should_track_label` is the predicate that excludes it,
    // and its own unit test proves the predicate answers correctly — but nothing
    // about whether this registration CONSULTS it. Deleting the `.with_filter`
    // line below leaves every other test in this binary green and reintroduces
    // the bug whole, so the configuration itself has to be pinned at its site of
    // use.
    //
    // The assertion is TEXTUAL because no headless form of it exists: the mock
    // runtime has no widget (see the note above), and a real `App` cannot be
    // built in this binary at all — a second `generate_context!()` duplicates
    // `embed_plist`'s `_EMBED_INFO_PLIST`, a link error on macOS. Reading our
    // own source is the same trade the frontend already makes with `readFileSync`
    // in `src/components/chromeButton.test.ts` and
    // `src/components/settings/primitives.test.tsx`: pin the convention a
    // behavioural test cannot reach.

    /// The window-state plugin must be registered WITH the render-webview
    /// filter. Two conditions, both on the same statement: the qualified
    /// `Builder` token exists, and `with_filter(should_track_label)` follows it
    /// closely.
    #[test]
    fn window_state_plugin_is_registered_with_the_render_webview_filter() {
        // Cargo runs the test binary with cwd at the crate root (`src-tauri/`),
        // so a repo-relative path would miss; anchor on the manifest dir.
        let src = std::fs::read_to_string(format!("{}/src/lib.rs", env!("CARGO_MANIFEST_DIR")))
            .expect("lib.rs readable");

        // Anchor on the FULLY QUALIFIED token. A bare `Builder` is ambiguous
        // here — this file also holds `tauri::plugin::Builder::<Wry>` (the
        // navigation guard), `tauri::Builder` (the app) and
        // `tokio::runtime::Builder` — and matching the wrong one reddens this
        // test while the registration is perfectly fine.
        //
        // `find` takes the FIRST occurrence, which is the registration itself.
        // If someone deletes that registration, the next occurrence is this
        // test's own prose, ~600 bytes before the `assert!` below — outside any
        // sane window — so the test goes RED rather than finding the filter
        // string a few lines away and passing on the strength of its own text.
        let anchor = "tauri_plugin_window_state::Builder";
        let idx = src
            .find(anchor)
            .expect("the window-state plugin is registered by its qualified Builder");

        // A BOUNDED window after the anchor, so the check cannot drift onto an
        // unrelated later `.plugin(...)` call. It is whitespace-blind — the
        // registration is spread over several lines by `rustfmt` and
        // reformatting must not redden this test — but NOT length-blind: adding
        // another method or a comment line inside the registration can push the
        // filter past this window, and that reddens the test BY DESIGN, as a
        // prompt to re-read what this registration now does. Widening `WINDOW`
        // is the correct response to that red, not deleting the assertion.
        const WINDOW: usize = 200;
        let statement = &src[idx..idx + WINDOW.min(src.len() - idx)];
        assert!(
            statement.contains("with_filter(crate::navigation_guard::should_track_label)"),
            "the window-state registration must carry the filter that keeps the \
             `fetch_content` render webview hidden and out of `.window-state.json` \
             (issue #91) — `with_filter(crate::navigation_guard::should_track_label)` \
             is missing from the {} bytes after `{anchor}`",
            statement.len(),
        );
    }

    #[test]
    fn resolved_product_name_returns_non_blank_override_and_ignores_empty() {
        let mut ctx: tauri::Context<tauri::test::MockRuntime> =
            tauri::test::mock_context(tauri::test::noop_assets());
        ctx.config_mut().product_name = Some("ArchimedesDev".into());
        assert_eq!(
            crate::window_title::resolved_product_name(ctx.config()),
            Some("ArchimedesDev")
        );

        ctx.config_mut().product_name = Some("   ".into());
        assert_eq!(
            crate::window_title::resolved_product_name(ctx.config()),
            None
        );

        ctx.config_mut().product_name = None;
        assert_eq!(
            crate::window_title::resolved_product_name(ctx.config()),
            None
        );
    }

    #[test]
    fn sync_main_window_title_tolerates_missing_or_present_main_window() {
        let mut ctx = tauri::test::mock_context(tauri::test::noop_assets());
        ctx.config_mut().product_name = Some("ArchimedesDev".into());
        let app = tauri::test::mock_builder()
            .build(ctx)
            .expect("mock app should build");
        // No "main" window yet — must be a safe no-op.
        crate::window_title::sync_main_window_title(&app);

        let _win = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .title("Archimedes")
            .build()
            .expect("main window should build");
        crate::window_title::sync_main_window_title(&app);
    }

    // ── The macOS Dock door (`RunEvent::Reopen`) ────────────────────────────
    //
    // ADR 0141's Known gaps recorded this arm as unhandled and left the tray as
    // the ONLY way back on macOS once the window was hidden. The gap is closed,
    // and a source pin is the only shape a check of it can take: the variant is
    // macOS-only at tauri 2.12.2 so it cannot be constructed in a Linux or
    // Windows test binary, and a real `App` cannot be built here at all (a
    // second `generate_context!()` duplicates `embed_plist`'s
    // `_EMBED_INFO_PLIST`, a link error on macOS). So the assertions are TEXTUAL,
    // the trade `window_state_plugin_is_registered_with_the_render_webview_filter`
    // above makes — and nothing here is evidence about macOS Dock behaviour.
    //
    // ⚠ EVERY needle is matched against `code`, the PRODUCTION HALF with comments
    //   stripped — never `src` whole: the needles are string literals INSIDE this
    //   function, so a whole-file match is true by the time the assert runs.
    //   That self-referential pin is what ADR 0141 records `restore_to_tray`
    //   having, and a mutation run of THIS test caught it — deleting the arm
    //   kept every assertion green. `code` stops at the `mod tests {`
    //   declaration and drops every `//` line, so it cannot hold this text.
    //
    // ⚠ The test's `#[cfg(target_os = "macos")]` is GONE, and the pin still bites:
    //   the five needles below match SOURCE TEXT, so they pass or fail everywhere.
    //   What the pin does NOT do is observe macOS, and it does not do more than
    //   that: it pins THIS ARM's text and its position between its neighbours, and
    //   NOTHING here sees the seam it dispatches into. The DECISION is pinned by
    //   four ungated tests in `commands/window_state.rs`, which cover the FUNCTION;
    //   the JOIN between them is pinned by nothing on any platform, so
    //   `reopen_action(!*has_visible_windows)` at the call site is green on all
    //   three. Documented, not closed — a needle costs a code line and this file is
    //   at exactly its 795-of-795 baseline. Both gaps are recorded in ADR 0141's
    //   review-round-1 amendment and `docs/features/macos-cfg-known-gaps.md`,
    //   including the BEHAVIOURAL one (does a Dock click actually reveal the
    //   window?), still unobserved on every platform.
    //
    // ⚠ NO needle here claims exhaustiveness, and none may. An `if let` has no
    //   exhaustiveness to check, and the `match` on `ReopenAction` sits INSIDE the
    //   gated block below (`#[cfg(target_os = "macos")] if let … { match … }`), so
    //   off macOS it is stripped and compiled nowhere. The construct that IS
    //   checked everywhere is `window_state.rs`'s exhaustive test match, measured:
    //   a third variant gives E0004 ungated and NO error inside a false `cfg`.
    //   ⚠ ON MACOS the arm's own `match` gives E0004 TOO, and this is the one place
    //   that needs saying: the arm covers the same two variants with no `_` arm, so
    //   a third variant reddens both sites at once (the arm's pattern sits behind a
    //   `&`, so its error names `&ReopenAction::New`), not the test match alone.
    //   That does not make the arm a cross-platform instrument — off macOS it is
    //   still stripped — it only means "the reddened site is this test, not the arm"
    //   is false on the one platform where the arm compiles.

    /// The `Reopen` arm exists, reveals through `raise_attention_window`, binds
    /// `&event` rather than moving `event`, sits between the `CloseRequested`
    /// and `Exit` blocks, and calls neither `grab_webview_key_focus` nor
    /// `set_toggle_label`.
    ///
    /// ⚠ THE NAME IS LOAD-BEARING AND OUTLIVES THIS CHANGE. ADR 0141:756 cites it
    /// verbatim and `docs/decisions/` is append-only, so renaming it orphans a
    /// citation nothing in the repo may repair. It under-describes the test, and
    /// the direction of the under-description matters: the five needles pin THIS
    /// ARM's source text only — no needle reads `reopen_action`, so the cfg-free
    /// seam the arm dispatches into is pinned by nothing here. ADR 0141's
    /// review-round-1 amendment records that, and the name stays a citation
    /// target rather than a description.
    #[test]
    fn run_event_callback_handles_reopen_and_does_not_move_the_exit_arm() {
        // Cargo runs the test binary with cwd at the crate root (`src-tauri/`),
        // so a repo-relative path would miss; anchor on the manifest dir.
        let src = std::fs::read_to_string(format!("{}/src/lib.rs", env!("CARGO_MANIFEST_DIR")))
            .expect("lib.rs readable");

        // THE PRODUCTION HALF, comments stripped. Two steps, each of which is
        // load-bearing (see the banner above and the notes inline). Whitespace is
        // NOT collapsed here: `despace` strips it per comparison, on BOTH sides, so
        // assertion 2 can survive a formatter change without assertion 4 having to
        // depend on how the `CloseRequested` and `Exit` patterns happen to be
        // laid out.
        // `.to_string()` because the chain ends in a `String` for `despace(&code)`.
        let code: String = src
            .lines()
            // (a) Drop whole-line `//` comments. `lib.rs`'s prose mentions every
            //     anchor this test looks for, so an unstripped scan matches
            //     commentary instead of code — and, being the banner of THIS
            //     test, matches the wrong end of the file first.
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
            // (b) Stop at the test module. The needle is the DECLARATION
            //     `mod tests {`, not the bare token: the bare token also occurs
            //     in a doc comment above this function, and splitting on it
            //     cuts the half away from the `CloseRequested` arm.
            .split("mod tests {")
            .next()
            .expect("lib.rs must declare an inline `mod tests {` to split the production half")
            .to_string();

        // 1. THE ARM EXISTS, anchored on the fully qualified variant so a bare
        //    `Reopen` matching some other crate's type cannot satisfy it.
        assert!(
            code.contains("if let tauri::RunEvent::Reopen"),
            "`run_event_callback` must handle `RunEvent::Reopen`, or the macOS \
             Dock icon is dead for a hidden app and the tray is the only way back"
        );

        // 2. IT BINDS BY REFERENCE. This is a COMPILE rule, not style: the
        //    `Exit` arm below is `if let tauri::RunEvent::Exit = event`, which
        //    MOVES, so a by-value arm here partially moves `event` and reddens
        //    that line with E0382.
        //
        //    ⚠ Matched STRUCTURALLY and FORMATTER-INSENSITIVELY, not as one
        //    literal. rustfmt reflows the pattern to `Reopen { has_visible_windows, .. } = &event`
        //    — note the TRAILING COMMA it inserts — so a literal written the way a human
        //    would write it reddens on correct, formatted code. (That is what
        //    happened here on the first run of this test against a formatted
        //    tree.) `despace` reduces BOTH sides to their characters in order,
        //    dropping only whitespace and commas, so what is matched is
        //    `RunEvent::Reopen{has_visible_windows,..}=&event` — a future rustfmt
        //    change or config drift cannot redden a CORRECT arm, which matters
        //    most here precisely because nothing on Linux CI runs this test and
        //    would never notice. Two weaker fixes were measured and rejected:
        //    collapsing whitespace RUNS to a single space leaves rustfmt's
        //    inserted comma significant, and stripping whitespace while keeping
        //    commas leaves the needle reddening the code rustfmt produces TODAY.
        //
        //    ⚠ THE `..` IS NOW PART OF THE MATCH, and that is not slack: E0638
        //    REQUIRES it (the variant is `#[non_exhaustive]`), rustfmt keeps it,
        //    and `despace` drops neither dots nor the whitespace around it. So
        //    the needle reddens on an arm written without it — belt-and-braces,
        //    since a correct arm cannot drop it and a wrong one does not compile.
        //
        //    ⚠ WHAT THE LOOSENING BUYS AND WHAT IT COSTS. It drops whitespace and
        //    commas and NOTHING else: every other character is still matched, in
        //    order. So it still catches the arm being deleted, and it still
        //    catches the arm binding `event` BY VALUE instead of `&event` — the
        //    E0382 regression this assertion exists for — because `}=&event`
        //    carries the `&` that `}=event` does not, and dropping whitespace and
        //    commas cannot conjure one. What it gives up is exactness of
        //    rendering, the one thing worth giving up.
        //    ⚠ BORROWED ON BOTH SIDES (`String` is not a `Pattern` — E0277), and
        //    the needle now carries the `..` E0638 forces into the pattern.
        assert!(
            despace(&code).contains(&despace("RunEvent::Reopen{has_visible_windows,..}=&event")),
            "the `Reopen` arm must bind `&event`, never `event`: a by-value bind \
             partially moves the value and breaks the `Exit` arm with E0382. \
             Whitespace is stripped on BOTH sides, so rustfmt's line breaks and \
             the comma it inserts are not part of the match; every other \
             character is, in order."
        );

        // 3. IT REVEALS THROUGH THE SAME PATH THE TRAY'S LEFT CLICK USES, so the
        //    two doors cannot disagree about what "show the window" means. The
        //    qualified path is asserted rather than the bare name, because a
        //    private `commands::tray` helper of the same intent would satisfy a
        //    bare-name check, and widening that helper's visibility is exactly
        //    what this change must not do.
        assert!(
            code.contains("crate::commands::window_state::raise_attention_window"),
            "the `Reopen` arm must reveal through \
             `crate::commands::window_state::raise_attention_window`, the same \
             path the tray's left click uses"
        );

        // 4. THE PLACEMENT: after the `CloseRequested` block and before the
        //    `Exit` block.
        let close_requested = code
            .find("CloseRequested")
            .expect("the `CloseRequested` arm must exist");
        let reopen = code
            .find("if let tauri::RunEvent::Reopen")
            .expect("the `Reopen` arm must exist");
        let exit_at = code
            .find("if let tauri::RunEvent::Exit = event")
            .expect("the `Exit` arm must still move `event` by value");
        assert!(
            close_requested < reopen && reopen < exit_at,
            "the `Reopen` arm belongs after the `CloseRequested` block and before \
             the `Exit` block; got close at {close_requested}, reopen at {reopen}, \
             exit at {exit_at}"
        );

        // 5. THE ARM CALLS NEITHER FORBIDDEN HELPER, scoped to the arm's own
        //    slice — the slice asserted in 4, so the bounds are the ones just
        //    proven. The scoping is not a convenience: `lib.rs` calls
        //    `grab_webview_key_focus(handle)` already, in the key-focus trigger
        //    arm that predates this change, so a file-wide ban on that call
        //    reddens on correct code.
        //
        //    WHY neither is wanted HERE. The grab is a panic path on macOS —
        //    tauri's `Webview::focus()` runs `self.webview.window().unwrap()`
        //    before `makeFirstResponder`, so a webview ever detached from its
        //    window makes it a PANIC inside the event-loop callback. The relabel
        //    is the tray's two-call pin: routing this arm through
        //    `commands::tray::restore_window` would add a THIRD `set_toggle_label`
        //    call and redden
        //    `every_path_that_moves_the_window_moves_the_label_with_it`. The
        //    ACCEPTED consequence is a stale tray label after a Dock reveal.
        let reopen_block = &code[reopen..exit_at];
        assert!(
            !reopen_block.contains("grab_webview_key_focus"),
            "the `Reopen` arm must not grab key focus: the macOS `Webview::focus()` \
             unwrap makes it a panic path inside the event-loop callback"
        );
        assert!(
            !reopen_block.contains("set_toggle_label"),
            "the `Reopen` arm must not relabel the tray menu: the tray's own pin \
             counts exactly two `set_toggle_label` calls in `commands/tray.rs`, \
             and a third would redden it"
        );
    }

    /// Reduce both sides of a comparison to their characters in order, dropping
    /// only the two things rustfmt decides: whitespace and the commas it inserts
    /// into a pattern. Everything else — the braces, the field name, the `&`, the
    /// order — is still matched exactly, so it cannot hide a missing `&` or a
    /// missing arm.
    ///
    /// ⚠ This used to carry `#[cfg(target_os = "macos")]` alongside its only
    /// caller's, because an ungated definition with a macOS-only caller is
    /// `dead_code` — one warning under a gate that requires zero. Both cfgs are
    /// lifted together now: the caller runs on every platform, so there is a
    /// caller on every platform and no `dead_code` can fire. If that test is ever
    /// re-gated, THIS must be re-gated with it — both or neither.
    fn despace(s: &str) -> String {
        s.chars()
            .filter(|c| !c.is_whitespace() && *c != ',')
            .collect()
    }
}
