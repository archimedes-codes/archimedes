//! The `productName`-driven window-title seam, moved out of `lib.rs`.
//!
//! `resolved_product_name` reads the tauri config's `productName` override and
//! `sync_main_window_title` pushes it onto the `"main"` webview window so a
//! `--config` overlay (e.g. `make dev` setting `"productName": "ArchimedesDev"`)
//! updates the native window title without duplicating the `app.windows` array
//! in the overlay (RFC 7396 merge replaces arrays wholesale). Both were lib.rs
//! production functions with their tests in lib.rs's inline `mod tests`; they
//! moved here as a cohesive subject so `lib.rs` stays within its size baseline.

use tauri::Manager;

/// The `productName` override, trimmed, with blank and absent values folded to
/// `None`. A `--config` overlay's `"productName"` is the only supported way to
/// rename the window title at runtime.
pub(crate) fn resolved_product_name(config: &tauri::Config) -> Option<&str> {
    config
        .product_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Syncs the `"main"` window title from `productName`. A missing `"main"`
/// window (or a blank `productName`) is a safe no-op.
pub(crate) fn sync_main_window_title<R: tauri::Runtime>(app: &tauri::App<R>) {
    if let Some(name) = resolved_product_name(app.config()) {
        if let Some(main_win) = app.get_webview_window("main") {
            let _ = main_win.set_title(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolved_product_name_returns_non_blank_override_and_ignores_empty() {
        let mut ctx: tauri::Context<tauri::test::MockRuntime> =
            tauri::test::mock_context(tauri::test::noop_assets());
        ctx.config_mut().product_name = Some("ArchimedesDev".into());
        assert_eq!(resolved_product_name(ctx.config()), Some("ArchimedesDev"));

        ctx.config_mut().product_name = Some("   ".into());
        assert_eq!(resolved_product_name(ctx.config()), None);

        ctx.config_mut().product_name = None;
        assert_eq!(resolved_product_name(ctx.config()), None);
    }

    #[test]
    fn sync_main_window_title_tolerates_missing_or_present_main_window() {
        let mut ctx = tauri::test::mock_context(tauri::test::noop_assets());
        ctx.config_mut().product_name = Some("ArchimedesDev".into());
        let app = tauri::test::mock_builder()
            .build(ctx)
            .expect("mock app should build");
        // No "main" window yet — must be a safe no-op.
        sync_main_window_title(&app);

        let _win = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .title("Archimedes")
            .build()
            .expect("main window should build");
        sync_main_window_title(&app);
    }
}
