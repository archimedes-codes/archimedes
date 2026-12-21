//! The system-tray icon: construct it once, gate initial creation on a
//! StatusNotifier host being present (Linux only), and restore the main window
//! on a left click.
//!
//! The app has no declarative tray in `tauri.conf.json`; this module builds the
//! sole tray. A later Linux recovery path may construct it after an initially
//! measured watcher absence, through the same guarded builder.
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
//!
//! ## The close-to-tray gate, and the seam that keeps it off
//!
//! [`handle_close_requested`] answers one question — when the user closes the
//! window, does the app hide it or quit? — and the answer is fail-closed:
//!
//! | `close_to_tray_setting` | tray handle | action   | why                                    |
//! |-------------------------|-------------|----------|----------------------------------------|
//! | `false`                 | anything    | `Quit`   | the DEFAULT (D5): today's behaviour    |
//! | `true`                  | absent      | `Quit`   | hiding would strand the user           |
//! | `true`                  | `Present`   | `Hide`   | the ONE pair that hides                |
//!
//! The tray half enters as a DECISION-TIME handle lookup —
//! `handle.tray_by_id(TRAY_ID).is_some()`, adapted by
//! [`crate::commands::tray_presence::probe_outcome_from_handle`] — not as `install`'s
//! cached answer. A cached `Built` record can outlive removal of the Tauri tray
//! resource and still authorize a hide; the handle cannot.
//!
//! ⚠ THE SETTING IS NOW REAL, AND THE HIDE PATH IS NOW REACHABLE — but only for a
//! person who has turned it on. [`close_to_tray_setting`] reads
//! `Settings::close_to_tray` from the settings document, and that field is
//! `#[serde(default)]` = `false`, so a default install still quits on Close exactly
//! as it did before this module existed (D5's default-OFF, and the reason is
//! Microsoft's Notification Area guidance rather than this app's taste). What the
//! switch changes is the opt-in case: `"closeToTray": true` plus a provable tray is
//! the ONE pair that reaches [`CloseAction::Hide`].
//!
//! ⚠ STILL no test that the app hides at RUNTIME, and the reason is unchanged: there
//! is no tray daemon in this repository's checks, so such a test would be asserting
//! something nobody can observe. What IS tested is the decision table above, the
//! seam's own contract (that the body installs the named read and nothing else), the
//! field's defaulting, and — by reading this file's source text — that the hide path
//! emits no `RunEvent::Exit` and does not route through [`quit_app`].
//!
//! Two further facts about the close path, both load-bearing:
//!
//!   * `prevent_close()` must come FIRST. [`on_close_requested`] in
//!     `tauri-runtime-wry-2.12.1/src/lib.rs` signals the `CloseRequestApi` channel
//!     and then, UNLESS it received `true`, drops the window
//!     (`on_window_close`) — so a hide performed after the close is allowed
//!     through races a window that is already leaving the store.
//!   * There is no competing auto-prevent in this app. tauri refuses a close only
//!     when the JS side registered a listener for `tauri://window-close-requested`
//!     (`tauri-2.12.2/src/manager/window.rs`'s `on_window_event`:
//!     `if window.has_js_listener(WINDOW_CLOSE_REQUESTED_EVENT) { api.prevent_close(); }`),
//!     and neither `src-tauri/src` nor `src/` contains that string (measured by
//!     grep). The signal channel carries a single `bool` with no way to
//!     distinguish two refusals, so a second `prevent_close` would be silent
//!     rather than loud — worth knowing, not worth guarding.

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle};

use crate::agent::debuglog;
use crate::commands::tray_presence::{
    classify_initial_watcher_probe, legacy_probe_from_watcher_answer,
    watcher_answer_from_name_has_owner, InitialWatcherProbe,
};
use crate::commands::tray_presence::{close_action, probe_outcome_from_handle, CloseAction};

#[cfg(target_os = "linux")]
thread_local! {
    static INITIAL_WATCHER_PROBE: std::cell::Cell<InitialWatcherProbe> =
        const { std::cell::Cell::new(InitialWatcherProbe::NotRun) };
}

#[cfg(target_os = "linux")]
fn record_initial_watcher_probe(probe: InitialWatcherProbe) {
    INITIAL_WATCHER_PROBE.with(|cell| cell.set(probe));
}

#[cfg(not(target_os = "linux"))]
fn record_initial_watcher_probe(_probe: InitialWatcherProbe) {}

#[cfg(target_os = "linux")]
pub(crate) fn initial_watcher_measured_absent() -> bool {
    INITIAL_WATCHER_PROBE.with(|cell| matches!(cell.get(), InitialWatcherProbe::MeasuredAbsent))
}

/// The tray icon's asset: a 36×36 white glyph on transparency, generated from
/// the bundle master `icons/icon.png` — a WHITE-ON-DARK BADGE with an opaque
/// white "ar" mark. The master's alpha is FULL-BLEED (measured: `Alpha: mean
/// 0.785392`, trim bbox `512x512+0+0`); it has no transparent margin at all.
/// The transparency in this file is created by `-threshold 50%`, which turns the
/// white mark opaque and the dark background clear — measured on the thresholded
/// intermediate: alpha mean 0.785392 → 0.124660, trim bbox `357x268+79+124`.
///
/// NOT `bundle.icon`, and deliberately not derived from `32x32.png`: that
/// resolution is a full-bleed zero-padding badge (measured `Colors: 164`,
/// `Alpha: mean 200.5`) which is illegible at the 18px height macOS forces
/// (`tray-icon-0.25.1/src/platform_impl/macos/mod.rs`, `icon_height: f64 = 18.0`),
/// and adding this file to `bundle.icon` would emit a spurious hicolor grid
/// entry on Linux and turn this into a bundle-surface change.
///
/// Generating it. Two things have to hold. First, a tray icon reads ALPHA:
/// `-negate` plus forcing every pixel's alpha to 100 % yields ONE uniform opaque
/// colour across all 1296 pixels — a solid square with no glyph. The command
/// therefore keeps the alpha channel as the glyph and colourises RGB.
///
/// Second, it has to CROP TO THE MARK before it scales. The mark's own bounding
/// box is 357×268 at +79+124 — WIDE, aspect 1.332 — inside a 512×512 badge, so
/// fitting the badge made `-resize` bind on WIDTH and the mark landed 26×20 inside
/// the 36×36 canvas: 55.6 % of the canvas's HEIGHT (20/36), the figure that
/// matters on a tray, because macOS forces the square mask to 18 px
/// (`tray-icon-0.25.1/src/platform_impl/macos/mod.rs`, `icon_height: f64 = 18.0`).
/// 0.556 × 18 is about 10 px of glyph in an 18 px mask — the user's screenshot,
/// a small mark in a slot too big for it. That report is what the command below
/// fixes: 0.639 × 18 is about 11.5 px.
///
/// ⚠ THE PADDING WAS NEVER THE CULPRIT. The command this replaced carried
/// `-bordercolor none -border 6`, and the border is INERT here: measured, the
/// thresholded master with border 0, 2 and 6 gives the identical inked box
/// `26x20+5+8` every time, because `-resize` normalises the padding away (the
/// border only shifts `alpha_mean`, 0.125067 / 0.123085 / 0.119284). What grows
/// the glyph is the CROP, not the border; the crop is what this command does that
/// its predecessor did not.
///
/// ⚠ THE COMMAND THAT ORIGINALLY PRODUCED THIS ASSET IS RECORDING A BUG, NOT A
/// METHOD, AND IT IS LEFT HERE BECAUSE THE FIGURES BELOW WERE MEASURED AGAINST IT.
///
/// ```text
/// # DO NOT RUN THIS. Kept as the record of what the previous asset was.
/// magick src-tauri/icons/icon.png -colorspace Gray -threshold 50% \
///        -crop 357x268+79+124 +repage -resize 30x \
///        -background none -gravity center -extent 36x36 \
///        -channel RGB -fill white -colorize 100 PNG32:src-tauri/icons/tray-icon.png
/// ```
///
/// `-threshold 50%` on a disc icon keeps the WHITE GLYPH as ink — that part is
/// fine — but `357x268+79+124` is the bounding box of the whole **"ar" wordmark**,
/// and scaling two letters down to 30 px leaves a blob with a hole in it: the
/// counter of the `a`. Re-running the command reproduces the shipped file's
/// `alpha_mean` of 0.183654 exactly, which is how long that shape went unremarked.
/// The old asset was never a letter.
///
/// THE ASSET NOW COMES FROM THE FONT DIRECTLY, so it cannot drift from
/// `ArchimedesLogo`'s path:
///
/// ```text
/// # The `a` outline from TenorSans-Regular.ttf at the scale `ArchimedesLogo.tsx`
/// # SHIPS (y 12.00..88.00 on a 100x100 viewBox, matched to Fulcrum's "f"),
/// # rasterised at `-density 384 -resize 32x`, centred on 36x36.
/// magick -background none -density 384 /tmp/tray_a.svg -resize 32x \
///        -background none -gravity center -extent 36x36 \
///        -channel RGB -fill white -colorize 100 -strip \
///        PNG32:src-tauri/icons/tray-icon.png
/// ```
///
/// WHY 32 AND NOT 20. The previous `-resize 20x` rendered the `a` at 16 px tall
/// (`14x16+11+10`), which looked visibly shorter beside Fulcrum's shipped `f`
/// (`13x26+11+5`, 26 px inked / 24 px solid height) in the desktop system tray.
/// Because both `ArchimedesLogo.tsx` and `FulcrumLogo.tsx` map their glyph onto
/// `y 12..88` of a `100x100` viewBox, `-resize 32x` lands the `a` at the exact
/// same vertical pixel span as Fulcrum's `f`: inked bbox `22x26+7+5` (26 px
/// inked, 24 px solid at `alpha >= 128`, 5 px top/bottom margin, 7 px left/right
/// margin, rows 0/35 and columns 0/35 clear).
///
/// Measured output of the CURRENT asset: `36x36`, `alpha_mean=0.164975` (~16.5 %
/// inked weight), any-alpha fraction `0.266975` (~26.7 % carrying any ink),
/// `corner=srgba(0,0,0,0)`, topmost fully-opaque pixel at `(14, 7)` (matching
/// Fulcrum's topmost opaque row `7`).
/// `the_tray_asset_decodes_to_a_36_by_36_rgba_glyph_on_transparency` pins both
/// coverage bands and the clear perimeter through the decode path the builder
/// actually uses.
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
use crate::commands::tray_presence::STATUS_NOTIFIER_WATCHER_NAME;

/// This tray's icon id — the name it is registered under in tauri's resource
/// table, and the handle [`set_toggle_label`] uses to reach the menu back.
/// `pub(crate)` so the close gate, the login gate and the watcher
/// share the same literal.
pub(crate) const TRAY_ID: &str = "archimedes-tray";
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
/// Initial construction happens in `install` during `setup()`, and recovery can
/// call the same guarded builder later on the main thread. The event loop must
/// be running: tray-icon's docs require it, and tauri#11462 reports an icon
/// created asynchronously that "does not react to mouse at all".
pub fn install(app: &App) -> Result<(), String> {
    // THE GATE. Read at INSTALL time, never cached at boot: see
    // [`tray_host_present`] for why the answer is allowed to change under us.
    //
    // ⚠ THE GATE IS LINUX-ONLY, AND THAT IS THE WHOLE OF IT. `cfg!(target_os =
    // "linux")` is DATA fed to a decision function whose `(false, _)` arm is
    // `false` BY DESIGN — on macOS and Windows there is no D-Bus session bus, so
    // the probe sibling returns `None` and the function cannot believe a probe
    // answer there. Left un-gated, that made `install` return BEFORE construction
    // on EVERY macOS and Windows launch: no icon, no restore click, no Quit item,
    // on the two platforms that HAVE a tray and need no probe for one. "Does
    // anything own the watcher's bus name" is a LINUX question; on the other two
    // the platform owns the tray, so there is nothing to gate on.
    let probe = status_notifier_host_probe();
    let answer = probe.as_ref().map(watcher_answer_from_name_has_owner);
    let initial = classify_initial_watcher_probe(answer.as_ref());
    record_initial_watcher_probe(initial);
    let host_present = if cfg!(target_os = "linux") {
        tray_host_present(true, answer.as_ref().map(legacy_probe_from_watcher_answer))
    } else {
        true
    };
    if !host_present {
        // Not an error to the caller: a desktop with no watcher owns no tray
        // icon, and the app must still run and still be reachable by its window.
        debuglog::log(
            "tray: no StatusNotifier host owns its bus name on the session bus — \
             no tray icon (the app is unaffected)",
        );
        // No cached record is written: the close and login gates now read the
        // decision-time tray handle instead of install history.
        return Ok(());
    }

    build_tray_guarded(app)
}

/// Build the one tray through the raw, generic builder.
fn build_tray<M: tauri::Manager<tauri::Wry>>(
    manager: &M,
) -> Result<tauri::tray::TrayIcon<tauri::Wry>, String> {
    let menu = build_menu(manager)?;
    let icon = tray_icon_image()?;
    let handle = manager.app_handle().clone();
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
        // handled differently in kind on the two platforms that honour the flag —
        // but note what the flag does NOT decide: the restore happens on BOTH
        // either way, because the click is delivered either way.
        //
        //   * macOS DELIVERS the click and THEN opens the menu. `mouseDown:` sends
        //     `Click{Left, Down}` and `mouseUp:` sends `Click{Left, Up}` through
        //     `send_mouse_event`, which is the ONLY place that calls
        //     `TrayIconEvent::send` (`tray-icon-0.25.1/src/platform_impl/macos/mod.rs`:
        //     `send_mouse_event` ~:534-545; `on_tray_click` ~:468-494 holds no
        //     `send` at all). So `is_restore_click`'s `Left` + `Up` filter DOES
        //     match there, and restore works even with `menu_on_left_click` at its
        //     `true` default.
        //   * Windows SENDS the event and THEN opens the menu
        //     (`platform_impl/windows/mod.rs`: `TrayIconEvent::send(event)` at
        //     `:499` precedes the `menu_on_left_click` branch at `:501-506`) — so
        //     the window is restored and a menu pops over it.
        //
        // ⚠ So what the flag actually costs is the MENU MODEL, not the click and
        // not the restore: with it `true`, a macOS left click runs a nested
        // `performClick` that opens a menu on a NESTED EVENT LOOP — the tray's
        // event handler does not get the click back until that loop unwinds. On
        // Windows the same click restores and then pops a second menu the person
        // did not ask for. `.show_menu_on_left_click(false)` is LOAD-BEARING ON
        // BOTH for that reason.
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
        .build(manager);

    match built {
        Ok(tray) => {
            // The resource table owns the registered clone; this local is only
            // returned so callers can prove registration succeeded.
            debuglog::log("tray: icon installed — left click restores the window");
            Ok(tray)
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

/// The process-wide construction slot, independent of the resource-table lookup.
///
/// Tauri 2.12.2 appends the menu callback only after a successful native build;
/// a native `Err` returns before listener registration, but a panic can occur
/// after partial registration. The slot records the one successful construction
/// for the process because removing a tray resource does not remove that callback.
/// `Building` excludes concurrent attempts, `Registered` suppresses later builds,
/// and `Panicked` is terminal. Ordinary native-build errors release the claim.
struct ConstructionSlot(std::sync::atomic::AtomicU8);

impl ConstructionSlot {
    const UNCLAIMED: u8 = 0;
    const BUILDING: u8 = 1;
    const REGISTERED: u8 = 2;
    const PANICKED: u8 = 3;

    const fn new() -> Self {
        Self(std::sync::atomic::AtomicU8::new(Self::UNCLAIMED))
    }

    fn claim(&self) -> Result<bool, String> {
        use std::sync::atomic::Ordering::SeqCst;

        match self
            .0
            .compare_exchange(Self::UNCLAIMED, Self::BUILDING, SeqCst, SeqCst)
        {
            Ok(_) => Ok(true),
            Err(Self::REGISTERED) => Ok(false),
            Err(Self::BUILDING) => Err("tray construction is already in progress".to_string()),
            Err(Self::PANICKED) => Err(
                "tray construction previously panicked; refusing another registration".to_string(),
            ),
            Err(_) => Err("tray construction slot is in an unknown state".to_string()),
        }
    }

    fn set(&self, state: u8) {
        self.0.store(state, std::sync::atomic::Ordering::SeqCst);
    }
}

static TRAY_CONSTRUCTION: ConstructionSlot = ConstructionSlot::new();

/// Catch construction panics at the single shared construction seam.
///
/// A successful registration is permanent; native-build errors are retryable,
/// while a panic latches the slot closed because partial registration is possible.
/// The recovery handle check is a first filter, not the listener guard.
pub(crate) fn build_tray_guarded<M: tauri::Manager<tauri::Wry>>(manager: &M) -> Result<(), String> {
    construct_tray_once(
        &TRAY_CONSTRUCTION,
        || build_tray(manager),
        || manager.app_handle().tray_by_id(TRAY_ID).is_some(),
    )
}

/// Run one construction attempt through `slot`, with the process-wide listener
/// guard around it. The handle query makes duplicate suppression testable without
/// a Tauri app; a registered slot never builds again and reports a missing handle.
fn construct_tray_once<T, F, H>(
    slot: &ConstructionSlot,
    build: F,
    handle_present: H,
) -> Result<(), String>
where
    F: FnOnce() -> Result<T, String>,
    H: FnOnce() -> bool,
{
    if !slot.claim()? {
        return if handle_present() {
            Ok(())
        } else {
            Err(
                "tray construction already registered, but the tray handle is no longer present; refusing another registration"
                    .to_string(),
            )
        };
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(build)) {
        Ok(Ok(_tray)) => {
            slot.set(ConstructionSlot::REGISTERED);
            Ok(())
        }
        Ok(Err(reason)) => {
            slot.set(ConstructionSlot::UNCLAIMED);
            Err(reason)
        }
        Err(panic) => {
            slot.set(ConstructionSlot::PANICKED);
            let reason = panic_payload_to_string(panic.as_ref());
            debuglog::log(&format!(
                "tray: icon construction panicked ({reason}) — no tray icon (the app is unaffected)"
            ));
            Err(format!("tray construction panicked: {reason}"))
        }
    }
}

/// The tray menu: Show/Hide and Quit, and nothing else.
///
/// NO SEPARATORS beyond the one there is not: ayatana's dbusmenu truncates
/// around them (a known trouble spot), and two items need none anyway.
fn build_menu<M: tauri::Manager<tauri::Wry>>(manager: &M) -> Result<Menu<tauri::Wry>, String> {
    build_menu_for(manager, "Show window")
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
    // THE LABEL FOLLOWS THE WINDOW, ON THIS PATH TOO — and OUTSIDE the `match`, so
    // a REFUSED raise still labels rather than leaving the item claiming "Show
    // window" over a window that is up. `raise_attention_window` ends in `show`, so
    // whatever it managed to do, the state the next click will find is "visible".
    // See `every_path_that_moves_the_window_moves_the_label_with_it`.
    set_toggle_label(app, true);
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
/// The label for the state the NEXT click will find, as PURE DATA.
///
/// Split out of [`set_toggle_label`] so the pairing is testable with no `App`, no
/// tray and no menu — the same data-passing shape [`tray_host_present`] and
/// [`close_action`] use. `visible: true` means the window is up, so the item must
/// offer to hide it; the label that says otherwise INVERTS the action, which is
/// the bug `every_path_that_moves_the_window_moves_the_label_with_it` exists to
/// keep out.
fn toggle_label_for(visible: bool) -> &'static str {
    if visible {
        "Hide window"
    } else {
        "Show window"
    }
}

fn set_toggle_label(app: &AppHandle, visible: bool) {
    let label = toggle_label_for(visible);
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

/// Does the user want Close to hide the window instead of quitting?
///
/// THE ONE PLACE Close learns the answer, and it reads it from the settings
/// document on disk through the managed `SessionManager`'s config dir — the same
/// path `commands::settings::get_settings` takes (`load_settings(state.config_dir())`),
/// so the switch in Settings → General and this read cannot disagree about which
/// file is authoritative.
///
/// ⚠ THE READ IS FRESH AT EVERY CLOSE, NOT CACHED FROM BOOT. Two reasons, and they
/// are the same reason [`handle_close_requested`] reads the tray handle at decision time: a person
/// who has just flipped the switch expects the NEXT close to obey it, and a cached boot
/// value would make the setting appear to do nothing until a restart. `load_settings`
/// is a small JSON read of a file the settings page writes, and it runs once per
/// close request — not per keystroke, not per frame.
///
/// ⚠ A FILE THAT CANNOT BE READ IS NOT AN ERROR HERE. `load_settings` never returns
/// `Result`: a missing file is written with `Settings::default()` and a malformed one
/// degrades to defaults rather than failing the load. So this function's failure mode
/// is the DEFAULT — `close_to_tray: false`, Close quits — which is fail-closed in the
/// same direction as the rest of the tray gate: an unreadable answer never turns a
/// behaviour on by itself.
///
/// `false` is the SHIPPED default (`Settings::close_to_tray`'s `#[serde(default)]`,
/// pinned by `config/settings_types.rs`'s
/// `close_to_tray_ships_off_so_a_pre_feature_file_keeps_quitting_on_close`), so a
/// person who has never opened Settings → General gets today's behaviour verbatim:
/// Close quits. That is D5's default-OFF, and Microsoft's Notification Area guidance
/// is why — minimise-to-tray is "no longer recommended", must be "optional and users
/// must opt in", and Minimize rather than Close is the button to change.
///
/// The seam this used to be — a marked stub returning a constant — is now the real
/// read, `crate::config::load_settings(&config_dir).close_to_tray`. Its pin still
/// reads this file's own text, and now requires the OPPOSITE of what it required of
/// the stub: that the body DOES install that expression, and that no stub marker
/// survives. A stub that outlived its task would be the failure that pin was written
/// to prevent, in the other direction.
pub(crate) fn close_to_tray_setting<R: tauri::Runtime>(handle: &AppHandle<R>) -> bool {
    // `tauri::Manager` in scope for `.state()` — imported HERE rather than at the
    // module top because the module's other users of it are function-local, and a
    // top-level `use tauri::Manager` would widen the trait's reach across the whole
    // file for no reason.
    use tauri::Manager;

    let config_dir = handle
        .state::<std::sync::Arc<crate::agent::SessionManager>>()
        .config_dir()
        .clone();
    crate::config::load_settings(&config_dir).close_to_tray
}

/// Handle one `RunEvent::WindowEvent` close request for the `main` window.
///
/// `api` is the caller's `CloseRequestApi` out of the `CloseRequested` arm — the
/// ONLY thing that can refuse a close, and the only reason this function takes a
/// generic `R` rather than an `&AppHandle`.
///
/// Returns `true` when the close was REFUSED and the window was hidden — the
/// caller has nothing further to do — and `false` when the close should be left
/// alone. Every other window label returns `false` untouched: the tray is a
/// stand-in for the main window, and hiding a `fetch_content` render webview
/// because the user closed the app's window would be a bug with no name.
pub(crate) fn handle_close_requested<R: tauri::Runtime>(
    handle: &AppHandle<R>,
    api: &tauri::CloseRequestApi,
    label: &str,
) -> bool {
    use tauri::Manager;

    if label != "main" {
        return false;
    }
    if !close_to_tray_setting(handle) {
        // THE DEFAULT PATH. Nothing is refused, nothing is hidden, and the close
        // proceeds exactly as it does with no tray code in the tree at all.
        return false;
    }
    // A window we cannot find has nothing to hide; let the close through rather
    // than strand the request.
    let Some(window) = handle.get_webview_window("main") else {
        debuglog::log("tray: no window labelled \"main\" — the close was not intercepted");
        return false;
    };
    // THE GATE. Two halves: the SETTING (`close_to_tray_setting`) is re-read from
    // settings.json on every close, which is right — a person who just flipped
    // the switch expects the NEXT close to obey it. The TRAY-PRESENCE half is the
    // DECISION-TIME handle lookup: `handle.tray_by_id(TRAY_ID)` asks the resource
    // table "is there an icon right now?", adapted by
    // [`probe_outcome_from_handle`]. A cached install answer could outlive
    // removal of the tray resource and still authorize a hide; the handle
    // cannot.
    let outcome = probe_outcome_from_handle(handle.tray_by_id(TRAY_ID).is_some());
    match close_action(true, outcome) {
        CloseAction::Hide => {
            hide_to_tray(api, &window);
            true
        }
        // Setting on, tray absent: the close proceeds.
        CloseAction::Quit => false,
    }
}

/// Refuse the close and hide the window, in that order.
///
/// THE ORDER IS A RACE GUARD, NOT A STYLE POINT. `on_close_requested`
/// (`tauri-runtime-wry-2.12.1/src/lib.rs`) signals this `CloseRequestApi` channel
/// and, UNLESS it received `true`, immediately calls `on_window_close` to drop the
/// window out of the store. A `hide()` issued after the close is allowed through
/// therefore races a window that is already leaving.
///
/// ⚠ A hide that FAILED still leaves the close refused, and that is deliberate
/// rather than an oversight: the alternative is a window that both failed to hide
/// and was closed, which is the data-loss outcome. The failure is logged loudly
/// instead, and the tray's Show/Hide item can still raise it.
///
/// ⚠ NO `RunEvent::Exit` IS EMITTED, AND THAT IS THE POINT. ADR 0021's
/// window-state plugin saves geometry ONLY on that event, so a hide that looked
/// like a quit would commit the hidden window's geometry over the real one AND run
/// the quit flush and the Worker reap against a live process that is still taking
/// prompts. The `StateFlags::all()`/`VISIBLE` interaction this leaves in place is
/// ADR 0141's subject, not this task's — do not "fix" it by dropping a flag, which
/// would make the plugin never `show()` on restore.
///
pub(crate) fn hide_to_tray<R: tauri::Runtime>(
    api: &tauri::CloseRequestApi,
    window: &tauri::WebviewWindow<R>,
) {
    // FIRST, or see the note above.
    api.prevent_close();
    match window.hide() {
        Ok(()) => {
            debuglog::log("tray: close-to-tray — the window is hidden, not closed");
        }
        Err(e) => debuglog::log(&format!(
            "tray: close-to-tray could NOT hide the window ({e}) — the close was \
             still refused so the app is not quit by accident"
        )),
    }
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
/// | `true`      | `Some(Err(_))`   | `false`| FAIL CLOSED: unknown, or measured absent        |
/// | `true`      | `None`           | `false`| no probe was run (the non-Linux sibling)        |
///
/// ⚠ `Some(Err(_))` carries TWO different facts, and this table deliberately
/// does not separate them, because the answer is the same for both: the bus
/// refused to answer (unknown), or `NameHasOwner` answered `false` (measured
/// absence — a watcher-less desktop). [`probe_status_notifier_host`] preserves
/// the boolean; [`legacy_probe_from_watcher_answer`] folds it into the legacy
/// `Result` shape. The reason string keeps the two cases apart for the log, and
/// the decision does not need to.
///
/// ⚠ `IsStatusNotifierHostRegistered` is NEVER called, and that is the point of
/// the probe existing at all. KDE Plasma and GNOME's AppIndicator extension
/// both hardcode it `true` (`ksni-0.3.8/src/service.rs`: "both major SNI watcher
/// implementations hardcode IsStatusNotifierHostRegistered = true"), so it
/// answers "yes" on exactly the desktops where it is wrong. Name presence on
/// the SESSION bus is the honest question — it is the one `ksni` itself watches.
///
/// The probe is read at the initial install attempt and is NOT cached for the
/// process's lifetime. A watcher can appear LATER — Chromium #580998950
/// ("apps started at login have no tray icon") and tray-icon #372 (the same class,
/// fixed for ksni) are both that bug. The Linux watcher starts only after a
/// measured initial absence and supplies later construction; the close gate uses
/// the decision-time handle rather than re-running this D-Bus probe.
fn tray_host_present(cfg_linux: bool, probe: Option<Result<(), String>>) -> bool {
    match (cfg_linux, probe) {
        // The platform gate first: on macOS/Windows there is no session bus, so
        // no probe can have run and a stale `Some(Ok(()))` must not be believed.
        (false, _) => false,
        // Fail closed, and note what `Err` now covers: "the bus refused to
        // answer" AND "the bus answered — nobody owns the name". The former is
        // genuinely unknown; the latter is a measured `no` (see
        // [`crate::commands::tray_presence::host_answer_to_outcome`]), and both
        // are `false` because the cost of
        // guessing wrong is asymmetric: a tray we should not have built is a
        // broken icon, a tray we should have built is a missing feature the user
        // can work around by opening the window.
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
/// `Some(Ok(true))` out of here means a watcher was MEASURED to own the name —
/// not merely that the call succeeded. The distinction is the bug this probe
/// had: see [`probe_status_notifier_host`].
///
/// The SESSION bus, matching [`crate::attention::delivery::bus`]'s connection —
/// reaching for `SystemConnection` returns a silent `false` on every desktop,
/// because that is where the watcher is not.
///
/// Linux only, because `zbus` is a Linux-target dependency
/// (`src-tauri/Cargo.toml`): nothing outside this `#[cfg]` names `zbus`.
#[cfg(target_os = "linux")]
fn status_notifier_host_probe() -> Option<Result<bool, String>> {
    Some(probe_status_notifier_host())
}

/// The Linux probe proper: `NameHasOwner` for the watcher's bus name.
///
/// TWO refusals come out of here, and they mean different things to a reader of
/// the log while asking the SAME question of [`tray_host_present`]:
///
///   * the call could not be made (no session bus, no proxy, the bus refused
///     `NameHasOwner`) — "unknown", which is NOT "no watcher";
///   * the call was made and answered `false` — "no process owns the name",
///     which is a real `no`, measured, on a desktop that simply has no watcher
///     (stock GNOME, i3bar, dwm: ADR 0141's silently-invisible rows).
///
/// The second one used to be discarded. `zbus`'s signature is
/// `fn name_has_owner(&self, name: BusName<'_>) -> Result<bool>`
/// (`zbus-5.19.0/src/fdo/dbus.rs:352`), and an unowned name answers `Ok(false)`
/// — it never errors — so a `.map(|_| ())` at the end of this body meant `Ok(())`
/// on EVERY desktop with a session bus at all. The gate reported "host present"
/// exactly where it should have reported absence.
///
/// The structural answer now sits behind the named legacy adapter, and that is
/// a second line of defence rather than decoration: with the `bool` BOUND and
/// handed on, the discarded-answer shape no longer type-checks —
/// `watcher_answer_from_name_has_owner` takes the `Result<bool, String>`, so
/// `.map(|_| ())` in this chain is `E0308: expected bool, found ()`.
/// The shipped bug was a silent wrong answer; the same edit today is a compile
/// error. [`crate::commands::tray_presence::host_answer_to_outcome`] is pure
/// and tested in both directions, and
/// a source-text pin in this module's tests asserts this body still returns the
/// bound boolean instead of discarding it.
#[cfg(target_os = "linux")]
fn probe_status_notifier_host() -> Result<bool, String> {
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
    let owned = proxy
        .name_has_owner(bus_name)
        .map_err(|e| format!("NameHasOwner was refused: {e}"))?;
    Ok(owned)
}

/// The non-Linux sibling: no probe, because there is no D-Bus session bus.
///
/// `None` means no probe ran; the legacy gate still fails closed on Linux.
#[cfg(not(target_os = "linux"))]
fn status_notifier_host_probe() -> Option<Result<bool, String>> {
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
    //   * `png` 0.18's `Reader::next_frame` — the crate `tauri-codegen` decodes
    //     bundle icons with, so the failure is not exotic — reads ALPHA as a
    //     straight sample of the color-type's alpha channel, so a file with no
    //     alpha channel at all answers "255 everywhere": `magick … -alpha off
    //     -define png:color-type=6 PNG32:…` (the same 36×36 RGB, no tRNS) decodes
    //     to a mean alpha of 1.0000 under `Transformations::IDENTITY`, the
    //     default. That shape is the failure this file must not have.
    //   * `magick identify` on the same file → `alpha_mean = 0.183654`, the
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
    #[cfg(target_os = "linux")]
    use crate::commands::tray_presence::host_answer_to_outcome;
    use std::cell::Cell;

    fn counting_build(attempts: &Cell<usize>) -> impl FnOnce() -> Result<(), String> + '_ {
        || {
            attempts.set(attempts.get() + 1);
            Ok(())
        }
    }

    /// A successful construction claims the process-wide slot exactly once;
    /// later calls do not invoke the builder at all.
    #[test]
    fn a_successful_tray_construction_is_a_process_wide_one_shot() {
        let slot = ConstructionSlot::new();
        let attempts = Cell::new(0);
        for _ in 0..2 {
            assert!(construct_tray_once(&slot, counting_build(&attempts), || true).is_ok());
        }
        assert_eq!(attempts.get(), 1, "the second attempt must not build");
    }

    /// A missing handle after registration is an error, never a rebuild or a
    /// false success.
    #[test]
    fn an_already_registered_attempt_reports_a_missing_handle() {
        let slot = ConstructionSlot::new();
        let attempts = Cell::new(0);
        assert!(construct_tray_once(&slot, counting_build(&attempts), || true).is_ok());
        let error = construct_tray_once(&slot, counting_build(&attempts), || false).unwrap_err();
        assert!(error.contains("no longer present"), "{error}");
        assert_eq!(attempts.get(), 1, "a missing handle must not rebuild");
    }

    /// An ordinary construction error releases the claim for a later retry.
    #[test]
    fn a_retryable_tray_construction_error_can_be_retried() {
        let slot = ConstructionSlot::new();
        let attempts = Cell::new(0);
        let fail = || {
            attempts.set(attempts.get() + 1);
            Err::<(), _>("first attempt refused".to_string())
        };
        assert!(construct_tray_once(&slot, fail, || true).is_err());
        assert_eq!(attempts.get(), 1);
        for _ in 0..2 {
            assert!(construct_tray_once(&slot, counting_build(&attempts), || true).is_ok());
        }
        assert_eq!(attempts.get(), 2, "only the retry should construct");
    }

    /// A panic after partial registration latches the slot closed.
    #[test]
    fn a_panicking_tray_construction_fails_closed_without_a_retry() {
        let slot = ConstructionSlot::new();
        let attempts = Cell::new(0);
        let panic = || -> Result<(), String> {
            attempts.set(attempts.get() + 1);
            panic!("construction panic after registration")
        };
        assert!(construct_tray_once(&slot, panic, || true).is_err());
        assert_eq!(attempts.get(), 1);
        assert!(construct_tray_once(&slot, counting_build(&attempts), || true).is_err());
        assert_eq!(attempts.get(), 1, "a panic must not be retried");
    }
    /// The production wrapper uses the tested transition helper, and the raw
    /// builder remains the only builder chain. Empty slices fail explicitly.
    #[test]
    fn the_shared_builder_uses_the_one_shot_construction_guard() {
        let production = include_str!("tray.rs");
        let production = production.split("mod tests").next().unwrap_or_default();
        assert!(!production.is_empty(), "production source slice must exist");
        let code = strip_comments(production);
        let guarded = item_body(&code, "pub(crate) fn build_tray_guarded");
        assert!(!guarded.is_empty(), "guarded builder anchor must exist");
        for needle in [
            "construct_tray_once(",
            "&TRAY_CONSTRUCTION",
            "|| build_tray(manager)",
            "manager.app_handle().tray_by_id(TRAY_ID).is_some()",
        ] {
            assert!(guarded.contains(needle), "guarded builder missing {needle}");
        }

        let helper = item_body(&code, "fn construct_tray_once<T, F, H>(");
        assert!(!helper.is_empty(), "construction helper anchor must exist");
        for needle in [
            "slot.claim()",
            "slot.set(ConstructionSlot::REGISTERED)",
            "slot.set(ConstructionSlot::UNCLAIMED)",
            "slot.set(ConstructionSlot::PANICKED)",
            "catch_unwind",
            "handle_present()",
        ] {
            assert!(helper.contains(needle), "helper missing {needle}");
        }

        let builders = production
            .lines()
            .filter(|line| line.contains("TrayIconBuilder::with_id(TRAY_ID)"))
            .count();
        assert_eq!(builders, 1, "there must remain one raw tray builder");
    }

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
        // a compile error. Measured on the shipped asset: `step_by` reports 0
        // transparent pixels where `chunks_exact` reports 928.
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
        // Measured on the shipped asset: `step_by` reported 0 transparent pixels
        // where this reports 928.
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

    /// Drop every comment line from a source slice, so a source-text pin searches
    /// CODE and not prose.
    ///
    /// `//` AND `///` BOTH: this module documents WHY each trap matters, so a
    /// `//`-only strip leaves the explanation in and the search finds the sentence
    /// explaining the token instead of the token. (This is the
    /// `commands/update.rs` pin's instrument, widened by one prefix — that file's
    /// prose happens to use `//` only.) Shared by every pin in this module so
    /// they cannot drift into different notions of "what counts as code".
    fn strip_comments(source: &str) -> String {
        source
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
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

    /// The `name_has_owner` ANSWER folded into the probe's `Result`, in BOTH
    /// directions.
    ///
    /// This test exists for one bug and only that bug: the probe used to end
    /// `.name_has_owner(bus_name).map(|_| ())`, and `zbus`'s signature is
    /// `Result<bool>` (`zbus-5.19.0/src/fdo/dbus.rs:352`). The `_` threw the
    /// answer away, so `Ok(())` meant "the D-Bus CALL worked" rather than "a
    /// watcher owns the name" — and a name nobody owns answers `Ok(false)`, it
    /// does not error. On a watcher-less desktop (stock GNOME, i3bar, dwm —
    /// every row of ADR 0141's "silently invisible" table) the probe therefore
    /// reported a host that was not there and
    /// [`tray_host_present`] returned `true`. The GATE DID NOT GATE.
    ///
    /// WHY NOT TEST THE PROBE ITSELF: it opens a session bus, so asserting
    /// "the probe returns `Err` here" would be asserting a fact about whichever
    /// desktop CI happens to run on — the flake class this repo documents. The
    /// fold is PURE, so both directions are testable everywhere, and the probe
    /// body is then a call to the thing under test rather than a copy of it.
    ///
    /// ⚠ THE MUTATIONS THIS IS WRITTEN AGAINST, both measured:
    ///
    ///   1. The fold IGNORING its argument (`fn host_answer_to_outcome(_owned:
    ///      bool) -> …` with the `if owned` test removed). Measured: this test
    ///      FAILS on clause (a) — `true` came back `Err`.
    ///   2. The probe body bypassing the fold and answering `Ok(())` whatever
    ///      the bus said — the shipped bug, in its type-correct form. Measured:
    ///      this test FAILS on the wiring pin below.
    ///
    /// Mutation 2 is why the pin is here and why it is not the whole test, and
    /// it was measured rather than reasoned: a test over the pure fold ALONE
    /// stayed GREEN through mutation 2, because the fold was right and the probe
    /// was ignoring it. A pure function nobody calls is the same shape as no
    /// function. So the pin reads this file's OWN source text and asserts the
    /// probe routes through the fold — the instrument `commands/update.rs`'s
    /// ordering pin uses, for the reason a comment is not a gate. It gates
    /// refactoring rather than behaviour, so it is the SECOND line of defence and
    /// the fold's own assertions are the first; comments are stripped before the
    /// search, because this module explains the trap in prose and an unstripped
    /// search finds the sentence and not the code.
    ///
    /// What neither mutation covers, stated plainly: no test on this host opens a
    /// session bus, so "the real probe answers `false` on a watcher-less desktop"
    /// remains unproven here. That is the honest limit of this test, and it is
    /// why the fix also makes the bug a TYPE error (see the probe's docs).
    ///
    /// Linux-gated, with the fold and the constant it names: the reason string is
    /// built FROM that constant, so an ungated test is `E0425` on macOS and
    /// Windows. The gate costs nothing that a non-Linux job could have used —
    /// there is no D-Bus session bus to probe there, so this test could only ever
    /// have checked the fold's arithmetic on a platform that never calls it.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_probe_preserves_structured_absence_and_legacy_gate_behavior() {
        // (a) A WATCHER IS PRESENT: `Ok(())` is the only thing
        //     [`tray_host_present`] believes as "a watcher owns its bus name".
        assert_eq!(
            host_answer_to_outcome(true),
            Ok(()),
            "a name with an owner must read as present"
        );
        // (b) THE WATCHER IS ABSENT. `NameHasOwner` answers `Ok(false)` here — it
        //     does NOT error — so the fold has to turn it into `Err` by hand.
        //     `Err` is the arm [`tray_host_present`] already routes to `false`,
        //     which is why absence needs no new shape in that table.
        let absent = host_answer_to_outcome(false);
        assert!(
            absent.is_err(),
            "an unowned watcher name must NOT read as present — got {absent:?}"
        );
        // (c) The reason is a sentence a user or a log reader can act on, and it
        //     names the bus name. Not asserted for its exact wording, only for
        //     being the one this module means.
        let reason = absent.unwrap_err();
        assert!(
            reason.contains(STATUS_NOTIFIER_WATCHER_NAME),
            "the refusal should name the bus name it asked about, got {reason:?}"
        );
        // (d) AND THE FOLD REACHES THE GATE: an absence answer must land in the
        //     same `false` as a refused call. This is the end-to-end half — the
        //     fold alone could be right while the probe's `?` routed it somewhere
        //     else.
        assert!(
            !tray_host_present(true, Some(host_answer_to_outcome(false))),
            "an unowned watcher name must fail closed at the gate"
        );
        assert!(
            tray_host_present(true, Some(host_answer_to_outcome(true))),
            "an owned watcher name must pass the gate"
        );

        // (e) THE WIRING PIN. The probe binds and returns the structural boolean;
        //     classification happens in `install`, not inside the D-Bus body.
        let body = item_body(
            strip_comments(include_str!("tray.rs"))
                .split("mod tests")
                .next()
                .unwrap_or_default(),
            "fn probe_status_notifier_host()",
        );
        assert!(
            !body.is_empty(),
            "the pin found no `fn probe_status_notifier_host()` — the slice is \
             broken, and an empty body would make every assertion below vacuous"
        );
        let code = strip_comments(&body);
        assert!(
            code.contains("Ok(owned)"),
            "the probe must return the bound boolean as `Ok(owned)` without discarding it. Body was:\n{body}"
        );
        assert!(
            code.contains("let owned = proxy"),
            "the probe must BIND the bool it is given (`let owned = proxy…`) \
             before folding it"
        );
        assert!(
            !code.contains(".map(|_| ())"),
            "the probe must not discard `name_has_owner`'s answer with \
             `.map(|_| ())` — `Ok(())` from that call means \"the D-Bus call \
             worked\", not \"a watcher owns the name\""
        );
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
        let code = strip_comments(source);

        let menu_body = item_body(&code, "fn build_menu_for<M: tauri::Manager<tauri::Wry>>(");
        assert!(
            !menu_body.is_empty(),
            "the menu-item anchor must be non-empty"
        );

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

        // (b) Left-click does NOT open the menu. The restore is NOT what this
        //     flag buys — macOS delivers `Click{Left, Up}` through
        //     `send_mouse_event` either way — what it buys is the doubled menu:
        //     a nested `performClick` on macOS, a second menu over a restored
        //     window on Windows.
        let install_body = item_body(&code, "fn build_tray<M: tauri::Manager<tauri::Wry>>(");
        assert!(
            !install_body.is_empty(),
            "the raw builder anchor must be non-empty"
        );
        let guarded_body = item_body(
            &code,
            "pub(crate) fn build_tray_guarded<M: tauri::Manager<tauri::Wry>>(",
        );
        assert!(
            !guarded_body.is_empty() && guarded_body.contains("build_tray(manager)"),
            "the guarded wrapper must call the one raw builder"
        );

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

    /// THE WATCHER GATE MUST NOT RUN ON macOS OR WINDOWS, pinned against this
    /// file's own text — because the failure is silent and no test can reach it.
    ///
    /// On those two platforms `cfg!(target_os = "linux")` is `false`, the probe
    /// sibling returns `None` (there is no D-Bus session bus), and
    /// [`tray_host_present`]'s `(false, _)` arm is `false` BY DESIGN — so an
    /// UNGATED gate returned before construction on every macOS and Windows launch:
    /// no icon, no restore click, no Quit item, on the two platforms that HAVE a
    /// tray and need no probe for one.
    ///
    /// ⚠ WHY A SOURCE PIN AND NOT A TEST. `install` takes an `&App`, and a second
    /// `generate_context!()` is a LINK error against `embed_plist`'s
    /// `#[no_mangle] static _EMBED_INFO_PLIST` (the module docs record it), so
    /// there is no `App` to call it with on any host — the same limit that keeps
    /// "no panic on the failure paths" a reading rather than a test. The DECISION
    /// function underneath IS tested
    /// (`tray_host_present_is_fail_closed_over_all_four_shapes`); what is pinned
    /// here is that the gate is SCOPED to Linux, which is the half a test cannot
    /// reach.
    ///
    /// The mutation that reddens it: dropping the `if cfg!(target_os = "linux")`
    /// and handing `cfg!(target_os = "linux")` to `tray_host_present` again — the
    /// shipped shape.
    #[test]
    fn the_watcher_gate_is_scoped_to_linux_and_cannot_skip_a_macos_or_windows_tray() {
        let source = include_str!("tray.rs");
        let code = strip_comments(source);
        let install = item_body(&code, "pub fn install(app: &App)");
        assert!(
            !install.is_empty(),
            "the pin found no `pub fn install(app: &App)` — an empty slice would \
             make every assertion in this test vacuous"
        );

        // (a) THE GATE IS CONDITIONAL, and keyed on the platform.
        assert!(
            install.contains("if cfg!(target_os = \"linux\")"),
            "`install`'s watcher gate must be gated on `cfg!(target_os = \"linux\")` \
             — ungated, `tray_host_present` answers `false` on macOS and Windows \
             (their probe sibling returns `None`) and `install` returns before \
             `build_tray_guarded(app)`, so neither platform ever gets an icon"
        );

        // (b) THE UNGATED CALL IS GONE. `tray_host_present` may still be called —
        //     it is the right decision function — but never with the platform as a
        //     bare `cfg!` argument, which is the shape that made the other two
        //     platforms decline.
        assert!(
            !install.contains("tray_host_present(cfg!(target_os"),
            "`install` must not hand `cfg!(target_os = \"linux\")` to \
             `tray_host_present` as the platform: on macOS and Windows that is \
             `false`, and the `(false, _)` arm is `false` by design, so the gate \
             would decline on the two platforms with a tray"
        );

        // (c) AND THE DECLINE IS STILL REACHABLE ON LINUX, which is the other half
        //     of the same bug: scoping the gate must not delete it. The decline
        //     path returns `Ok(())` WITHOUT building — there is no icon to build
        //     on a watcher-less desktop.
        let decline_at = install
            .find("return Ok(())")
            .expect("the Linux decline branch must still return `Ok(())` early");
        let build_at = install
            .find("build_tray_guarded(app)")
            .expect("`install` must still call `build_tray_guarded(app)` for the tray itself");
        assert!(
            decline_at < build_at,
            "the decline must return before the build, got decline at {decline_at} \
             and build at {build_at}"
        );

        // (d) THE DECISION FUNCTION UNDERNEATH STILL FAILS CLOSED. (a)–(c) pin only
        //     the WIRING; scoping the gate must not have quietly turned
        //     `tray_host_present` into a `true`.
        assert!(
            tray_host_present(true, Some(Ok(()))),
            "Linux with a watcher must still pass the gate"
        );
        assert!(
            !tray_host_present(true, Some(Err("session bus refused".into()))),
            "Linux with a refused probe must still fail closed"
        );
        assert!(
            !tray_host_present(false, Some(Ok(()))),
            "a non-Linux build must still not be able to claim a probe answer"
        );
    }

    /// THE MENU LABEL MUST FOLLOW THE WINDOW ON EVERY PATH THAT MOVES IT, not only
    /// on the Show/Hide item.
    ///
    /// THE BUG THIS IS WRITTEN AGAINST: `restore_window` — a left click on the icon
    /// — changed the window's visibility and never wrote the label, so the item
    /// kept saying "Show window" over a window that was already up. Selecting it
    /// then HID the window: the label did not merely go stale, it INVERTED the
    /// action.
    ///
    /// ⚠ WHAT THIS PROVES AND WHAT IT DOES NOT, before anyone reads more into it
    /// than it carries. There is no `App` and no tray in this repository's checks,
    /// so no test here can observe a label a user reads. The PURE half
    /// ([`toggle_label_for`]) is tested for real, on every host. The wiring is
    /// pinned against this file's own text — the instrument
    /// `the_close_to_tray_seam_pins_its_completed_contract` uses — because a
    /// comment is not a gate.
    ///
    /// ⚠ AND THE CLOSE PATH IS NOT IN THIS TEST, on a measured reason rather than
    /// an omission. `handle_close_requested` is generic over the runtime because
    /// tauri's `CloseRequestApi` is NOT generic, while the tray's menu is
    /// `Wry`-shaped all the way down, so no handle can cross into the label
    /// writer from there. That is recorded at [`hide_to_tray`]; the close path's
    /// label is a KNOWN GAP, not a pin that quietly dropped it.
    #[test]
    fn every_path_that_moves_the_window_moves_the_label_with_it() {
        // THE PURE HALF, first and for real: one function decides the label, and it
        // decides it from the state the NEXT click will find.
        assert_eq!(toggle_label_for(true), "Hide window");
        assert_eq!(toggle_label_for(false), "Show window");

        let source = include_str!("tray.rs");
        let code = strip_comments(source);

        // (a) A LEFT CLICK RESTORES AND THEN LABELS. The order matters in the other
        //     direction too: the label is written AFTER the raise and OUTSIDE its
        //     `match`, so a REFUSED raise still labels rather than leaving the item
        //     claiming "Show window" over a window that is up.
        let restore = item_body(&code, "fn restore_window(app: &AppHandle)");
        assert!(
            !restore.is_empty(),
            "the pin found no `fn restore_window(app: &AppHandle)` — an empty slice \
             would make every assertion in this test vacuous"
        );
        let raise_at = restore
            .find("raise_attention_window")
            .expect("`restore_window` must still raise through `raise_attention_window`");
        let label_at = restore.find("set_toggle_label(app, true)").expect(
            "`restore_window` must label the item after restoring it — a click \
                 that leaves the label reading \"Show window\" over a visible \
                 window makes the NEXT click hide it",
        );
        assert!(
            raise_at < label_at,
            "the label must be written after the raise, got raise at {raise_at} and \
             label at {label_at}"
        );

        // (b) ONE FUNCTION WRITES IT, and it is called from each path in this file
        //     that moves the window: the menu toggle and the left-click restore.
        //     Counted in CALL SHAPE, with the definition excluded — a definition is
        //     not a call.
        // ⚠ SCOPED TO THE PRODUCTION HALF. `item_body`'s slice for the LAST
        // top-level item runs to END OF FILE, and a line count over the whole file
        // reads this test module's own prose too — measured at 7, where the two
        // real calls are 2. Splitting at `mod tests` is what makes the count mean
        // what it says.
        let production = code
            .split("mod tests")
            .next()
            .expect("`mod tests` must exist for the production-half slice");
        let calls = production
            .lines()
            .filter(|line| {
                line.contains("set_toggle_label(")
                    && !line.trim_start().starts_with("fn set_toggle_label(")
            })
            .count();
        assert_eq!(
            calls, 2,
            "expected TWO `set_toggle_label(..)` CALLS in this file — the menu \
             toggle and the left-click restore; got {calls}. A missing one is a \
             stale label, and a stale label inverts the item's action."
        );

        // (c) AND THE LABEL REACHES THE ITEM. `set_toggle_label` must still look the
        //     tray up by id and hand it a rebuilt menu — tauri exposes `set_menu`
        //     and no getter, so there is no other route to the item.
        let setter = item_body(&code, "fn set_toggle_label(app: &AppHandle");
        assert!(
            !setter.is_empty(),
            "the label setter anchor must be non-empty"
        );
        assert!(
            setter.contains("tray_by_id(TRAY_ID)") && setter.contains("set_menu(Some(menu))"),
            "`set_toggle_label` must rebuild the menu and re-assign it through \
             `tray_by_id(TRAY_ID)` + `set_menu`"
        );
    }

    /// The seam's CONTRACT, pinned against this file's own text — now the
    /// COMPLETED contract, after the stub was filled in.
    ///
    /// ⚠ THIS TEST CHANGED WHEN THE SEAM WAS FILLED IN, and that is a decision
    /// rather than a regression. The same pin used to assert the OPPOSITE pair: the
    /// body must NOT call `load_settings` yet, and a stub marker had to still be
    /// present. Both of those became false the moment the real read was installed,
    /// which is exactly what the task was for — a pin that pinned the stub's absence
    /// would have reddened a correct implementation. What survives is the invariant
    /// the pin was always FOR: the read is `load_settings(&config_dir)
    /// .close_to_tray`, in the body and not in a comment, and nothing is left behind
    /// to advertise a hide path that does not work.
    ///
    /// ⚠ The marker's NAME is spelled out only in the assertion below (and built
    /// there by concatenation), never as a plain literal anywhere else in this file:
    /// the assertion searches the RAW source for it, so a prose mention in a doc
    /// block would satisfy that search and turn the assertion into a tautology.
    /// (Measured — the first draft of this test named the marker in its own doc
    /// comment and reddened on a perfectly correct body.)
    ///
    /// ⚠ DELIBERATELY STILL not an assertion that the body returns anything. The
    /// value depends on a file on disk, and this module has no `App` to test it
    /// against — `close_action`'s table is the place the DECISION is pinned, and
    /// `Settings::close_to_tray`'s defaulting is pinned in
    /// `config/settings_types.rs`. What can be pinned here is that the WIRING is the
    /// one expression, which is what a rewrite would break.
    #[test]
    fn the_close_to_tray_seam_pins_its_completed_contract() {
        let source = include_str!("tray.rs");
        // COMMENTS STRIPPED, `//` AND `///` BOTH — the instrument
        // `build_menu_keeps_quit_a_plain_item_…` uses, because this module's prose
        // names the seam many times over and searching the raw text finds the
        // SENTENCE about the seam rather than the seam. This is also what makes the
        // body assertion non-vacuous: a body whose `load_settings(…)` line were
        // commented out would not satisfy it.
        let code: String = source
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let body = item_body(&code, "fn close_to_tray_setting<");
        assert!(
            !body.is_empty(),
            "`close_to_tray_setting` must exist — it is the ONE place Close learns \
             whether the user wants to hide"
        );
        // THE REAL READ, in the comment-stripped BODY. This is the assertion that
        // used to be inverted: the stub was required to contain no live call, and
        // the completed seam is required to contain exactly this one.
        assert!(
            body.contains("crate::config::load_settings(&config_dir).close_to_tray"),
            "the seam's body must BE `crate::config::load_settings(&config_dir).close_to_tray`, \
             read from the managed `SessionManager`'s config dir — the same path \
             `commands::settings::get_settings` takes. Got: {body}"
        );
        // And it must come from the MANAGED state rather than re-deriving a config
        // dir. `dirs::config_dir().map(|p| p.join(\"archimedes\"))` already exists twice
        // in this tree (`lib.rs`'s setup path and one more), and a third copy is a
        // second source of truth for where `settings.json` lives: the settings page
        // writes through `SessionManager::config_dir()`, so a second derivation could
        // read a file nobody writes.
        assert!(
            body.contains(".state::<std::sync::Arc<crate::agent::SessionManager>>()"),
            "the config dir must come from the managed `SessionManager`, never a \
             re-derived `dirs::config_dir()` — the settings page writes through the \
             same manager, so a second derivation reads a different file"
        );
        assert!(
            !body.contains("dirs::config_dir"),
            "`dirs::config_dir()` must not reappear in the seam: the config dir is \
             managed state, and a second derivation of it can read a `settings.json` \
             that `save_settings` never writes"
        );
        // The seam must still DOCUMENT the read, in the doc block above the
        // signature — the body assertion above is the one that matters, but the
        // prose is what a reader reaches first, and the fail-closed reasoning only
        // lives there. The doc block sits immediately ABOVE the signature, so a
        // bounded look-back is the slice that holds it; `find` on the raw source,
        // anchored at the function's own name so the doc block of some OTHER item
        // cannot satisfy it.
        let seam_at = source
            .find("fn close_to_tray_setting<")
            .expect("the seam exists");
        let lookback = source
            .get(seam_at.saturating_sub(4096)..seam_at)
            .unwrap_or("");
        assert!(
            lookback.contains("load_settings(&config_dir).close_to_tray"),
            "the seam's doc block must still name the expression the body installs — \
             the reasoning about WHY the read is fresh at every close and why an \
             unreadable file fails closed lives only there"
        );
        // NO STUB MARKER LEFT BEHIND, asserted against the RAW source: the marker
        // lived in a `//` comment, which `code` has stripped, so searching `code`
        // for it would find nothing and the assertion would be hollow. Its absence
        // is now the claim — a marker surviving the commit that filled the seam in
        // would advertise an unfinished hide path to the next reader.
        //
        // ⚠ This literal is the ONLY occurrence of the marker's name in the file,
        // and it has to stay that way: the assertion scans the raw text, so a prose
        // mention anywhere else would satisfy it and make the assertion a tautology.
        const STUB_MARKER: &str = concat!("TODO(", "task-3", ")");
        assert!(
            !source.contains(STUB_MARKER),
            "the seam is FILLED IN, so no `{STUB_MARKER}` stub marker may survive it. \
             If you are reading this failure: that marker means \"this body is a \
             stub\", and a stub that outlives its task is the drift this pin exists \
             to prevent"
        );
    }

    /// Close must never look like a QUIT to the rest of the app, and must never
    /// route through the quit path. Pinned against this file's own text because
    /// the two ways to get this wrong are both one-word edits.
    ///
    /// (a) NO `RunEvent::Exit` on the hide path. ADR 0021's window-state plugin
    ///     saves geometry ONLY on `RunEvent::Exit`, so a hide that emitted it
    ///     would commit the hidden window's zero-size geometry over the real one —
    ///     and would run the quit flush and the Worker reap against a process that
    ///     is still alive and still taking prompts.
    /// (b) The close path is not [`quit_app`]. That is Task 1's tray-menu Quit, and
    ///     it is right for the menu and fatal for a close request: `app.exit(0)`
    ///     from a close handler quits the app on a click the user meant as
    ///     "hide this window".
    /// (c) `prevent_close()` comes BEFORE `hide()`. `on_close_requested`
    ///     (`tauri-runtime-wry-2.12.1/src/lib.rs`) signals the `CloseRequestApi`
    ///     channel and, unless it got `true`, drops the window out of the store —
    ///     so the reverse order is a race with a window that is already leaving.
    ///     ⚠ The two calls live in DIFFERENT functions by necessity: `hide()` needs
    ///     the window, `prevent_close()` needs the `CloseRequestApi`, and a
    ///     `RunEvent` arm has the latter but no window. This pin therefore reads
    ///     the ORDER across both, which is the only place the constraint can be
    ///     written down at all.
    /// (d) The `main`-only filter, or closing the app would hide a `fetch_content`
    ///     render webview.
    #[test]
    fn the_hide_path_never_emits_exit_and_never_takes_the_quit_path() {
        let source = include_str!("tray.rs");
        let code: String = source
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let handler = item_body(&code, "pub(crate) fn handle_close_requested<");
        assert!(
            !handler.is_empty()
                && handler
                    .contains("probe_outcome_from_handle(handle.tray_by_id(TRAY_ID).is_some())"),
            "the close gate must use the decision-time handle adapter"
        );
        let hide = item_body(&code, "pub(crate) fn hide_to_tray<");
        assert!(!hide.is_empty(), "the hide-path anchor must be non-empty");

        // (c) The refusal is real and it is in the hide path.
        assert!(
            hide.contains("api.prevent_close()"),
            "`hide_to_tray` must call `api.prevent_close()` — the close request has \
             to be REFUSED before the window hides, or tauri drops the window and \
             the app quits on a click the user meant as \"hide\""
        );
        assert!(
            hide.contains("window.hide()"),
            "`hide_to_tray` must actually hide the window"
        );
        // The order across the two bodies: the handler must refuse via `hide_to_tray`
        // (which refuses first), and must not hide on its own.
        assert!(
            handler.contains("hide_to_tray("),
            "`handle_close_requested` must route the hide through `hide_to_tray`, \
             which is the only place the `prevent_close`-then-`hide` order is held"
        );
        assert!(
            !handler.contains(".hide()"),
            "`handle_close_requested` must not hide the window itself — the order \
             would be lost"
        );
        // (a) The NEGATIVE check searches a CALL-shaped token, not the word `exit`
        //     bare: this test's own prose contains "Exit" and "exit", and a bare
        //     `contains` would find them — the vacuous-green trap this file's
        //     `PredefinedMenuItem` assertion already documents. `::` cannot appear
        //     in prose that is merely NAMING the variant.
        assert!(
            !handler.contains("RunEvent::Exit") && !hide.contains("RunEvent::Exit"),
            "the close path must not emit `RunEvent::Exit` — ADR 0021's window-state \
             plugin saves geometry only on that event, so a hide would commit the \
             hidden window's geometry over the real one and run the quit teardown \
             against a live process"
        );
        // (b) Not the quit path, in either direction.
        assert!(
            !handler.contains("quit_app(") && !hide.contains("quit_app("),
            "the close path must not route through `quit_app` — `app.exit(0)` from \
             a close handler quits the app on a click the user meant as \"hide\""
        );
        assert!(
            !handler.contains(".exit(") && !hide.contains(".exit("),
            "the close path must not exit the event loop — a hide is not a quit"
        );
        // (d) The label filter.
        assert!(
            handler.contains("label != \"main\""),
            "`handle_close_requested` must ignore every label but `main` — the tray \
             stands in for the main window, and hiding a `fetch_content` render \
             webview would be a bug"
        );
        // (a') The setting is read through the SEAM, never inline in this scope.
        //      The reason it was routed through a named function has changed — the
        //      field exists now, so a direct read here WOULD compile — but the
        //      reason it stays routed has not: the read is one of two things this
        //      handler does (the other is the tray probe), and keeping each behind a
        //      named function is what lets the decision table be tested with no
        //      `App` at all.
        assert!(
            handler.contains("close_to_tray_setting("),
            "`handle_close_requested` must read the setting through \
             `close_to_tray_setting`, the one place Close learns whether to hide"
        );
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
        // softened pixel (measured on the shipped asset: (17, 12) is alpha 134,
        // not 255). The first fully-opaque pixel is on the stroke by definition,
        // and at full alpha the premultiplied RGB equals the source RGB, so the
        // whiteness check is only meaningful there.
        let stroke = alpha
            .iter()
            .position(|a| *a == 255)
            .expect("the glyph has at least one fully-opaque pixel");
        // 14, measured on THIS asset. It has moved three times, and each earlier
        // figure was a fact about a DIFFERENT image: 11 was the pixel-art
        // placeholder's blob, 22 was the `a` at the "ar"'s own font size (scale
        // 0.098806), and 14 is the `a` at the scale `ArchimedesLogo.tsx` SHIPS
        // (0.145315, matched to Fulcrum's "f" — see that file for why the HEIGHT
        // won over the point size). A taller glyph starts further left, so the
        // topmost opaque pixel moves with it, which is what makes this column a
        // useful pin rather than a constant to paste.
        //
        // ⚠ It is a pin on the FILE, not on the recipe: regenerating from the
        // recorded command lands the first fully-opaque pixel in column 19, not 14
        // (see the `TRAY_ICON_PNG` header). The band tolerances below are wide
        // enough for that; this equality is not, and is not meant to be — it exists
        // to say which glyph shipped.
        assert_eq!(stroke % 36, 14, "the topmost opaque pixel is on the mark");
        let stroke_px = &rgba[stroke * 4..stroke * 4 + 4];
        assert_eq!(stroke_px[3], 255, "the glyph's stroke must be opaque");
        assert!(
            stroke_px[0] > 200 && stroke_px[1] > 200 && stroke_px[2] > 200,
            "the glyph must be WHITE at full alpha (a template mask reads alpha, \
             and macOS inverts it against the menu bar)"
        );

        // Two DIFFERENT coverages on the `-resize 32x` asset (22x26+7+5, height-
        // matched pixel-for-pixel to Fulcrum's 13x26+11+5 `f` mark):
        //   * MEAN ALPHA over the canvas: 0.1650 (~16.5 % inked weight)
        //   * fraction of pixels with ANY alpha: 0.2670 (~26.7 % anti-aliased footprint)
        let mean_alpha = alpha.iter().map(|a| *a as f64).sum::<f64>() / (36.0 * 36.0 * 255.0);
        assert!(
            (0.14..0.19).contains(&mean_alpha),
            "the canvas's mean alpha should be ~0.165 (measured for the 26 px-tall \
             Tenor Sans \"a\" matched to Fulcrum's \"f\"), found {mean_alpha:.4}"
        );
        let inked = alpha.iter().filter(|a| **a > 0).count();
        let fraction = inked as f64 / (36.0 * 36.0);
        assert!(
            (0.22..0.31).contains(&fraction),
            "the glyph's anti-aliased footprint should be ~26.7 % of the canvas, \
             found {fraction:.3}"
        );

        // The mark sits INSIDE the canvas with a transparent margin all round
        // (inked bbox `22x26+7+5`: 7 columns clear left/right, 5 rows clear top/bottom).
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
