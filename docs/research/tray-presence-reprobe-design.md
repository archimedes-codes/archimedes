---
status: current
last-verified: 2026-12-20
verified-by: approved design discussion plus pinned-source grounding, 2026-12-20
task: tsk_8e568eae-6dc2-41d9-b35c-8417b93b3d92
---

# Tray presence re-probe design

**Settled question.** How should Archimedes detect a tray that appears after launch, and which later decisions may use that detection?

## Settled terminology

- **Tray handle:** `AppHandle::tray_by_id(TRAY_ID)` returning a Tauri resource-table handle. This is the agreed proxy for presence in a hide decision. It does **not** prove that the native icon is painted or visible to the user.
- **Watcher availability:** ownership of the supported StatusNotifier watcher name on the Linux session bus. This is a D-Bus protocol state, not a rendering guarantee.
- **Install outcome:** the record of what the initial tray installation attempted. It remains useful for diagnostics, but it is not the presence answer.
- **Hide gate:** the close-to-tray setting is enabled **and** a tray handle exists at decision time. A missing handle or an unconfirmed decision means do not hide.

## Approved approach

1. **Keep the initial install path.** On Linux, the existing startup probe still builds the tray when a watcher is available. When the watcher is absent, the app records the decline and starts an app-owned watcher subscription instead of leaving the process permanently unable to recover.
2. **Detect watcher appearance.** Subscribe to `NameOwnerChanged` for the existing supported watcher name on the session bus, with an initial ownership snapshot so transitions that occurred before subscription are not mistaken for a permanent absence.
3. **Recover through the main thread.** A watcher event only requests work. The request is dispatched through `AppHandle::run_on_main_thread`; the main thread checks `tray_by_id(TRAY_ID)` and builds only if no handle exists. Repeated events must not create duplicate trays or duplicate global listeners.
4. **Serialize state changes.** The watcher thread must not read or mutate the event-loop thread’s `INSTALL_OUTCOME` thread-local. Any retained install/diagnostic record is updated on the main thread; hide decisions do not depend on that record.
5. **Use the handle at decision time.** Both the close path and the autostart path evaluate `tray_by_id(TRAY_ID)` when they make their decision. A stale cached `Built` result cannot authorize a hide after the handle is gone, and a stale `Declined` result cannot prevent a later close from using a newly constructed tray.
6. **Preserve fail-closed window behavior.** If the setting is off, the handle is missing, or the decision cannot be confirmed, the app does not hide. Close proceeds normally; the login-launch path returns without hiding. It does not automatically call `show()`.
7. **Record timing honestly.** A tray constructed after the login-launch decision cannot retroactively change that decision. It can affect subsequent close decisions. If the tray appears too late for the current launch, the design records that fact rather than claiming recovery.

## Why this approach

The research report established that the current cache answers two different questions incorrectly: a late watcher is invisible after an early decline, and a cached `Built` result can remain after the tray handle is gone. The approved policy uses the resource-table handle as the decision input, while an app-owned watcher supplies recovery after an early Linux decline.

Pinned-source grounding shows that Tauri supports tray construction after `setup()` through `run_on_main_thread` (`tauri 2.12.2`, `src/tray/mod.rs`), while the pinned `tray-icon 0.25.1` / `ksni 0.3.8` path cannot recover from an initially missing watcher through its default spawn path. Therefore the design does not rely on removing the watcher gate or enabling an unavailable KSNI option.

Evidence: `docs/research/tray-presence-reprobe.md`; pinned local sources for Tauri 2.12.2, tray-icon 0.25.1, ksni 0.3.8, zbus 5.19.0, and tauri-plugin-window-state 2.4.0.

## Rejected options and trade-offs

- **Use `INSTALL_OUTCOME` as presence:** rejected because it is stale in both directions and is thread-local to the event-loop thread.
- **Construct without the Linux watcher gate and rely on KSNI recovery:** rejected at the pinned versions. The default KSNI spawn fails before installing its `NameOwnerChanged` recovery loop when the watcher is absent, and `tray-icon 0.25.1` does not expose `assume_sni_available`.
- **Only add a probe/retry:** rejected because detection without construction does not recover an early-declined Linux launch and does not satisfy the card’s done-when by itself.
- **Use a timer/polling loop as the primary mechanism:** not chosen for this design. An event subscription directly expresses watcher ownership changes and avoids arbitrary sampling intervals; any fallback timer would need separate lifecycle and sequencing analysis.
- **Guarantee painted visibility:** rejected as a requirement. No cited platform API provides a universal rendered-visibility event. The handle is an explicitly limited proxy, not a visual claim.

## Boundaries and interfaces

- Expected implementation areas are `src-tauri/src/commands/tray.rs`, `src-tauri/src/commands/autostart_launch.rs`, and the existing setup/event wiring in `src-tauri/src/lib.rs`, with focused tests near the changed decision seams.
- The exact watcher subscription, channel, state ownership, and construction signatures are for the planning session to ground against the pinned sources; this document does not invent them.
- No renderer or frontend settings changes are required by the approved design. No new Tauri capability is expected.
- Preserve the existing `prevent_close()`-before-`hide()` ordering, the single tray construction guard, and the source-text test constraints recorded in `tray.rs`.
- Do not add `app.manage(tray)` or a declarative `trayIcon` configuration entry; the existing builder/resource-table ownership is the intended mechanism.
- No automatic window show, tray teardown, dependency upgrade, or KSNI backend change is included.

## Open questions / next step

- `specify` must ground the exact zbus subscription and main-thread dispatch APIs, define how late construction results are serialized, and account for every existing source-text pin before writing tasks.
- Planning must record an ADR amendment or new decision for the changed hide input and late-recovery lifecycle; verify ADR numbers against the directory rather than assuming a number.
- Runtime validation remains required on Linux, macOS, and Windows. Current tests cover decisions and source wiring, not actual tray appearance, disappearance, or window hiding. Handle existence must not be described as painted visibility.
- Watcher loss without a corresponding handle removal is a known limitation of the agreed handle proxy; it must be documented and tested rather than silently treated as proof of safety.

**Next step:** a fresh `specify` session starts from this approved design and writes the implementation spec and plan on card #109.
