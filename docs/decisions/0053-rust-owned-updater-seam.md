---
status: accepted
date: 2026-10-14
superseded-by:
---

# The auto-updater is driven from Rust behind our own commands, not from the webview through the official plugin API

Tauri ships `@tauri-apps/plugin-updater` with a documented JS flow (`check()` → `downloadAndInstall()` → `relaunch()`), and the obvious wiring is to add it to the frontend plus `"updater:default"` and `"process:default"` to `capabilities/default.json`. We decided instead to register only the Rust plugin (`tauri-plugin-updater::Builder`) and expose two of our own commands — `check_update` and `install_update` with a progress event — so the webview never holds updater or restart rights and `capabilities/default.json` does not change. Two facts make this cheaper than it looks: capabilities gate only the webview→Rust IPC boundary, so a Rust-side `check()` needs no permission entry at all (the same reasoning already recorded for `tauri-plugin-notification` in `Cargo.toml`); and `AppExt::restart()` exists on Tauri itself, so `tauri-plugin-process` — and with it `allow-exit`/`allow-restart` — is not needed for the relaunch.

**Superseded PARTIALLY — one clause falls, and everything else STANDS untouched.** ADR 0121 (2026-11-30) amends this ADR and names, one by one, what it keeps and what it reverses.

**What falls: exactly one Consequence, the last one below.** Its first sentence — *"Nothing checks for updates on launch"* — is no longer true. The Client now performs an automatic background update check every **12 hours**, default **ON** and user-disableable by a Settings opt-out toggle, and available updates are enriched with the full markdown GitHub Release body fetched **Rust-side**.

**What STANDS untouched, in 0034's shape.** ADR 0121 "keeps ADR 0053's Rust-owned seam, capability boundary, three-way check result, progress coalescing, and **manual-only download/install**", and it states the capability boundary as a consequence in its own words: *"zero additions to `capabilities/default.json`, zero new Rust crates, and `install_update` remains exclusively user-triggered."* So every clause this file records about **who owns the seam and who holds the rights** survives whole:

- registering only the Rust plugin, and no change to `capabilities/default.json`;
- the two commands `check_update` and `install_update` as the whole IPC surface, with the progress event;
- no `tauri-plugin-process` and therefore no `allow-exit`/`allow-restart`, restart going through `AppExt::restart()`;
- the progress event rate-limited Rust-side rather than the plugin's per-TCP-chunk callback;
- the three-way tagged check result, with a `latest.json` 404 surfacing as `ReleaseNotFound` and NOT as a null return, so "up to date" and "the update server is broken" stay different states the UI must not merge;
- the Windows install note — `install_inner` calls `std::process::exit(0)` once `ShellExecuteW` succeeds, so the UI announces "this window will close" before awaiting;
- and the reading this ADR is most likely to be misquoted as contradicting: **download and install remain strictly manual.** What became automatic is the *check*, not the *install*.

**Why this is an amendment and not a `superseded-by:`.** The pointer above is deliberately **empty**, and the scope is governed by this note rather than by the front-matter line — the same reading ADR 0120 §7 records for 0098 and 0119 (*"The scope is governed by the inline note, not by the front-matter line."*). Measured here rather than assumed: `superseded-by:` is empty on this file, and ADR 0121's own title says it amends 0053 — *"(amends ADR 0053)"* — so a reader who follows the pointer finds the narrowing where it belongs.

## Considered Options

- **Official plugins called from React, adding `updater:default` + `process:default` (rejected).** Least bespoke code and the documented path. Rejected for surface, not for security (see Consequences): it puts `allow-install` in the plugin ACL, adds two npm dependencies whose `Update` object is a native `Resource` the renderer must remember to `close()`, and hands the renderer a per-TCP-chunk progress callback it then has to coalesce.
- **`check()` in JS, install in Rust (rejected).** Two seams for one feature, and it buys the ACL entry the first option was rejected for while still needing the Rust commands.

## Consequences

- **Read this as surface reduction, NOT as an XSS mitigation.** The 2026-10-10 review (`docs/reviews/2026-10-10-client-spawn-surface-and-csp.md`) established that script running in the app's own document can call `__TAURI_INTERNALS__.invoke` without importing anything, that the per-run invoke key authenticates the transport rather than the caller, and that this app defines no `__app-acl__` — so injected script can already reach every registered custom command, `install_update` included. Moving the seam to Rust does not narrow that. What it does buy: the capability file stays a closed list that a `remote` block or a CSP relaxation cannot widen by accident, and the install path has one owner.
- **The plugin's four granular permissions never appear in this repo**, so the ACL stays reviewable as the four entries it is today. Reaching for `updater:default` later should be a deliberate change to this decision, not an escalation hatch.
- **We own the parts the official API would have handled**, and each is a place a naive port would be wrong: the progress event is rate-limited on the Rust side (the plugin's callback fires per TCP chunk with no coalescing — `updater.rs:829-836` — so a ~124 MB AppImage is thousands of IPC events); the check result is a three-way tagged type, because a `latest.json` 404 surfaces as `ReleaseNotFound` ("Could not fetch a valid release JSON from the remote") and NOT as a null return, so "up to date" and "the update server is broken" are different states and the UI must not merge them; and the Windows install never resolves, because `install_inner` calls `std::process::exit(0)` once `ShellExecuteW` succeeds, so the UI announces "this window will close" before awaiting rather than after.
- **No `tauri-plugin-process` dependency.** Restart goes through `AppExt::restart()`, which is the reason the second plugin disappeared.
- **Updates ARE now checked automatically in the background, and this ADR's original reason for the opposite is retired.** `Builder::build()` only registers commands, so the automatic check is app code we wrote — which was always true, and is what made the decision available rather than free. The Client checks on a 12-hour cadence, default ON with a Settings opt-out; the cadence is tracked client-side in `localStorage` rather than in `settings.json`, and background checks fail silently so only an explicit manual click can enter a visible failure state. **Download and install are still exclusively user-triggered**, which is the property the original sentence was really protecting: the shipped app must not generate update traffic we cannot retract after release, and the part that could not be retracted was the *install*, not the *check*.
- Condensed to one current statement under ADR 0140 (2026-12-11); its amendment stack is absorbed here.
