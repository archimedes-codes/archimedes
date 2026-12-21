---
status: current
last-verified: 2026-12-20
verified-by: >-
  Three researcher angles plus main-agent source inspection at HEAD 069af2ad;
  local Rust sources and official platform documentation, 2026-12-20
task: tsk_8e568eae-6dc2-41d9-b35c-8417b93b3d92
---

# Tray presence after launch: what can be detected, and what can act on it

**Settled question.** What can detect a tray that appears or disappears after launch, which decisions can safely consume that detection, and what evidence supports each invalidation strategy?

**Scope.** Read-only research at `069af2ad9129fec78be3296d9fdba5988dbdc770` in `archimedes-tray-presence-reprobe`. This report does not choose or implement a design. Runtime tray behavior was not exercised on a desktop; platform conclusions are source-read unless explicitly marked otherwise.

## Executive Summary

The current code caches an **install outcome**, not a live tray-presence answer. On Linux, a missing StatusNotifier watcher at install records `InstallOutcome::Declined` and returns before constructing a tray (`src-tauri/src/commands/tray.rs:231-263`). Later close and autostart decisions read that cached value; neither re-runs the D-Bus probe (`src-tauri/src/commands/tray.rs:871-879`, `src-tauri/src/commands/autostart_launch.rs:277-293`).

A watcher probe alone therefore cannot recover the late-appearance case: if install declined before `build(app)`, there is no tray service to recover. The pinned `ksni` backend can re-register after a watcher returns, but only after its tray service was spawned (`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/ksni-0.3.8/src/service.rs:89-175`). The app’s early decline prevents that spawn.

There is also a second stale-state direction. `tray_present` is a pure match over `InstallOutcome::Built`; it does not inspect a live resource or desktop state (`src-tauri/src/commands/tray.rs:681-704`). A cached `Built` can still authorize a hide after the tray disappears. The card’s blanket statement that disappearance is always in the “safe direction” is consequently **not established by this code**.

No cited platform API provides a universal event meaning “the icon is now actually painted on screen.” Linux watcher/D-Bus signals, macOS `NSStatusItem.isVisible`, and Windows notification-area APIs observe weaker protocol or requested states. A sound follow-up must separate **watcher availability**, **Tauri tray-handle existence**, and **user-visible rendering**, and must define what recovery does when install declined.

## Findings

### 1. What the current code actually caches and consumes

**Verified facts at this HEAD**

- `commands::tray::install` is called once from `setup()` at `src-tauri/src/lib.rs:967-979`; `apply_login_launch` runs afterward at `src-tauri/src/lib.rs:1026-1038`.
- On Linux, `install` calls `tray_host_present(true, status_notifier_host_probe())` at `src-tauri/src/commands/tray.rs:244-248`. The probe opens a session-bus connection and calls `NameHasOwner` for `org.kde.StatusNotifierWatcher` (`src-tauri/src/commands/tray.rs:1005-1057`).
- If the host gate is false, `install` writes `InstallOutcome::Declined` and returns before `build(app)` (`src-tauri/src/commands/tray.rs:249-263`). Otherwise it records `Built` or `Failed` at `src-tauri/src/commands/tray.rs:266-285`.
- `INSTALL_OUTCOME` is a `thread_local` `RefCell<Option<InstallOutcome>>` (`src-tauri/src/commands/tray.rs:603-616`). Its comment expects writer and reader on the event-loop thread. `tray_install_outcome()` only clones that value (`src-tauri/src/commands/tray.rs:645-648`); it does not probe.
- `tray_present` returns true for `Some(InstallOutcome::Built)` and false for the other shapes on both platform data values (`src-tauri/src/commands/tray.rs:681-704`). Despite comments describing a managed-resource lookup, the function contains no `tray_by_id` lookup or live desktop query.
- The close path re-derives `ProbeOutcome` from the cached install result at `src-tauri/src/commands/tray.rs:871-879`. `close_action` hides only for setting-on plus `ProbeOutcome::Present`; absent and failed outcomes quit (`src-tauri/src/commands/tray.rs:718-737`).
- The autostart path uses the cached result in `marker_present && setting_on && platform_ok && tray_present` (`src-tauri/src/commands/autostart_launch.rs:66-72,277-293`). `platform_ok` is true only on macOS and Windows (`src-tauri/src/commands/autostart_launch.rs:98-105`). A false conjunction returns without calling `hide()`; it does **not** explicitly call `show()` (`src-tauri/src/commands/autostart_launch.rs:289-306`).

**Source-level consumer census (not an executed-test count)**

Using tracked Rust sources at HEAD `069af2ad`, excluding declarations, comments, and the test module beginning at `src-tauri/src/commands/tray.rs:1163`:

| Symbol | Production call sites | Test call sites |
|---|---:|---:|
| `status_notifier_host_probe` | 1 (`tray.rs:245`) | 0 |
| `probe_status_notifier_host` | 1 (`tray.rs:1009`) | 0 |
| `tray_install_outcome` | 2 (`tray.rs:879`, `autostart_launch.rs:286`) | 0 |
| `tray_present` | 2 (`tray.rs:772`, `autostart_launch.rs:279`) | 9 |
| `ProbeOutcome::from_install` | 1 (`tray.rs:879`) | 11 |

The two `tray_present` production calls are the autostart gate and the internal `ProbeOutcome::from_install` fold; they are not two independent live probes. `tray_host_present` has one production call and ten test calls. These counts are lexical source counts, not claims about tests executed on a particular OS.

**Source pins**

There are **six executable** `include_str!("tray.rs")` macros, all in the tray test module (`src-tauri/src/commands/tray.rs:1369,1401,1687,1778,1924,2033`). A raw grep prints seven lines because `src-tauri/src/lib.rs:1207` is a comment mentioning the macro. `every_path_that_moves_the_window_moves_the_label_with_it` counts exactly two production `set_toggle_label` calls (`src-tauri/src/commands/tray.rs:1778-1830`); the production calls are at `tray.rs:483` and `tray.rs:519`. These pins are constraints to account for in a change, not evidence that every possible re-probe necessarily breaks them.

### 2. Late appearance and disappearance have different consequences

**Late watcher on Linux.** If no watcher owns the bus name during install, the code records `Declined` and never builds a tray. A later watcher appearance does not rewrite that cache. Close continues to quit, and the autostart path cannot hide on Linux anyway because `hidden_launch_supported()` is false. Detecting the watcher later is useful only if the follow-up also defines tray construction/recovery or explicitly records why detection is too late to change a hide decision.

**Cached `Built` after disappearance.** `tray_present` remains true because the cache still says `Built`. The close path can therefore choose `Hide` after the watcher or native icon is no longer usable; the close path has no equivalent Linux platform gate. The autostart path can likewise hide on macOS/Windows when its other three conjuncts hold. This is a source-derived possibility, not a runtime-observed disappearance.

**Recovery doors are not a proof of safety.** macOS has a `RunEvent::Reopen` arm (`src-tauri/src/lib.rs:1183-1227`), and second-instance launch reveals through `reveal_on_second_launch` (`src-tauri/src/commands/autostart_launch.rs:309-338`). The window-state plugin can independently show a window based on saved visibility (`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tauri-plugin-window-state-2.4.0/src/lib.rs:179-265`). Those facts do not prove that every hide is recoverable, especially on Windows or when the plugin’s ordering is uncertain.

### 3. Linux API evidence: watcher state is not painted visibility

The freedesktop StatusNotifierItem specification defines separate **StatusNotifierItem**, **StatusNotifierWatcher**, and **StatusNotifierHost** roles. The watcher tracks registered items and emits registration/unregistration signals; the host performs graphical representation. `RegisteredStatusNotifierItems` describes services running on the session bus at call time, and `StatusNotifierItemRegistered` / `StatusNotifierItemUnregistered` describe protocol events. It does not guarantee that a host painted the icon. The specification is marked **DRAFT**. Sources:

- [Status Notifier Item Specification — StatusNotifierWatcher](https://specifications.freedesktop.org/status-notifier-item/latest/status-notifier-watcher.html)
- [Status Notifier Item Specification — Basic Design](https://specifications.freedesktop.org/status-notifier-item/latest/basic-design.html)
- [Status Notifier Item Specification — StatusNotifierHost](https://specifications.freedesktop.org/status-notifier-item/latest/status-notifier-host.html)

The D-Bus specification defines `NameOwnerChanged(name, old_owner, new_owner)` as a notification that a bus name’s owner changed. It can detect watcher name appearance, disappearance, or replacement, but it does not establish SNI registration or rendering. Source: [D-Bus Specification](https://dbus.freedesktop.org/doc/dbus-specification.html).

The pinned `ksni 0.3.8` implementation subscribes to `NameOwnerChanged` for `org.kde.StatusNotifierWatcher` and attempts `register_status_notifier_item` when a new owner appears (`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/ksni-0.3.8/src/service.rs:132-175`). That is useful recovery machinery, but it is inside an already-spawned tray service. `assume_sni_available` defaults to false and is what permits a missing watcher to be treated as a soft, later-recoverable condition (`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/ksni-0.3.8/src/lib.rs:594-613`). The current `tray-icon 0.25.1` KSNI adapter calls `.spawn()` without enabling that option (`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tray-icon-0.25.1/src/platform_impl/ksni/mod.rs:29-44`). The app’s own early `Declined` return is the decisive blocker.

The spec also warns that when no host is registered, items should fall back to the legacy Freedesktop System tray protocol. Thus a single watcher-name answer is not a universal answer for every Linux desktop. Source: [StatusNotifierWatcher specification](https://specifications.freedesktop.org/status-notifier-item/latest/status-notifier-watcher.html).

### 4. macOS and Windows API evidence

**macOS.** Apple documents `NSStatusItem.isVisible` as observable with key-value observation when the user removes an item and when visibility changes. Apple also explicitly says the property returns `true` even when the item is temporarily hidden due to insufficient menu-bar space, and that `autosaveName` can persist/restore visibility. This makes KVO a possible per-item signal for some changes, not a universal painted-visibility event. Sources:

- [Apple Developer — NSStatusItem.isVisible](https://developer.apple.com/documentation/appkit/nsstatusitem/isvisible)
- [Apple Developer — NSStatusItem.Behavior.removalAllowed](https://developer.apple.com/documentation/appkit/nsstatusitem/behavior-swift.struct/removalallowed)
- [Apple Developer — NSStatusItem.autosaveName](https://developer.apple.com/documentation/appkit/nsstatusitem/autosavename-swift.property)

**Windows.** Microsoft documents `NIM_ADD` as an add operation, not a visual-visibility guarantee. On Windows 7 and later, a newly added icon is placed in overflow by default; overflow icons are active but not visible in the notification area. `Shell_NotifyIconGetRect` gets a bounding rectangle, but the cited API does not establish that the icon is visible rather than hidden in overflow. `TaskbarCreated` concerns taskbar/shell recreation, not ordinary per-icon appearance or user-controlled hiding. Sources:

- [Microsoft — Notifications and the Notification Area](https://learn.microsoft.com/en-us/windows/win32/shell/notification-area)
- [Microsoft — Shell_NotifyIconGetRect](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shell_notifyicongetrect)
- [Microsoft — The Taskbar](https://learn.microsoft.com/en-us/windows/win32/shell/taskbar)

**Tauri’s own API does not fill the gap.** Tauri 2.12.2’s `TrayIconEvent` exposes mouse events, not created/removed/visible-changed events (`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tauri-2.12.2/src/tray/mod.rs:62-100`). `TrayIcon` is reference-counted and removed when the last instance is dropped (`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tray-icon-0.25.1/src/lib.rs:388-395`). `tray_by_id` looks in Tauri’s resource table, not at native visual state (`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tauri-2.12.2/src/app.rs:846-865`). On the pinned Linux KSNI backend, `set_visible` changes `ksni::Status::Active`/`Passive`, rather than proving unregistration (`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tray-icon-0.25.1/src/platform_impl/ksni/mod.rs:96-103`).

### 5. Invalidation strategies: what each can and cannot establish

These are evidence-based comparisons, not an approved design.

| Strategy | What it can observe or change | Important limits and risks |
|---|---|---|
| Re-probe on close / `hide_to_tray` | Can refresh the answer immediately before a future close decision, if the probe is live and the decision uses it. | It cannot change an already-computed login decision. On Linux it cannot create an icon that install declined to build. Blocking D-Bus work in the close path needs event-loop/thread analysis, and `prevent_close()` must remain before `hide()` (`src-tauri/src/commands/tray.rs:912-927`). |
| Timer / polling | Can eventually sample watcher or platform state and can support recovery if recovery is separately implemented. | It does not prove continuous visibility or painted rendering. A worker-thread result cannot update the event-loop thread’s `thread_local` cache; delayed results need sequencing. It can compete with queued window show/hide operations if it has side effects. |
| One transient retry | Can cover a narrow startup race if retried before the relevant decision. | It does not cover arbitrary later appearance/disappearance and can mask a persistent absence. Retrying construction is a state-changing operation, not just a read-only probe. |
| Event-based watcher/SNI subscription | On Linux, can observe watcher name ownership and SNI registration/unregistration; an initial snapshot is needed to avoid missing earlier transitions. | It does not observe painted visibility and is not a universal cross-platform mechanism. macOS and Windows need their own native mechanisms. The pinned `ksni` recovery still requires a spawned tray service. |

A delayed probe that only recomputes a value cannot retroactively change an already-returned `CloseAction` or login conjunction. A delayed operation that builds a tray, changes the cache, or moves the window can race later native operations. There is no generation/epoch/cancellation guard in `INSTALL_OUTCOME` (`src-tauri/src/commands/tray.rs:603-616`). The current tree has no delayed re-probe, so this race is a **conditional inference**, not an observed defect.

### 6. Lifecycle and test constraints

- The app itself records that the window-state plugin’s reveal and the login hide are not guaranteed to be ordered (`src-tauri/src/lib.rs:1110-1116`; `src-tauri/src/commands/autostart_launch.rs:212-222`). The plugin’s `restore_state` chooses `should_show` from saved `state.visible` and conditionally calls `show()`/`set_focus()` (`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tauri-plugin-window-state-2.4.0/src/lib.rs:179-265`).
- `INSTALL_OUTCOME` is thread-local (`src-tauri/src/commands/tray.rs:603-616`). A probe on another thread reads/writes a different instance unless the design explicitly moves state to shared managed state.
- `hide_to_tray` calls `api.prevent_close()` before `window.hide()` (`src-tauri/src/commands/tray.rs:912-927`). A delayed probe cannot retroactively refuse a close that has already proceeded.
- Existing tests cover pure decision tables and source wiring, not actual tray/window runtime behavior. ADR 0141 explicitly says no test asserts that the app hides (`docs/decisions/0141-a-tray-icon-restores-on-a-left-click-and-close-hides-to-it-only-when-a-tray-is-provably-there.md:612-625`). The current worktree’s tests were not run for this research report.

## Evidence and credibility

The highest-credibility evidence used here is the pinned local Rust source for Tauri `2.12.2`, `tray-icon` `0.25.1`, `ksni` `0.3.8`, `zbus` `5.19.0`, and `tauri-plugin-window-state` `2.4.0` (`Cargo.lock` at this HEAD), together with official freedesktop, D-Bus, Apple, and Microsoft documentation. Local source citations above identify the exact file and line range. Web documentation describes platform contracts, but no web source was treated as proof of behavior on a particular desktop or OS version.

The earlier `docs/research/tray-presence-feasibility.md` is useful historical groundwork but is not current evidence for this question. It was written at `fc160cf9` on 2026-12-11; the current tree has a direct `tray-icon` KSNI dependency (`src-tauri/Cargo.toml:307-357`) and `ksni 0.3.8` in `Cargo.lock`. Its older dependency and recommendation statements must be re-measured before reuse.

## Unresolved Contradictions and Corrections

1. **Card claim vs code: disappearance is not always safe.** The card says a tray disappearing after a successful probe takes the safe direction. The code instead keeps `InstallOutcome::Built` and can choose `Hide` (`src-tauri/src/commands/tray.rs:681-704,871-883`). Actual recovery depends on platform and other reveal paths; it is not guaranteed by this cache.
2. **Card claim vs code: a false autostart gate “shows” the window.** `apply_login_launch` returns without calling `hide()` and does not call `show()` (`src-tauri/src/commands/autostart_launch.rs:289-306`). Visibility can also be affected by the window-state plugin, so the code does not support an unconditional “shows the window” statement.
3. **Comment vs implementation: presence is not a live managed lookup.** Comments near `tray_present` describe a managed-resource lookup, but the function is only a match over the cached enum (`src-tauri/src/commands/tray.rs:659-704`). The actual `tray_by_id` lookup is in `set_toggle_label` (`src-tauri/src/commands/tray.rs:555-571`).
4. **Comment vs implementation: close re-probes.** The comment at `src-tauri/src/commands/tray.rs:797-800` says the tray is re-probed; the adjacent implementation comment and code explicitly say the install outcome is re-derived, not re-probed (`src-tauri/src/commands/tray.rs:871-879`).
5. **Older report vs current dependency graph.** The 2026-12-11 feasibility report’s statements about the absence of KSNI are stale at the current HEAD. Current source and lockfile include KSNI; its recovery behavior must be evaluated with the app’s early-decline gate.

## Gaps

- **Semantics are undecided:** “present” could mean watcher available, Tauri handle registered, SNI item registered, or actually visible to the user. These are different answers, and the hide policy must say which one it requires.
- **Recovery after an early Linux decline is undecided:** a later watcher signal can be detected without a tray existing. A follow-up must either define safe tray construction/recovery or explicitly record why detection is too late to change a decision; a probe alone does not satisfy the card’s done-when.
- **Runtime verification is absent:** no tray daemon, macOS host, Windows host, or compositor was driven. Actual appearance, disappearance, overflow behavior, menu-bar space behavior, and hide/show ordering remain unmeasured.
- **Platform coverage is incomplete:** Linux watcher naming and host fallback vary; macOS KVO and Windows notification-area APIs do not provide a universal rendered-visibility signal. Pinned-version native behavior needs targeted validation.
- **Ordering and state ownership need design decisions:** worker-thread probes versus the thread-local cache, delayed-result sequencing, and interaction with the window-state plugin’s queued reveal are not settled.
- **Next step:** plan a design that separates detection from tray recovery and defines a fail-closed hide policy for both stale absence and stale presence; do not start with “add another probe.”
