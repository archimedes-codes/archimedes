//! Headless Mail IPC command-surface integration tests via `tauri::test::MockRuntime`.
//!
//! Linux-gated with `#![cfg(target_os = "linux")]` for the same upstream
//! `MockRuntime` macOS SIGSEGV reason documented in `tests/ipc.rs`; platform-neutral
//! coverage of every command's `_inner` function runs unconditionally on all OSes
//! inside `commands::mail::{accounts,messages}::tests`.

#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{get_ipc_response, mock_builder, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::Manager;
use tempfile::TempDir;

use archimedes_lib::mail::types::{MailAccount, MailSettings, Mailbox, OutboxEntry};
use archimedes_lib::mail::MailService;
use archimedes_lib::{run_event_callback, setup_dirs_with_factory};

struct TestMailApp {
    handle: tauri::AppHandle<tauri::test::MockRuntime>,
    webview: tauri::WebviewWindow<tauri::test::MockRuntime>,
    thread: Option<std::thread::JoinHandle<()>>,
    _dir: TempDir,
}

impl Drop for TestMailApp {
    fn drop(&mut self) {
        let _ = self.webview.close();
        if let Some(th) = self.thread.take() {
            let _ = th.join();
        }
    }
}

fn build_mail_app(use_production_exit: bool) -> TestMailApp {
    let dir = TempDir::new().expect("tempdir for mail ipc test");
    let config_dir = dir.path().to_path_buf();
    let app_data_dir = dir.path().to_path_buf();

    let app = mock_builder()
        .invoke_handler(tauri::generate_handler![
            archimedes_lib::commands::mail::accounts::mail_list_accounts,
            archimedes_lib::commands::mail::accounts::mail_list_identities,
            archimedes_lib::commands::mail::accounts::mail_connect_fastmail_oauth,
            archimedes_lib::commands::mail::accounts::mail_connect_api_token,
            archimedes_lib::commands::mail::accounts::mail_disconnect_account,
            archimedes_lib::commands::mail::accounts::mail_sync_now,
            archimedes_lib::commands::mail::accounts::mail_get_settings,
            archimedes_lib::commands::mail::accounts::mail_save_settings,
            archimedes_lib::commands::mail::messages::mail_list_mailboxes,
            archimedes_lib::commands::mail::messages::mail_list_threads,
            archimedes_lib::commands::mail::messages::mail_get_thread,
            archimedes_lib::commands::mail::messages::mail_search,
            archimedes_lib::commands::mail::messages::mail_mutate_messages,
            archimedes_lib::commands::mail::messages::mail_save_draft,
            archimedes_lib::commands::mail::messages::mail_queue_send,
            archimedes_lib::commands::mail::messages::mail_cancel_send,
            archimedes_lib::commands::mail::messages::mail_list_outbox,
            archimedes_lib::commands::mail::messages::mail_download_attachment,
        ])
        .setup(move |app| {
            setup_dirs_with_factory(app, config_dir.clone(), app_data_dir.clone(), None)
        })
        .build(tauri::generate_context!())
        .expect("mail mock app should build");

    let handle = app.handle().clone();
    let thread = std::thread::spawn(move || {
        if use_production_exit {
            app.run(run_event_callback);
        } else {
            app.run(|_h, _e| {});
        }
    });

    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while std::time::Instant::now() < deadline {
        if handle.try_state::<Arc<MailService>>().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        handle.try_state::<Arc<MailService>>().is_some(),
        "MailService must be managed state after setup_dirs_with_factory"
    );

    let webview = handle
        .get_webview_window("main")
        .expect("main webview window exists");

    TestMailApp {
        handle,
        webview,
        thread: Some(thread),
        _dir: dir,
    }
}

async fn invoke_raw(
    webview: &tauri::WebviewWindow<tauri::test::MockRuntime>,
    cmd: &str,
    body: Value,
) -> Result<Value, Value> {
    let webview = webview.clone();
    let cmd = cmd.to_string();
    tokio::task::spawn_blocking(move || {
        get_ipc_response(
            &webview,
            InvokeRequest {
                cmd,
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: InvokeBody::Json(body),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
    })
    .await
    .expect("invoke task")
    .map(|b| b.deserialize::<Value>().expect("JSON response"))
}

async fn invoke_ok(
    webview: &tauri::WebviewWindow<tauri::test::MockRuntime>,
    cmd: &str,
    body: Value,
) -> Value {
    invoke_raw(webview, cmd, body)
        .await
        .unwrap_or_else(|e| panic!("command `{cmd}` failed: {e}"))
}

#[tokio::test]
async fn mail_ipc_settings_accounts_and_error_envelope_roundtrip() {
    let app = build_mail_app(false);

    let accounts: Vec<MailAccount> =
        serde_json::from_value(invoke_ok(&app.webview, "mail_list_accounts", json!({})).await)
            .expect("accounts deserialize");
    assert!(accounts.is_empty());

    let defaults: MailSettings =
        serde_json::from_value(invoke_ok(&app.webview, "mail_get_settings", json!({})).await)
            .expect("settings deserialize");
    assert_eq!(defaults, MailSettings::default());

    let updated = MailSettings {
        undo_send_secs: 12,
        ..defaults
    };
    invoke_ok(
        &app.webview,
        "mail_save_settings",
        json!({ "settings": updated }),
    )
    .await;

    let reloaded: MailSettings =
        serde_json::from_value(invoke_ok(&app.webview, "mail_get_settings", json!({})).await)
            .expect("reloaded settings deserialize");
    assert_eq!(reloaded.undo_send_secs, 12);

    let mailboxes: Vec<Mailbox> = serde_json::from_value(
        invoke_ok(
            &app.webview,
            "mail_list_mailboxes",
            json!({ "accountId": "missing" }),
        )
        .await,
    )
    .expect("mailboxes deserialize");
    assert!(mailboxes.is_empty());

    let outbox: Vec<OutboxEntry> = serde_json::from_value(
        invoke_ok(
            &app.webview,
            "mail_list_outbox",
            json!({ "accountId": null }),
        )
        .await,
    )
    .expect("outbox deserialize");
    assert!(outbox.is_empty());

    let err = invoke_raw(
        &app.webview,
        "mail_connect_api_token",
        json!({ "token": "   ", "sessionUrl": null }),
    )
    .await
    .expect_err("blank token must fail");
    assert_eq!(err["kind"], "invalid_input");
    assert!(
        err["message"].as_str().is_some_and(|m| !m.is_empty()),
        "ADR 0063 error message must be non-empty"
    );
}

#[test]
fn exit_run_event_and_relaunch_teardown_shutdown_mail_service() {
    let mut app = build_mail_app(true);
    let service = app.handle.state::<Arc<MailService>>().inner().clone();

    // Relaunch teardown helper calls shutdown_mail + WorkerManager::reap_all synchronously
    // (matching `tests/ipc.rs::the_relaunch_teardown_flushes_the_buffered_rows`).
    archimedes_lib::commands::update::drain_batch_and_reap_workers(&app.handle);
    // Closing window triggers RunEvent::Exit -> run_event_callback -> shutdown_mail.
    let _ = app.webview.close();
    if let Some(th) = app.thread.take() {
        th.join().expect("mock run thread joins cleanly");
    }

    // Verify shutdown is idempotent on a fresh runtime after both teardown hooks ran.
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("current-thread runtime")
        .block_on(service.shutdown());
}
