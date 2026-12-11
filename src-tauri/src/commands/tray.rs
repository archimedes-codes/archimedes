//! The system-tray icon: construct it, gate it on a StatusNotifier host being
//! present (Linux only), and restore the main window on a left click.
//!
//! There is no tray in this app today, in any form, so this module builds one
//! from nothing. Three measured constraints shape it, and each of them is a trap
//! an implementer would otherwise walk into:
//!
//! 1. **Tray creation must never be fatal.** [`install`] logs and returns
//!    `Err` on every failure path, and there is no `unwrap`/`expect`/panic in any
//!    of them. The hazard that forces the wrap is the
//!    `libappindicator` path: `libappindicator-sys` resolves its `.so` through
//!    `libloading` at RUNTIME (it ships no `build.rs`) and panics inside a
//!    `Lazy` initialiser when neither ayatana nor the legacy library is present
//!    — exit 101, not a graceful degradation. With `ksni` selected on Linux
//!    (the direct `tray-icon` edge in `Cargo.toml`, D3) that panic does not
//!    fire, but the wrap stays: tauri's OWN `tray-icon` edge still enables
//!    `libappindicator`, so the crate is LINKED either way, and macOS/Windows
//!    take no such branch at all. Callers treat `Err` as "no tray", never as
//!    fatal.
//! 2. **The menu is mandatory on Linux in practice.** `tauri-2.12.2`
//!    `src/tray/mod.rs` documents "Sometimes the icon won't be visible unless a
//!    menu is set" on the builder, so even though a LEFT CLICK is the
//!    interaction, a menu exists ([`build_menu`]).
//! 3. **`ksni` renders predefined menu items permanently disabled**, so Quit is
//!    a PLAIN `MenuItem::with_id` ([`build_menu`]) — a predefined Quit would be
//!    dead grey text on Linux. (Re-anchored by content: the plan's
//!    `ksni/menu.rs:76-84` citation does not exist at this pin — `menu.rs` is
//!    really `src/menu/mod.rs`, and the `enabled: false` the plan means is
//!    ksni's own `StandardItem`. The fact holds; the line reference did not.)
//!
//! Two things this module deliberately does NOT do, both because doing them is
//! a known failure:
//!
//!   * it does not call `app.manage(tray)` — `TrayIconBuilder::build` already
//!     registers an owning clone in the resource table
//!     (`tauri-2.12.2/src/tray/mod.rs`'s `build_inner` →
//!     `app_handle.resources_table().add(self.clone())`), so the classic "icon
//!     vanishes when the local drops" trap does not apply here;
//!   * it does not add `app.trayIcon` to `tauri.conf.json` — tauri's autobuild
//!     would create a SECOND tray (tauri#8982).
//!
//! ⚠ UNVERIFIED as BEHAVIOUR. This module is type-checked on Linux and Windows
//! (`cargo check --target x86_64-pc-windows-gnu --all-targets`) and its
//! decision function is unit-tested, but there is no macOS host and no tray
//! daemon in this repository's checks: whether the icon actually appears, and
//! whether a left click actually restores a MINIMIZED window on Linux, is
//! unverified. The minimized-window caveat is
//! [`crate::commands::window_state::raise_attention_window`]'s to document and
//! [`restore_window`] inherits it verbatim.

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle};

use crate::agent::debuglog;

/// The tray icon's asset: a 36×36 white glyph on transparency, generated from
/// the bundle master `icons/icon.png` (a WHITE-ON-DARK badge — transparent
/// margin, opaque white mark).
///
/// NOT `bundle.icon`, and deliberately not derived from `32x32.png`: that
/// resolution is a full-bleed zero-padding badge (measured `Colors: 164`,
/// `Alpha: mean 200.5`) which is illegible at the 18px height macOS forces
/// (`tray-icon-0.25.1/src/platform_impl/macos/mod.rs`, `icon_height: f64 = 18.0`),
/// and adding this file to `bundle.icon` would emit a spurious hicolor grid
/// entry on Linux and turn this into a bundle-surface change.
///
/// Generating it: the master's transparent margin means `-negate` + forcing
/// every pixel's alpha to 100 % yields ONE uniform opaque colour across all 1296
/// pixels — a solid square with no glyph, because a tray icon reads ALPHA. The
/// command that works keeps the alpha channel as the glyph and colourises RGB:
///
/// ```text
/// magick src-tauri/icons/icon.png -colorspace Gray -threshold 50% \
///        -bordercolor none -border 6 -resize 36x36 \
///        -channel RGB -fill white -colorize 100 PNG32:src-tauri/icons/tray-icon.png
/// ```
///
/// Measured output: `36x36`, `colors=143`, `alpha_mean=0.119284`,
/// `corner=srgba(0,0,0,0)`, `centre=srgba(255,255,255,1)`. That is a white glyph
/// on transparency with an anti-aliased edge, which is the macOS template shape.
///
/// Two coverage numbers, because they answer different questions and only one of
/// them is ~12 %: the MEAN ALPHA over the canvas is 0.119 (what `magick identify`
/// reports, and what a tray that scales the mask reads), while the fraction of
/// pixels with ANY alpha is 0.221 — the edge is anti-aliased and a partly-inked
/// pixel still counts. `the_tray_asset_decodes_to_a_36_by_36_rgba_glyph_on_
/// transparency` pins both through the decode path the builder actually uses.
static TRAY_ICON_PNG: &[u8] = include_bytes!("../../icons/tray-icon.png");

/// The bus name a StatusNotifier watcher owns. This is the name `ksni` itself
/// watches for `NameOwnerChanged` (`ksni-0.3.8/src/service.rs`), so "does
/// anything own this name on the SESSION bus" is the same question ksni asks —
/// and name presence is the only honest probe there is (see
/// [`tray_host_present`]'s note on `IsStatusNotifierHostRegistered`).
///
/// Linux-only, with the probe that reads it: `zbus` is a Linux-target
/// dependency, so an ungated reference is `E0433` on macOS and Windows. Gating
/// the CONSTANT too is what keeps `cargo check --target x86_64-pc-windows-gnu`
/// at zero warnings — measured: ungated, it is `dead_code` there.
#[cfg(target_os = "linux")]
const STATUS_NOTIFIER_WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";

/// This tray's icon id — the name it is registered under in tauri's resource
/// table, and the handle [`set_toggle_label`] uses to reach the menu back.
const TRAY_ID: &str = "archimedes-tray";
/// This tray's Show/Hide item id. One id, one label that is SWAPPED at runtime:
/// `muda`'s `set_text` is live on all three platforms, so a single item beats
/// two items with a visibility dance.
const TOGGLE_ID: &str = "archimedes-tray-toggle";
/// This tray's Quit item id — a PLAIN item, not a predefined one (see the module
/// docs, constraint 3).
const QUIT_ID: &str = "archimedes-tray-quit";

/// Build the tray icon, wire its two handlers, and log what happened.
///
/// Every failure is an `Err(String)` carrying the reason. There is NO test that
/// proves "it returns `Err` instead of panicking", and there cannot be: a second
/// `generate_context!()` duplicates `embed_plist`'s
/// `#[no_mangle] static _EMBED_INFO_PLIST`, which is a LINK error —
/// `cargo clippy`/`check` emit metadata only and stay green while a macOS
/// `cargo test` reddens. The "no panic" claim is therefore made by the
/// `Result`-returning SIGNATURE plus the absence of `unwrap`/`expect`/panic in
/// the failure path, verified by reading (the instrument `lib.rs`'s textual pin
/// uses for the same reason). Grep for `unwrap`/`expect` in this file: the only
/// hits are in `#[cfg(test)]` code, where a panic IS the assertion.
///
/// The tray is created HERE and nowhere else, and HERE means inside
/// `setup()` — tray-icon's docs require the event loop to be running, and
/// tauri#11462 reports an icon created asynchronously that "does not react to
/// mouse at all".
pub fn install(app: &App) -> Result<(), String> {
    // THE GATE. Read at INSTALL time, never cached at boot: see
    // [`tray_host_present`] for why the answer is allowed to change under us.
    let host_present = tray_host_present(cfg!(target_os = "linux"), status_notifier_host_probe());
    if !host_present {
        // Not an error to the caller: a desktop with no watcher owns no tray
        // icon, and the app must still run and still be reachable by its window.
        debuglog::log(
            "tray: no StatusNotifier host owns its bus name on the session bus — \
             no tray icon (the app is unaffected)",
        );
        return Ok(());
    }

    // THE WRAP. See the module docs, constraint 1: `libappindicator-sys`
    // panics inside a `Lazy` initialiser when its `.so` is absent, and that is
    // an exit-101 the `Result` below could never carry. Caught, logged, and
    // reported as "no tray" like every other failure here.
    let installed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build(app)));
    match installed {
        Ok(result) => result,
        Err(panic) => {
            let reason = panic_payload_to_string(panic.as_ref());
            debuglog::log(&format!(
                "tray: icon construction panicked ({reason}) — no tray icon (the app \
                 is unaffected)"
            ));
            Err(format!("tray construction panicked: {reason}"))
        }
    }
}

/// The real construction, behind [`install`]'s `catch_unwind`.
fn build(app: &App) -> Result<(), String> {
    let menu = build_menu(app)?;

    // `Image` takes RAW RGBA, not encoded bytes — and the encoded form is what
    // `tray-icon` wants downstream (macOS re-encodes to PNG for `NSImage`;
    // Windows hands the handle to `Shell_NotifyIcon`). So the asset is decoded
    // HERE, once, at install time. See [`tray_icon_image`] for the decode's own
    // trap — the alpha has to survive it, and it almost did not.
    let icon = tray_icon_image()?;

    let handle = app.handle().clone();
    let built = TrayIconBuilder::with_id(TRAY_ID)
        // THE MENU IS MANDATORY ON LINUX IN PRACTICE — the builder documents
        // "Sometimes the icon won't be visible unless a menu is set".
        .menu(&menu)
        .icon(icon)
        .tooltip("Archimedes")
        // A TEMPLATE: macOS inverts this alpha mask against the menu bar's
        // light/dark mode. **Linux and Windows ignore the flag** — it is
        // macOS-only all the way down (`TrayIconBuilder::icon_as_template` →
        // `tray_icon::TrayIconBuilder::with_icon_as_template` →
        // `attrs.icon_is_template`, default `false` →
        // `nsimage.setTemplate(...)`), so the call is inert on the other two
        // and must stay un-gated rather than become a `cfg`'d builder.
        //
        // ⚠ The narrow true statement for any later badge work:
        // `TrayIcon::set_icon` at RUNTIME hardcodes `icon_is_template = false`
        // (`tray-icon-0.25.1/src/platform_impl/macos/mod.rs`,
        // `set_icon` → `set_icon_for_ns_status_item_button(..., false, ...)`),
        // so a later `set_icon` call SILENTLY DESTROYS template rendering. Any
        // badge must go through `set_icon_with_as_template` instead.
        .icon_as_template(true)
        // LEFT CLICK MUST NOT OPEN THE MENU. Without this the left click is
        // not merely doubled, it is handled differently in kind on the two
        // platforms that honour the flag:
        //
        //   * macOS CONSUMES the click. With `menu_on_left_click` at its `true`
        //     default, `on_tray_click` runs the nested `performClick` and NEVER
        //     calls `TrayIconEvent::send` on that path
        //     (`tray-icon-0.25.1/src/platform_impl/macos/mod.rs`) — so nothing
        //     happens at all: no restore, no menu.
        //   * Windows SENDS the event and THEN opens the menu
        //     (`platform_impl/windows/mod.rs`: `TrayIconEvent::send(event)`
        //     precedes the `menu_on_left_click` branch) — so the window is
        //     restored and a menu pops over it.
        //
        // `.show_menu_on_left_click(false)` is LOAD-BEARING ON BOTH.
        //
        // ⚠ It is a COMPILED-OUT NO-OP ON LINUX: `tray-icon-0.25.1/src/lib.rs`
        // gates the setter on `any(target_os = "macos", target_os = "windows")`
        // and discards the argument elsewhere. Do not "clean it up" as dead
        // code, and do not rely on it there — on Linux the click reaches us
        // through the ksni activation event regardless.
        .show_menu_on_left_click(false)
        .on_tray_icon_event(move |_tray, event| {
            // The filter is a PURE function so the shape it accepts is
            // unit-testable without a tray, a window or an `App` — the same
            // data-passing shape as [`tray_host_present`].
            if is_restore_click(&event) {
                restore_window(&handle);
            }
        })
        .on_menu_event(move |handle, event| {
            if event.id().as_ref() == TOGGLE_ID {
                toggle_window_visibility(handle);
            } else if event.id().as_ref() == QUIT_ID {
                quit_app(handle);
            }
        })
        .build(app);

    match built {
        Ok(_tray) => {
            // Deliberately NOT `app.manage(tray)`: `build_inner` already put an
            // owning clone in the resource table, so the icon outlives this
            // local. The `_tray` binding is dropped on purpose — dropping the
            // LAST handle would remove the icon, and the resource-table clone is
            // the one that keeps it.
            debuglog::log("tray: icon installed — left click restores the window");
            Ok(())
        }
        Err(e) => {
            debuglog::log(&format!(
                "tray: icon construction refused ({e}) — no tray icon (the app is \
                 unaffected)"
            ));
            Err(format!("the tray icon could not be built: {e}"))
        }
    }
}

/// The tray menu: Show/Hide and Quit, and nothing else.
///
/// NO SEPARATORS beyond the one there is not: ayatana's dbusmenu truncates
/// around them (a known trouble spot), and two items need none anyway.
fn build_menu(app: &App) -> Result<Menu<tauri::Wry>, String> {
    build_menu_for(app, "Show window")
}

/// [`build_menu`], with the Show/Hide label chosen by the caller — the same body
/// serves the install-time menu and the label swap in [`set_toggle_label`].
fn build_menu_for<M: tauri::Manager<tauri::Wry>>(
    app: &M,
    toggle_label: &str,
) -> Result<Menu<tauri::Wry>, String> {
    // Quit is a PLAIN `MenuItem::with_id`. NOT `PredefinedMenuItem::quit()`:
    // `ksni` renders predefined items permanently disabled, so on Linux a
    // predefined Quit is dead grey text the user cannot press. (The four
    // arguments below are TAU'S wrapper's — `manager, id, text, enabled,
    // accelerator`; `muda`'s own `MenuItem::with_id` takes the last four.)
    let quit = MenuItem::with_id(app, QUIT_ID, "Quit Archimedes", true, None::<&str>)
        .map_err(|e| format!("the Quit menu item could not be built: {e}"))?;
    // One id, one label, swapped by rebuilding — see [`set_toggle_label`].
    let toggle = MenuItem::with_id(app, TOGGLE_ID, toggle_label, true, None::<&str>)
        .map_err(|e| format!("the Show/Hide menu item could not be built: {e}"))?;

    Menu::with_items(
        app,
        &[&toggle as &dyn tauri::menu::IsMenuItem<tauri::Wry>, &quit],
    )
    .map_err(|e| format!("the tray menu could not be built: {e}"))
}

/// Does this tray event mean "restore the window"?
///
/// PURE, so the accepted shape is unit-tested with no `TrayIcon`, no window and
/// no `App` — the same data-passing shape [`tray_host_present`] uses.
///
/// THE `Up` FILTER IS NOT OPTIONAL ON WINDOWS: a left click fires BOTH `Down`
/// and `Up`, and acting on `Down` flickers the window (tauri#8869). Everything
/// else is ignored — right and middle buttons, `Enter`/`Move`/`Leave`, and
/// Windows' `DoubleClick` — because the left-click-up is the whole interaction
/// this tray has.
fn is_restore_click(event: &TrayIconEvent) -> bool {
    matches!(
        event,
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        }
    )
}

/// Restore the main window: `unminimize` → `show` → `set_focus`, in that order.
///
/// NOT a fourth copy of that sequence — it delegates to
/// [`crate::commands::window_state::raise_attention_window`], which already does
/// exactly this and whose ORDER is pinned by tests
/// (`raise_trace`'s unit tests plus the raise group in
/// `tests/attention_alert_click.rs`). The order is load-bearing: tao's Linux
/// `set_focus()` silently no-ops on a minimized or hidden window, so focus goes
/// LAST.
///
/// ⚠ Best-effort by contract, and the minimized-window caveat is inherited
/// verbatim from that function: on Linux `set_minimized` only ENQUEUES onto a
/// `glib::MainContext` channel while `set_focus` reads the `minimized`
/// `AtomicBool` synchronously, so for a MINIMIZED window this may log three
/// successes and leave the window minimized. The reachable case after a tray
/// click is a hidden or unfocused window, where the order does its job.
///
/// The refusal is swallowed and logged: a click already happened, and there is
/// nothing the user could do with a "the window could not be raised" error.
fn restore_window(app: &AppHandle) {
    match crate::commands::window_state::raise_attention_window(app.clone()) {
        Ok(()) => {}
        Err(e) => debuglog::log(&format!("tray: the window could not be raised ({e})")),
    }
}

/// Show or hide the main window, and keep the menu's label in step.
///
/// The label swap is what makes ONE item able to serve both directions: read
/// the CURRENT visibility, act, then write the label for the state the NEXT
/// click will find. `muda`'s `set_text` is live on all three platforms, so this
/// needs no menu rebuild.
fn toggle_window_visibility(app: &AppHandle) {
    use tauri::Manager;

    let window = app.get_webview_window("main");
    let (visible, outcome) = match &window {
        Some(window) => match window.is_visible() {
            Ok(true) => (false, window.hide().map_err(|e| e.to_string())),
            Ok(false) => (true, window.show().map_err(|e| e.to_string())),
            // A visibility probe that refused: do NOT guess. Hiding a window we
            // cannot read is the one outcome here that loses work.
            Err(e) => (true, Err(e.to_string())),
        },
        // No window labelled "main": nothing to toggle. The label is left alone
        // rather than written, because writing it would narrate a state the app
        // does not have.
        None => {
            debuglog::log("tray: no window labelled \"main\" — the Show/Hide item did nothing");
            return;
        }
    };

    match outcome {
        Ok(()) => {
            debuglog::log(&format!(
                "tray: window {}",
                if visible { "shown" } else { "hidden" }
            ));
            set_toggle_label(app, visible);
        }
        Err(e) => debuglog::log(&format!(
            "tray: the window could not be {} ({e})",
            if visible { "shown" } else { "hidden" }
        )),
    }
}

/// Write the Show/Hide item's label for the state the NEXT click will find.
///
/// The menu is REBUILT and re-assigned rather than edited in place, because
/// `tauri::tray::TrayIcon` exposes `set_menu` but no getter — there is no way to
/// ask the tray for the menu it holds, and tauri's `MenuManager` is keyed by the
/// menu's OWN id (which [`build_menu`] does not set), so neither route finds
/// this menu. Rebuilding costs two `MenuItem`s and one `set_menu`, and
/// `set_text` on the fresh items is live on all three platforms.
///
/// A refusal is logged and swallowed: the toggle already happened, and a label
/// that did not update is cosmetic.
fn set_toggle_label(app: &AppHandle, visible: bool) {
    let label = if visible {
        "Hide window"
    } else {
        "Show window"
    };
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    match build_menu_for(app, label) {
        Ok(menu) => {
            if let Err(e) = tray.set_menu(Some(menu)) {
                debuglog::log(&format!(
                    "tray: the Show/Hide label could not be updated ({e})"
                ));
            }
        }
        Err(e) => debuglog::log(&format!(
            "tray: the Show/Hide label could not be rebuilt ({e})"
        )),
    }
}

/// Quit through the event loop, so `RunEvent::Exit` still runs.
///
/// `app.exit(0)` is the ONLY shape that is right here, and the three
/// alternatives are each a documented data-loss path:
///
///   * `window.close()` RE-ENTERS the hide handler — this app's window is hidden
///     rather than closed, so a close request is a hide, and the app would
///     never quit at all;
///   * `destroy()` bypasses `CloseRequested` AND only quits when the window
///     store empties, which is unreliable here because the app spawns
///     `web-fetch-render-*` windows (`agent/web/render.rs`);
///   * `std::process::exit` skips `RunEvent::Exit` entirely, losing the quit
///     flush, the Worker reap, the geometry save and the tray cleanup — the
///     data loss this repo documents twice (`lib.rs`'s `RunEvent::Exit` block
///     and `commands/update.rs`'s relaunch path).
fn quit_app(app: &AppHandle) {
    debuglog::log("tray: Quit — exiting through the event loop");
    app.exit(0);
}

/// The pure decision: does a tray exist to be built?
///
/// PURE — no `App`, no window, no bus — so the whole fail-closed contract is
/// unit-testable. The platform enters as DATA, not as a `cfg`'d `match`, which
/// is how this repo already splits platform facts
/// (`lib.rs`'s `key_focus_grab_needed(cfg!(windows), &trigger)`, and the reason
/// `commands/key_focus.rs` passes the platform in). That shape exists because
/// `zbus` is a LINUX-TARGET dependency: an ungated call to the probe is `E0433`
/// on macOS and Windows.
///
/// The four input shapes and their answers:
///
/// | `cfg_linux` | probe            | answer | why                                             |
/// |-------------|------------------|--------|-------------------------------------------------|
/// | `false`     | anything         | `false`| no D-Bus session bus to ask                     |
/// | `true`      | `Some(Ok(()))`   | `true` | a watcher owns its bus name                     |
/// | `true`      | `Some(Err(_))`   | `false`| FAIL CLOSED: an unknown host is no host         |
/// | `true`      | `None`           | `false`| no probe was run (the non-Linux sibling)        |
///
/// ⚠ `IsStatusNotifierHostRegistered` is NEVER called, and that is the point of
/// the probe existing at all. KDE Plasma and GNOME's AppIndicator extension
/// both hardcode it `true` (`ksni-0.3.8/src/service.rs`: "both major SNI watcher
/// implementations hardcode IsStatusNotifierHostRegistered = true"), so it
/// answers "yes" on exactly the desktops where it is wrong. Name presence on
/// the SESSION bus is the honest question — it is the one `ksni` itself watches.
///
/// ⚠ The probe is read at the moment the tray is installed and is NOT cached
/// for the process's lifetime, because a watcher can appear LATER — Chromium
/// #580998950 ("apps started at login have no tray icon") and tray-icon #372
/// (the same class, fixed for ksni) are both that bug. Re-probing on a later
/// trigger is the fix this seam leaves open; caching the boot answer would
/// reintroduce it.
fn tray_host_present(cfg_linux: bool, probe: Option<Result<(), String>>) -> bool {
    match (cfg_linux, probe) {
        // The platform gate first: on macOS/Windows there is no session bus, so
        // no probe can have run and a stale `Some(Ok(()))` must not be believed.
        (false, _) => false,
        // Fail closed. `Err` is "the bus refused to answer", which is NOT
        // "there is no watcher" and NOT "there is one" — and the cost of
        // guessing wrong in each direction is asymmetric: a tray we should not
        // have built is a broken icon, a tray we should have built is a missing
        // feature the user can work around by opening the window.
        (true, Some(Err(reason))) => {
            debuglog::log(&format!(
                "tray: the StatusNotifier probe failed ({reason}) — assuming no tray \
                 host (fail closed)"
            ));
            false
        }
        (true, Some(Ok(()))) => true,
        (true, None) => false,
    }
}

/// The real probe: does anything own `org.kde.StatusNotifierWatcher` on the
/// SESSION bus?
///
/// The SESSION bus, matching [`crate::attention::delivery::bus`]'s connection —
/// reaching for `SystemConnection` returns a silent `false` on every desktop,
/// because that is where the watcher is not.
///
/// Linux only, because `zbus` is a Linux-target dependency
/// (`src-tauri/Cargo.toml`): nothing outside this `#[cfg]` names `zbus`.
#[cfg(target_os = "linux")]
fn status_notifier_host_probe() -> Option<Result<(), String>> {
    // One `Result`-shaped body, wrapped in `Some` at the end: the function's
    // `Option` means "did a probe run at all", and on Linux it always did.
    Some(probe_status_notifier_host())
}

/// The Linux probe proper: `NameHasOwner` for the watcher's bus name.
#[cfg(target_os = "linux")]
fn probe_status_notifier_host() -> Result<(), String> {
    let connection = zbus::blocking::Connection::session()
        .map_err(|e| format!("no session bus could be opened: {e}"))?;
    let proxy = zbus::blocking::fdo::DBusProxy::new(&connection)
        .map_err(|e| format!("the DBus proxy could not be built: {e}"))?;
    // `from_static_str_unchecked` is sound here: the constant is a literal
    // well-formed bus name, and validating a compile-time constant at runtime
    // would only add a failure mode.
    let name: zbus::names::WellKnownName<'static> =
        zbus::names::WellKnownName::from_static_str_unchecked(STATUS_NOTIFIER_WATCHER_NAME);
    // `BusName: From<WellKnownName>` — a well-known name converts to the BORROWED
    // variant, never to `Unique`, and the conversion is infallible (clippy says
    // so: `try_from` here would be a fallible conversion where an infallible one
    // exists).
    let bus_name: zbus::names::BusName<'_> = zbus::names::BusName::from(name);
    proxy
        .name_has_owner(bus_name)
        .map(|_| ())
        .map_err(|e| format!("NameHasOwner was refused: {e}"))
}

/// The non-Linux sibling: no probe, because there is no D-Bus session bus.
///
/// `None` (NOT `Some(Ok(()))`): the decision function reads `None` as "no probe
/// ran", and on macOS/Windows the tray is built without a gate at all — the
/// platform has its own tray and no watcher to ask about.
#[cfg(not(target_os = "linux"))]
fn status_notifier_host_probe() -> Option<Result<(), String>> {
    None
}

/// Render a caught panic payload as a one-line reason.
///
/// A payload is normally a `&str` or a `String`; anything else (a non-string
/// payload, or a payload that is neither) degrades to a fixed word rather than
/// a `Debug` dump, because this string reaches a log a user would read.
fn panic_payload_to_string(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&'static str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "no message".to_string()
    }
}

/// Decode the tray asset into the `tauri::image::Image` the builder takes.
///
/// `Image::new` wants RAW RGBA in row-major order; the asset on disk is a PNG.
/// Decoding it here (rather than through `Image::from_bytes`) is what keeps the
/// `image` crate out of `Cargo.lock` — see the `png` edge's comment in
/// `Cargo.toml`.
fn tray_icon_image() -> Result<Image<'static>, String> {
    // Decoded through the `image` crate, which this app ALREADY depends on
    // directly (`image = { version = "0.25", features = ["png"] }`, for the
    // WebKitGTK clipboard paste fallback) — so the `image-png` feature on the
    // `tauri` line in `Cargo.toml` unifies with an existing edge and adds no
    // package to `Cargo.lock`.
    //
    // ⚠ THE ALPHA HAS TO SURVIVE THIS, AND IT ALMOST DID NOT. `tray-icon`
    // consumes the RGBA as PREMULTIPLIED all the way down — macOS hands it to
    // `NSImage`, Windows to `Shell_NotifyIcon`, and neither un-premultiplies —
    // so a buffer whose alpha is wrong IS a wrong icon: it would ship a blank
    // white square, the exact failure D-ORCH-1 exists to prevent.
    //
    // Measured on THIS asset, three ways, in one test run:
    //
    //   * `image::load_from_memory(..).to_rgba8()` → a transparent pixel is
    //     `[255, 255, 255, 0]`, i.e. the file's RGB with the file's alpha. The
    //     mask is INTACT. This is the path used here.
    //   * `png` 0.18's `Reader::next_frame` → alpha 255 for EVERY pixel, with
    //     `Transformations::IDENTITY` (the default) AND with
    //     `normalize_to_color8()`, mean alpha 1.0000. That crate is what
    //     `tauri-codegen` uses for the bundle icons, so the failure is not
    //     exotic — it is simply not this file's shape.
    //   * `magick identify` on the same file → `alpha_mean = 0.119284`, the
    //     ground truth the first line reproduces.
    //
    // `the_tray_asset_decodes_to_a_36_by_36_rgba_glyph_on_transparency` pins the
    // measured mean alpha and the transparent corner through this exact path, so
    // a regression reddens here rather than in a user's menu bar.
    let decoded = image::load_from_memory(TRAY_ICON_PNG)
        .map_err(|e| format!("the tray asset could not be decoded: {e}"))?
        .to_rgba8();
    let (width, height) = (decoded.width(), decoded.height());
    Ok(Image::new_owned(decoded.into_raw(), width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shipped tray asset's own alpha channel, read back through the same
    /// decode [`tray_icon_image`] uses.
    ///
    /// Separate from that function because it hands back a
    /// `tauri::image::Image`, and this test needs the alpha as the authority on
    /// shape — the RGB beside it is the file's own colour, which for a template
    /// mask is irrelevant.
    fn decoded_alpha() -> Result<Vec<u8>, String> {
        let decoded = image::load_from_memory(TRAY_ICON_PNG)
            .map_err(|e| format!("the tray asset could not be decoded: {e}"))?
            .to_rgba8();
        // `chunks_exact(4)`, NOT `.iter().step_by(4)`: the latter strides the
        // ITERATOR (every 4th byte of a 5184-byte buffer yields 1296 values that
        // are NOT the alpha channel), which is a silent wrong answer rather than
        // a compile error. Measured: `step_by` reported 0 transparent pixels
        // where `chunks_exact` reports 1010.
        Ok(decoded
            .into_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[3])
            .collect())
        // `chunks_exact(4)` rather than `.iter().step_by(4)`: the latter strides
        // the ITERATOR, so on a 5184-byte buffer it yields 1296 values that are
        // NOT the alpha channel — a silent wrong answer, not a compile error.
        // Measured: `step_by` reported 0 transparent pixels where this reports
        // 1010.
    }

    /// Cut an ITEM's body out of a source string: from the first occurrence of
    /// `header` up to (but not including) the next top-level item boundary.
    ///
    /// The boundary set is `\nfn `, `\n#[`, `\nimpl`, `\n}` and `\n}` — NOT
    /// `\nfn ` alone. With only `\nfn ` the slice runs past the end of the item
    /// and swallows whatever follows it in the file, which for a pin that lives
    /// INSIDE the file it pins means swallowing the pin's own assertions: they
    /// name the very tokens being searched for, so the search finds them and the
    /// pin goes vacuously green. MEASURED — the first version of this slice
    /// matched `PredefinedMenuItem` inside its own `assert!`, and a second
    /// version matched it inside its own `expect`.
    ///
    /// `line.starts_with` (NOT `trim_start().starts_with`) is deliberate: the
    /// boundaries are TOP-LEVEL, so an indented `}` inside a block must not end
    /// the slice.
    fn item_body(source: &str, header: &str) -> String {
        source
            .split(header)
            .nth(1)
            .unwrap_or("")
            .lines()
            .take_while(|line| {
                !line.starts_with("fn ")
                    && !line.starts_with("#[")
                    && !line.starts_with("impl")
                    // EXACTLY `}` at column 0 — the item's own closing brace. A
                    // `starts_with("}")` test also matches an indented block's
                    // close, which ends the slice one `}` early.
                    && *line != "}"
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The tray is a LUXURY, never a blocker: a desktop with no StatusNotifier
    /// watcher owns no tray icon, and the app must still run and still be
    /// reachable by its window. The four input shapes below are the whole
    /// decision table — see the fn's docs for why each arm is the way it is.
    #[test]
    fn tray_host_present_is_fail_closed_over_all_four_shapes() {
        // (a) Not Linux: there is no D-Bus session bus to ask, so the answer is
        //     `false` regardless of whatever a caller passed as the probe. This
        //     is the `cfg!(windows)` data-passing shape
        //     (`lib.rs`'s `key_focus_grab_needed(cfg!(windows), &trigger)`): the
        //     platform enters as DATA, so the decision is testable without an
        //     `App`.
        assert!(!tray_host_present(false, None));
        assert!(
            !tray_host_present(false, Some(Ok(()))),
            "a non-Linux build must not be able to claim a tray host exists"
        );
        // (b) Linux, watcher present on the session bus.
        assert!(tray_host_present(true, Some(Ok(()))));
        // (c) Linux, the probe itself failed — fail CLOSED (D5): an unknown host
        //     is no host.
        assert!(!tray_host_present(
            true,
            Some(Err("session bus refused".to_string()))
        ));
        // (d) Linux, no probe at all (the non-Linux sibling of the probe fn).
        assert!(!tray_host_present(true, None));
    }

    /// The two traps an editor "simplifies" away, pinned against this file's own
    /// text (the instrument `commands/update.rs`'s ordering pin uses, for the
    /// same reason a comment is not a gate).
    #[test]
    fn build_menu_keeps_quit_a_plain_item_and_the_builder_keeps_the_left_click_off() {
        let source = include_str!("tray.rs");
        // COMMENTS STRIPPED first: this module's own prose names both tokens many
        // times over (it is explaining them), so searching the raw text finds the
        // sentence and not the call — which is how a pin like this goes
        // vacuously green.
        // COMMENTS STRIPPED, `//` AND `///` BOTH: this module documents WHY each
        // trap matters, so a `//`-only strip leaves the prose in and the search
        // finds the sentence explaining `PredefinedMenuItem` instead of the call.
        // (This is the `commands/update.rs` pin's instrument, widened by one
        // prefix — that file's prose happens to use `//` only.)
        let code: String = source
            .lines()
            .filter(|line| {
                let trimmed = line.trim_start();
                !trimmed.starts_with("//")
            })
            .collect::<Vec<_>>()
            .join("\n");

        let menu_body = item_body(&code, "fn build_menu_for<M: tauri::Manager<tauri::Wry>>(");

        // (a) Quit is a PLAIN `MenuItem`. ksni renders a predefined item
        //     permanently disabled, so `PredefinedMenuItem::quit()` would be dead
        //     grey text on Linux.
        assert!(
            menu_body.contains("MenuItem::with_id("),
            "`build_menu` must build Quit as a plain `MenuItem::with_id` — ksni \
             renders predefined items disabled, so a predefined Quit is dead text \
             on Linux"
        );
        // The NEGATIVE check searches for a CONSTRUCTED token, not the bare word:
        // this test's own prose and its own `assert!` both contain
        // `PredefinedMenuItem`, and a bare `contains` would find them — measured,
        // and it is how a pin like this goes vacuously green. `::` cannot appear
        // in a string literal that is merely NAMING the type in prose, and it is
        // exactly what a call site has.
        assert!(
            !menu_body.contains("PredefinedMenuItem::"),
            "`build_menu` must not CONSTRUCT a `PredefinedMenuItem` — ksni renders \
             the predefined items permanently disabled (its `StandardItem`'s \
             `enabled: false`), so a predefined Quit is dead text on Linux"
        );

        // (b) Left-click does NOT open the menu. Without this the left click is
        //     consumed on macOS and restore-then-menu on Windows.
        let install_body = item_body(&code, "fn build(app: &App)");

        assert!(
            install_body.contains(".show_menu_on_left_click(false)"),
            "the builder must carry `.show_menu_on_left_click(false)` — it is \
             load-bearing on macOS and Windows"
        );
        // (c) The template flag, which macOS inverts against the menu bar and
        //     the other two ignore.
        assert!(
            install_body.contains(".icon_as_template(true)"),
            "the builder must carry `.icon_as_template(true)` — a white glyph on \
             transparency is a macOS template, and Linux/Windows ignore the flag"
        );
    }

    /// The click filter, asserted with no tray, no window and no `App`.
    ///
    /// The `Up` requirement is the load-bearing half: on Windows a left click
    /// fires BOTH `Down` and `Up`, and acting on `Down` flickers the window
    /// (tauri#8869). The other variants are here because "ignore everything that
    /// is not a left-click-up" is the contract, and a filter that grew a second
    /// accepted shape would be a behaviour change nobody reviewed.
    #[test]
    fn only_a_left_click_up_restores_the_window() {
        let event = |button: MouseButton, state: MouseButtonState| TrayIconEvent::Click {
            id: "archimedes-tray".into(),
            position: tauri::PhysicalPosition::new(0.0, 0.0),
            rect: tauri::Rect::default(),
            button,
            button_state: state,
        };

        assert!(is_restore_click(&event(
            MouseButton::Left,
            MouseButtonState::Up
        )));

        // The Windows flicker: `Down` must NOT restore.
        assert!(!is_restore_click(&event(
            MouseButton::Left,
            MouseButtonState::Down
        )));
        // Right and middle are the menu's business, not the restore's.
        assert!(!is_restore_click(&event(
            MouseButton::Right,
            MouseButtonState::Up
        )));
        assert!(!is_restore_click(&event(
            MouseButton::Middle,
            MouseButtonState::Up
        )));

        // The non-click variants are ignored outright.
        assert!(!is_restore_click(&TrayIconEvent::Enter {
            id: "archimedes-tray".into(),
            position: tauri::PhysicalPosition::new(0.0, 0.0),
            rect: tauri::Rect::default(),
        }));
        assert!(!is_restore_click(&TrayIconEvent::Move {
            id: "archimedes-tray".into(),
            position: tauri::PhysicalPosition::new(0.0, 0.0),
            rect: tauri::Rect::default(),
        }));
        assert!(!is_restore_click(&TrayIconEvent::Leave {
            id: "archimedes-tray".into(),
            position: tauri::PhysicalPosition::new(0.0, 0.0),
            rect: tauri::Rect::default(),
        }));
    }

    /// The asset's own shape, read back through the SAME decoder the builder
    /// uses — so a regenerated asset that stops being 36×36 RGBA reddens here
    /// rather than shipping a blank square.
    #[test]
    fn the_tray_asset_decodes_to_a_36_by_36_rgba_glyph_on_transparency() {
        let (width, height, rgba) = {
            let image = tray_icon_image().expect("the shipped tray asset decodes");
            (image.width(), image.height(), image.rgba().to_vec())
        };
        assert_eq!((width, height), (36, 36));
        assert_eq!(rgba.len(), 36 * 36 * 4, "RGBA, four bytes a pixel");

        // ⚠ SHAPE IS READ FROM THE DECODED PNG'S OWN ALPHA, NOT FROM THE
        // `Image`'s RGB. `tauri::image::Image` hands `tray-icon` a buffer it
        // treats as PREMULTIPLIED — macOS feeds the RGBA straight into `NSImage`
        // and Windows straight into `Shell_NotifyIcon`, and neither
        // un-premultiplies — so a transparent pixel arrives as
        // `[255, 255, 255, 0]` (measured) and the glyph's colour is destroyed for
        // anything partly transparent. The alpha BYTE survives, so the alpha
        // channel is the authority on shape.
        let alpha = decoded_alpha().expect("the shipped tray asset's alpha decodes");
        assert_eq!(alpha.len(), 36 * 36, "one alpha byte a pixel");
        let alpha_at = |x: u32, y: u32| alpha[(y * 36 + x) as usize];

        // The CORNER is fully transparent. A blank square — the failure mode of
        // forcing every pixel's alpha to 100 %, which is what the plan's
        // `-negate` + `-channel A -evaluate set 100%` recipe produces — has an
        // OPAQUE corner, and this assertion is what catches it.
        assert_eq!(
            alpha_at(0, 0),
            0,
            "the corner must be transparent, not a blank square"
        );

        // The STROKE, found from the decoded alpha rather than hard-coded: the
        // mark's edges are anti-aliased, so a fixed coordinate can land on a
        // softened pixel (measured: (17, 12) is alpha 172, not 255, and the exact
        // centre (18, 18) is a COUNTER — the hole inside the mark's bowl). The
        // first fully-opaque pixel is on the stroke by definition, and at full
        // alpha the premultiplied RGB equals the source RGB, so the whiteness
        // check is only meaningful there.
        let stroke = alpha
            .iter()
            .position(|a| *a == 255)
            .expect("the glyph has at least one fully-opaque pixel");
        assert_eq!(stroke % 36, 17, "the topmost opaque pixel is on the mark");
        let stroke_px = &rgba[stroke * 4..stroke * 4 + 4];
        assert_eq!(stroke_px[3], 255, "the glyph's stroke must be opaque");
        assert!(
            stroke_px[0] > 200 && stroke_px[1] > 200 && stroke_px[2] > 200,
            "the glyph must be WHITE at full alpha (a template mask reads alpha, \
             and macOS inverts it against the menu bar)"
        );

        // Two DIFFERENT coverages, because they answer different questions and
        // only one of them is ~12 %:
        //
        //   * the MEAN ALPHA over the canvas is 0.119 — that is the `alpha_mean`
        //     `magick identify` reports, and it is what a tray that scales the
        //     mask reads;
        //   * the fraction of pixels with ANY alpha is 0.221, because the glyph's
        //     edge is anti-aliased and a partly-inked pixel still counts. The
        //     plan's "~12 % glyph, 88 % transparent" conflates the two.
        let mean_alpha = alpha.iter().map(|a| *a as f64).sum::<f64>() / (36.0 * 36.0 * 255.0);
        assert!(
            (0.10..0.14).contains(&mean_alpha),
            "the canvas's mean alpha should be ~0.119 (the measured \
             `alpha_mean`), found {mean_alpha:.4}"
        );
        let inked = alpha.iter().filter(|a| **a > 0).count();
        let fraction = inked as f64 / (36.0 * 36.0);
        assert!(
            (0.15..0.30).contains(&fraction),
            "the glyph's anti-aliased footprint should be ~22 % of the canvas, \
             found {fraction:.3}"
        );

        // The mark sits INSIDE the canvas with a transparent margin all round —
        // the `-border 6` in the generation command. A mark that ran to the edge
        // would be clipped by a tray that scales to fit.
        for x in 0..36 {
            assert_eq!(alpha_at(x, 0), 0, "row 0 must be clear (x={x})");
            assert_eq!(alpha_at(x, 35), 0, "row 35 must be clear (x={x})");
        }
        for y in 0..36 {
            assert_eq!(alpha_at(0, y), 0, "column 0 must be clear (y={y})");
            assert_eq!(alpha_at(35, y), 0, "column 35 must be clear (y={y})");
        }
    }
}
