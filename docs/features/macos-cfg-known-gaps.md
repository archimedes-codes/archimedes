---
status: live
last-verified: 2026-12-19
verified-by: >-
  Written at `f70c8d7c` on card (#112)'s implementation branch, 2026-12-12. Two cheap claims were
  RE-MEASURED here rather than copied; the expensive ones are CITED and labelled as such in the
  body. Re-run: (1) the blind spot is semantic, not syntactic — two throwaway `.rs` files in a temp
  directory OUTSIDE the repo, each carrying a copy of this repo's `rust-toolchain.toml` so the
  probe uses the pinned compiler, each holding one error inside a false `#[cfg(target_os =
  "macos")]` block. `rustc --edition 2021` on the SEMANTIC one (`let y: u32 = "not a u32"`) exits
  **0** and the binary runs; on the SYNTACTIC one (`let }`) it exits **1** with `error: unexpected
  closing delimiter`. Both temp dirs deleted; nothing in the repo was touched. (2) `rustup target
  list --installed` lists `aarch64-apple-darwin` (four targets, so it reads as usable), and
  `rustc --version` inside the repo is 1.99.0 while the same binary outside it is 1.95.0 — the pin
  the pin is what makes the first measurement mean anything. Also read at this tree, not assumed:
  the five §4 audited rows and each of their `cfg!`/env call sites; only the key-focus row is a
  direct `cfg!` hand-off under §4's definition; `ci.yml`'s
  three-OS matrix; `release.yml`'s hand-added apple targets and its `universal-apple-darwin`;
  AGENTS.md's macOS passages. NOT re-run: `cargo check --target aarch64-apple-darwin`, the `DOCS_RS=1`
  and stub-`cc` attempts, the `cargo tree` graph read, the CI run ids and the ruleset — all CITED
  from `docs/research/macos-cfg-blindspot-no-local-proof.md` at the place they appear.
  Item 7 is not written yet; it is Task 3 of the same card and lands after this file.
  RE-MEASURED AGAIN on review round 1 of the same card (PR #278), at the tree that carries ADR
  0141's review-round-1 amendment: the `rustc` probes §4's table lists — **five** rows, not four. A
  two-variant enum with an exhaustive `match`, with a third variant added inside it and inside a false
  `#[cfg(target_os = "macos")]`, plus a `--cfg` control — under the `rust-toolchain.toml` copied
  beside each probe so the probe uses the pinned 1.99.0. §4's table quotes an exit code for **all
  five**: A → 0, A2 → 1, B → 0, B2 → 0, and the control → 1. The control is the fifth row and not
  decoration — without it B2's 0 proves nothing, since a lax compiler would print the same 0 — so it
  is counted. An earlier revision of this block said "the four … probes" and "two of those four exit
  codes are quoted"; both figures were wrong against the tables they name, and this round-1
  amendment's own prose said "four probes" over a five-row table for the same reason. Also re-run:
  the pin test's five needles
  and the absence of `reopen_action` from them (§6), and `ls -1 scripts/*.test.sh | wc -l` → `8`.
  ⚠ THREE things this front matter once claimed are now withdrawn rather than re-measured, because
  no instrument produced them: "AGENTS.md's single macOS mention" (the file carries seven lines
  matching `macos` case-insensitively, most of them the §1 rule this card added), and the two
  unqualified superlatives §4 and §5 used, each of which has a counterexample in the same
  repository. Both are now scoped to what was measured. Nothing else in this block changed.
---

# A `#[cfg(target_os = "macos")]` block has no local proof — known gaps

The measurements behind every claim below live in
[`docs/research/macos-cfg-blindspot-no-local-proof.md`](../research/macos-cfg-blindspot-no-local-proof.md),
written for card #112. This file is the **rule** that falls out of it: what a reviewer, a plan, or
the next agent may and may not conclude about macOS from a green local build bar.

The measurements are not repeated here with new numbers. Where this file quotes a figure, it says
whether it was re-measured on the branch that wrote this file or cited from that report.

Citation discipline throughout: anchor on file + symbol, then an ADR, then a PR. A branch-local
commit hash is never a citation.

## 1. The negative claim, as a rule

**No local check in this repository type-checks a `#[cfg(target_os = "macos")]` block.** Not one,
and not partially.

The two local proofs each strip a different subset, and between them they leave macOS out:

| Local proof | What it compiles | What it strips |
|---|---|---|
| `cargo test` / `cargo clippy` / `cargo fmt` on the host | the Linux and `unix` arms | `#[cfg(windows)]` **and `#[cfg(target_os = "macos")]`** |
| `cargo check --target x86_64-pc-windows-gnu --all-targets` | the Windows arm | `#[cfg(unix)]` — that target sets `unix = false` — **and the macOS arm** |

Two local proofs, **2 of 3 platform arms**. The mingw half of that table is AGENTS.md's own bullet
(the only local Windows proof, and it needs `lib.exe`/wine for the msvc twin).

**Therefore "the Windows type-check is green" is NOT evidence about macOS**, in either direction. It
is not weak evidence — it is no evidence, because the macOS arm is not present in the compilation
unit that went green. The same sentence applies to a green `cargo test`: the host strips the arm
before it can be examined, so a green suite says nothing about code that is not in the suite.

The rule that follows: **a macOS-only change is not done until CI's `macos-latest` leg is green.**
Not "until the local bar is green" — the local bar is green by construction on this question, and
that is the trap.

macOS is not an outlier in *volume*, which is worth knowing before anyone reaches for it as an
excuse. Cited from the report's block-aware census: `linux 58 · unix 48 · macos 13 · windows 13 ·
android 8 · ios 8`. The asymmetry is entirely in **coverage**, and it is 1 shipping site out of 13
macOS sites (item 5).

## 2. What "invisible" does and does not mean

The blind spot is **semantic only**. A *syntax* error inside a false cfg **is** reported, because
cfg-stripping is an AST folder that runs during macro expansion, *after* parsing.

Re-measured on this branch, pinned rustc **1.99.0**, two throwaway files outside the repo, one
error each inside a false `#[cfg(target_os = "macos")]` block:

| Error planted inside the false cfg | `rustc --edition 2021` exit | Verdict |
|---|---|---|
| **semantic** — `let y: u32 = "not a u32";` | **0**, and the binary runs and prints | **invisible** |
| **syntactic** — `let }` | **1**, `error: unexpected closing delimiter: '}'` | **reported** |

So "the compiler cannot see it" is too strong, and the correction matters practically: a malformed
macOS block will still fail the host build, while a *wrong* one will not. PR #277 hit the invisible
class exactly — cited from the report, which read the error counts verbatim out of the failing job
log: **E0638 ×1, E0308 ×2, E0277 ×1**. Type and trait errors. All four on PR-added lines.

One nuance the report settles and this file should not lose: the exit-1 syntax case is a
*delimiter* error, so what survives stripping is whatever the parser had already bound. The useful
form of the claim is the one in the table — syntax is caught, semantics is not.

## 3. Why no local cross-check exists — for a reason other than the one named

The obvious move is to install a Darwin target and cross-check. `aarch64-apple-darwin` **is** an
installed rustup target on this machine (re-measured here: `rustup target list --installed` →
`aarch64-apple-darwin`, `x86_64-pc-windows-gnu`, `x86_64-pc-windows-msvc`,
`x86_64-unknown-linux-gnu`). That is exactly why it reads as available, and it is not usable.

**CITED from the report, not re-measured here** — `cargo check --target aarch64-apple-darwin` is
known to fail and takes minutes, so this file does not claim to have run it:

- It exits **101** in `objc2-exception-helper` 0.1.1's build script, after 13 s: `cc: error:
  unrecognized command-line option '-arch'`. The first wall is the **compiler**, not the SDK — local
  `cc` is GCC 16.2.1, and the `cc` crate emits `-arch` only when `cmd.is_like_gnu()`. Under Clang
  the same path would instead reach for the SDK. Both walls exist; you hit the `-arch` one first,
  so "just get an SDK" does not fix it.
- It is not one crate, it is **at least three**: `ring` 0.17.14 (`curve25519.c`),
  `libsqlite3-sys` 0.35.0 (bundled) and `rquickjs-sys` 0.14.0 all genuinely compile C for Darwin
  and **none has a `DOCS_RS=1` escape**. `objc2-exception-helper` and `mac-notification-sys` do.
  `ring`'s membership in the graph was settled with `cargo tree --target aarch64-apple-darwin -i
  ring` → exit 0, `ring v0.17.14 ← rustls ← {reqwest, hyper-rustls, tauri-plugin-updater} ←
  archimedes`.
- Both cheap workarounds were **measured and rejected**: `DOCS_RS=1` gets exactly one crate further
  and dies in `ring`; a stub `cc` that `exit 0`s clears the two escapable crates and then dies in
  `ring`'s archiver (`curve25519.o: No such file or directory`) — `ring` needs real object files.
  There is **no cargo flag to skip build scripts**; build scripts do run under `check`.
- The container route is closed by law, not by tooling: Apple's *Xcode and Apple SDKs Agreement*
  §2.7 forbids installing, using or running the Apple Software or Apple SDKs on any non-Apple-branded
  computer. `cross-rs` states the consequence in its own README.

The report records **one live exception** and does not oversell it: `tpoechtrager/osxcross-open-sdk`
is a macOS SDK built from open source only, verified live at the time — `GPL-2.0`, 17 days old, 3
stars, no Foundation/AppKit headers. It is the only credible route to a local cross-check and it is
a **research project, not a setup step**.

**Verdict: reject.** Not expensive — unavailable. The one genuinely useful residue is that the
cross-check *does* type-check darwin-gated **dependency** crates before it dies, so a slice of the
macOS dependency surface is covered for free. It is `src-tauri`'s **own** macOS code that never is.

## 4. The seam rule that replaces the blind spot

ADR 0061's Consequences name the fix and call it a template, verbatim: *"Platform-dependent
behaviour now needs a `cfg`-free seam, and this one is the template. `key_focus_grab_needed(is_windows:
bool, …)` takes the platform as an argument."* The reason is structural, not stylistic: a `cfg`-gated
`match` compiles the platform's branch out of the test binary, and that branch is the thing under
test.

**Re-counted at this tree**, by the section's definition: a decision is a *seam* application if
and only if a `cfg!` (or a `CARGO_CFG_*` read) is handed in as **data** to a decision function whose
arms are then reachable on the host. The five audited rows below are not all seams under that
definition. Only the key-focus row is a direct `cfg!` hand-off; the other rows are retained to
record the decision-time handle replacement and the surrounding platform/environment inputs.

| Audited decision | Direct `cfg!`/`CARGO_CFG_*` hand-off? | Platform arrives as |
|---|---|---|
| `commands/key_focus.rs::key_focus_grab_needed` | **Yes — the one direct seam** | `cfg!(windows)` at `lib.rs`'s call site |
| `commands/autostart_launch.rs::apply_login_launch` + `commands::tray_presence::probe_outcome_from_handle` | **No** | `handle.tray_by_id(TRAY_ID).is_some()` read at the call site — the deleted `commands/tray.rs::tray_present` row was replaced by this decision-time handle read; the platform is not handed to either decision function |
| `commands/autostart_launch.rs::should_hide_at_login` | **No — one indirect platform input** | `hidden_launch_supported()`'s `cfg!(any(target_os = "macos", windows))` supplies `platform_ok`; the tray conjunct is the decision-time `handle.tray_by_id(TRAY_ID).is_some()` read, not the deleted cached `tray_present` answer |
| `commands/window_state.rs::reopen_action` | **No** | nothing — `has_visible_windows: bool`, no platform at all |
| `src-tauri/build.rs`'s manifest choice | **Environment read, not a `cfg!` hand-off** | `CARGO_CFG_TARGET_OS` / `CARGO_CFG_TARGET_ENV` read directly in the build script |

**One direct seam, five audited rows.** Two things are worth more than the number:

- The research report says the repo has **two** prior applications (ADR 0061's own, `build.rs`,
  `autostart_launch.rs`) and that the incident site was the un-converted one. That list is not wrong
  about any site it names — the old `tray.rs::tray_present`'s `cfg_linux: bool` parameter was right
  there in the signature at the time, but that function is **deleted**: the `tray-presence-reprobe`
  work replaced it with a decision-time `handle.tray_by_id(TRAY_ID).is_some()` read in
  `commands/autostart_launch.rs::apply_login_launch` (login gate) and
  `commands/tray.rs::handle_close_requested` (close gate), adapted by
  `commands::tray_presence::probe_outcome_from_handle` — it is **incomplete**: the
  report never examined `tray.rs`. Any figure quoted from the report is a figure about the report.
- The newest audited decision is the one that takes **no platform at all** — not the "strongest" one, a
  word this file used to spend on it and has withdrawn, because a stronger application exists in the
  table above: `src-tauri/build.rs`'s manifest choice reads `CARGO_CFG_TARGET_OS` at run time and so answers
  for a platform it was never run on. `reopen_action(has_visible_windows: bool)` is still the shape
  to imitate, for the reason that is measurable: ADR 0061's seam converts a `cfg` into data; this one
  deletes the question, because the decision turned out never to depend on the platform. That is
  available wherever the "platform-dependent" part was an assumption.

**The rule for the next macOS change: if your macOS code holds a decision, the decision does not
belong behind the cfg.** The `cfg` should survive only where it is *unavoidable* — a pattern match
naming a variant that genuinely does not exist off-platform — and even then only as the lines that
name it.

⚠ **WHAT THE SURVIVING `cfg` IS *NOT* PROTECTED BY — re-attributed on review round 1.** This
section used to end with "the compiler checks a match's exhaustiveness on every platform, so an
irrefutable two-line match is safe". That sentence was false three times over and is retracted here
and in ADR 0141's review-round-1 amendment:

- **An `if let` has no exhaustiveness to check.** It is the non-exhaustive form by definition.
- The `match` is **six lines** with **two refutable arms** — enum-variant patterns — not "two lines"
  and not "irrefutable". Refutability is what makes it exhaustive.
- It is **not compiled off macOS at all**. The structure is `#[cfg(target_os = "macos")] if let … {
  match … }`, anchored by symbol rather than by line: the `cfg` sits directly above the
  `if let tauri::RunEvent::Reopen` in `run_event_callback` (`src-tauri/src/lib.rs`), and the `match`
  sits INSIDE that gated block, so on Linux and Windows the whole thing is stripped before the
  compiler sees it.

**What does carry the guarantee is the seam, not the arm.** `reopen_action` and `ReopenAction` are
ungated `pub(crate)` items in `window_state.rs`, so they are type-checked and unit-tested on **every
host**, and `the_reopen_decision_has_no_third_state` holds an exhaustive `match` with **no `_` arm**
that runs everywhere. **MEASURED, this tree, `rustc` 1.99.0 with this repo's `rust-toolchain.toml`
copied beside each probe — branching on exit codes, never on a grep of the output:**

| Probe | Shape | `rustc --edition 2021` exit |
|---|---|---|
| A | two variants, exhaustive `match`, no `_` arm, **ungated** | **0** |
| A2 | A plus a **third** variant | **1** — `error[E0004]: non-exhaustive patterns: \`ReopenAction::Minimize\` not covered` |
| B | the same enum and `match` **inside a false `#[cfg(target_os = "macos")]`** | **0** |
| B2 | B plus a **third** variant | **0** — no `E0004`, `stderr` 0 bytes |
| control | B2 with `--cfg 'target_os="macos"'` | **1** — `E0004`, so B2's silence is the strip, not a lax compiler |

So a third state reddens the ungated test match on every platform, and is silent inside a false `cfg`
on every platform. The guarantee is real; it was just attributed to the wrong construct.

## 5. The one shipping site, and its history

Exactly **one** production site ships a `#[cfg(target_os = "macos")]` block: `lib.rs`'s
`RunEvent::Reopen` arm in `run_event_callback`, added by **PR #277**. Cited from the report's
block-aware census, which found 1 production site, 3 production-adjacent, 6 test and 2 file-gated
test-binary sites.

Its history is the whole argument for this file, and one detail in it should stop anyone from
thinking the existing tests cover the hole:

- PR #277 was **red on `macos-latest` on both runs** (cited: runs `48912806302` push and
  `48912824283` pull_request, both `failure`, macOS leg only; ubuntu, windows and Shell-scripts all
  green).
- It failed at **`cargo clippy`**, which is step 10 — **every step after it reported `skipped`**, so
  `cargo test` never ran and the macOS pin never executed.
- The PR added **three** macOS-gated attributes: the `Reopen` arm, **the pin test, and a test
  helper**. The test written to pin the behaviour was itself inside the blind spot. A green local
  bar could not have caught it and could not have caught its absence.
- The fix commit is titled after the four compile errors, and its body says the arm **"has never
  compiled anywhere."**

**Cite PR #277, never `4285e516`.** That hash is squash-merge-orphaned —
`git merge-base --is-ancestor 4285e516 main` returns NO — and its content is on `main` inside
`9e8f6aa9`. Per ADR 0125 and `docs/agents/census.md`, the orphaned hash is not a citation.

And this is not a first occurrence, which is the strongest argument against relying on memory: the
*class* has reddened CI at least four times on Windows (`61a343ef`, `75620976`, `98abaf4d`,
`70bffe1b`), and it was **predicted in prose twice before it fired** — ADR 0056 and ADR 0057 both
record that `cargo clippy`/`check` stay green while a platform-scoped `cargo test` reddens. PR #277
is the first macOS-only *compile* failure to reach PR CI — scoped on review round 1 to "that reached
this repository's CI", because the wider claim this file used to make ("not the first platform-scoped
compile failure") has a counterexample in its own table above: §1's Windows arm and
`rust-toolchain.toml`'s `clippy::drain_collect` note are both platform-scoped compile problems that
fired without needing a PR run. PR #277 is the first of its kind *here*; it is not first anywhere.

## 6. What remains unwatched after this work — the honest residue

Card #112 removed the *decision* from behind the cfg. It did not, and cannot, remove the arm.

- **The `if let` pattern is still macOS-only.** `lib.rs`'s `#[cfg(target_os = "macos")] if let
  tauri::RunEvent::Reopen { has_visible_windows, .. } = &event` remains gated, and must: the variant
  genuinely does not exist on Windows or Linux at tauri 2.12.2. What changed is that the lines
  inside now *dispatch* to `reopen_action` instead of deciding. ⚠ Re-attributed on review round 1:
  the `match` on `ReopenAction` sits INSIDE that gated block, so it is compiled nowhere but macOS and
  contributes no cross-platform coverage — the cross-platform guarantee comes from `window_state.rs`'s
  ungated `reopen_action`/`ReopenAction` and the exhaustive, `_`-free test match in
  `the_reopen_decision_has_no_third_state`. Measured in §4: a third variant gives `E0004` ungated and
  no error inside a false `cfg`. ⚠ Re-attributed again on review round 6: the arm's own `match` is not
  silent on macOS — it covers the same two variants with no `_` arm either, so a third variant gives
  E0004 there too (the arm's pattern is behind a `&`, so its error names `&ReopenAction::New`, while
  the ungated test match's names `ReopenAction::New`). What the arm still does NOT contribute is
  *cross-platform* coverage: off macOS both it and the `if let` are stripped, so the only instrument
  that survives everywhere is the test match. The sentence "on macOS the reddened site is this test,
  not the arm" — stated in §4's prose and in three source comments — was wrong on the one platform
  where the arm compiles, and is corrected in all four places.
- **NOTHING PINS THE JOIN between the arm and the seam.** The five needles in `lib.rs`'s pin test
  match the arm's source text and its position between its neighbours; **zero** of them mention
  `reopen_action` (counted by symbol so it does not rot when a line above moves:
  `awk '/fn run_event_callback_handles_reopen_and_does_not_move_the_exit_arm/,/^    }$/'
  src-tauri/src/lib.rs | grep -c 'reopen_action\|ReopenAction'` → `0`), and the one that names
  `raise_attention_window` is satisfied by the `_inner` call either
  way. The four ungated tests in `window_state.rs` cover the FUNCTION. So
  `reopen_action(!*has_visible_windows)` at the call site is **green on all three platforms**, and no
  instrument in this repository would notice. Documented, not closed: the needle is a code line
  `lib.rs` does not have (it is at exactly its 795-of-795 baseline, and `scripts/check-file-size.sh`
  refuses `measured > baseline`). ADR 0141's review-round-1 amendment carries the full account.
- **The macOS app has never been observed to launch** (card #99). So the macOS leg is the one leg no
  other leg substitutes for: nothing on this machine, and no other CI leg, has ever run the app.
  Type-checking is not launching, and this file does not claim otherwise.
- **Behaviour is entirely unproven.** The seam recovers the *decision's* type-checking and
  testability on every host. It recovers nothing about whether the Dock reveal works, whether the
  window appears, or whether the tray label goes stale in a way a user notices — the last of which
  is a known accepted consequence recorded in ADR 0141's Amendment, not a new gap.
- **The dependency-surface residue stands.** Per item 3, a slice of darwin-gated *dependencies* is
  type-checked on Linux for free before the cross-check dies. `src-tauri`'s own macOS code never is.
- **The local build bar is still not enforced by the merge process.** Cited from the report: of 42
  mergeable merged PRs, **9 merged with a red run on their head SHA** and **5 merged before their own
  CI finished**; PR #263 merged 25.7 minutes before its only run concluded. A documented rule is not
  an enforced one, and until the ruleset says otherwise the macOS leg can be merged past.

- **⚠ A TEST-SIDE MIRROR OF THE SAME BLIND SPOT, measured on PR #325 (2026-12-19).** Everything
  above is about a `#[cfg(target_os = "macos")]` arm being invisible to the host. This one needs no
  `cfg` at all: a test that steers a PLATFORM RESOLVER with an environment variable reddens only on
  the platforms whose resolver reads a different one. `a_settings_route_failure_still_runs_the_corpus_cycle`
  set `XDG_DATA_HOME` so `dirs::data_dir()` would land in a tempdir; on macOS `dirs` resolves
  `$HOME/Library/Application Support` (`dirs-6.0.0/src/mac.rs`) and on Windows
  `SHGetKnownFolderPath`, which ignores `%APPDATA%` — so the steer was inert, `tick()` found no
  credential and answered `Tick::Unpaired` where the test asserted `Tick::Failed`. CI run 50427895529,
  job 155593868978: **the macOS leg only**, 1620 passed / 1 failed, green on Linux before and after.
  Two things make this worth recording rather than just fixing. First, the repo had ALREADY learned
  the lesson and written it down — `lever/notify.rs` records that the same approach "reddened all
  three CI legs" and was fixed by removing the mutation ("**A path argument removes a race; a lock
  only schedules it**"), so this is a re-introduction past a written rule, not an uninformed first
  attempt. Second, `test_support.rs` forbids a `set_var` from any test precisely because the lib
  binary reads env without holding `ENV_LOCK`, and its own `the_ci_data_dir_redirect_took_effect`
  takes no lock — so the mutation also races a test that cannot see it coming. The fix took the
  credential dir as an ARGUMENT on `SyncLoop` (defaulting to `store::credential_dir()`, so
  `install`'s signature and the baselined `lib.rs` were untouched) and deleted the mutation.
  **The generalisable rule: no test may steer a platform resolver through the environment, on any
  platform.** What it does NOT prove is that the test would pass on macOS for the right reasons —
  per §1 and §6 the local bar covers 2 of 3 arms, and the claim here is that the platform-dependent
  code path is gone, which CI's `macos-latest` leg then confirmed (run 50429791036, all four legs
  green).

## 7. The required check, its parameters, and its rollback

Applied to ruleset `23875921` on `archimedes-codes/archimedes` at `2026-12-12T09:31:47+02:00`, after
the `ci.yml` work was observed green on `feature/macos-cfg-blindspot` (PR #278). This section carries
the name, the parameters, the narrowing of `on.push.branches` that closed the double trigger card
(#112)'s `concurrency:` block could not, the two observed proofs, and the rollback.

### 7.1 What is now required, and to whom it binds

```
ruleset 23875921  (name: default, target: branch, enforcement: active)
  conditions.ref_name.include = ["~DEFAULT_BRANCH"]
  rules = deletion, non_fast_forward, required_status_checks
  required_status_checks.parameters:
    strict_required_status_checks_policy = false
    do_not_enforce_on_create             = true
    required_status_checks[0].context    = "Lint, test, and build (macos-latest)"
  bypass_actors = []          current_user_can_bypass = "never"
```

`bypass_actors` is empty and the live body reports `current_user_can_bypass: "never"`, so **the repo
owner is not exempt**: every merge to `main` now needs a green `macos-latest` leg. That is the point,
and it is the cost.

The two parameters, and why each is what it is:

- `do_not_enforce_on_create: true` — without it a branch with no check runs yet is refused, the
  catch-22 GitHub's own troubleshooting page describes.
- `strict_required_status_checks_policy: false` — a 24-minute median CI wait plus a mandatory rebase
  on a solo repo is a tax with no measured benefit.

**Correction to §6, which this section supersedes on one point.** §6's last bullet says the local
build bar "is still not enforced by the merge process" and that "until the ruleset says otherwise the
macOS leg can be merged past". The ruleset now says otherwise, so that clause is stale. §6 is left
untouched rather than edited, because Task 4 owns it and Task 3 was told to append to §7 only — but
the measurements §6 cites are unchanged and still stand; only the closing clause about enforcement is
superseded. The rule about the merge process being unenforced is now false for `main`, and true of
nothing else: the ruleset's `ref_name.include` is `~DEFAULT_BRANCH`, so feature branches and every
other ref are ungated.

### 7.2 The double-trigger fix in `ci.yml` — and the claim it did NOT deliver

`ci.yml` had no `concurrency:` key. It now has one:

```yaml
concurrency:
  group: ci-${{ github.ref }}-${{ github.event_name }}
  cancel-in-progress: ${{ github.event_name == 'pull_request' }}
```

`on.push.branches` was untouched **when this block shipped**: the glob-not-a-branch-name
lesson recorded in the comment above `ci.yml`'s `branches:` key still held, and a pinned
name silently stops matching once that branch finishes. *(Qualified 2026-12-13 by card
(#113), which narrowed the list to `[main]` — the clause's first half is now false, and the
comment it cited has been rewritten to carry the discrimination between a pinned FEATURE
branch and the default branch. Cited by name rather than by line number, per ADR 0125 §2,
because the line numbers move; see `docs/agents/ci-trigger-deduplication.md` and the note at
the end of §7.2.)*

**The plan's stated purpose for this block was not achieved, and the acceptance criterion that
demanded it is not met.** The plan asked for "exactly ONE workflow run per push while a PR is open"
and reasoned that putting `github.event_name` in the group key "stops the `push` run and the
`pull_request` run from cancelling each other". Measured on this branch, one push produced **TWO**
runs:

| run id | event | head SHA | outcome |
|--------|-------|----------|---------|
| `48948043839` | `push` | `4e1e0255` | success |
| `48948048442` | `pull_request` | `4e1e0255` | success |

The mechanism is visible in the key itself. `github.ref` is **not** the same for the two events:

```
push          github.ref = refs/heads/feature/macos-cfg-blindspot
pull_request  github.ref = refs/pull/278/merge
```

Both halves of the group key therefore differ, so the two runs land in two **different** concurrency
groups — and a concurrency group only ever cancels or dedups runs *inside its own group*. Two groups
cannot see each other. Adding `github.event_name` does not merely avoid the "no run at all" failure
the plan describes; because `github.ref` already differs per event, it makes the two-run outcome
structural. The block is not useless — `cancel-in-progress` still cancels a superseded commit's
`pull_request` run, which is the win the plan wanted — but it does not collapse the duplicate, and
nobody should read it as having done so.

What would actually collapse them is a filter that stops the two triggers firing for the same commit
(e.g. scoping `on.pull_request` or `on.push`), or accepting two runs and requiring only one verdict.
That is a decision for the owner, not a fix invented here: it changes which runs exist, and the plan
explicitly forbade touching `on.push.branches`.

*(Overtaken 2026-12-13: the owner decided, and it was the `on.push` half of this prediction that was
taken — `branches: [main]`. The prediction was right about the mechanism and about who had to decide;
only its "not yet" has expired.)*

**Recorded, not fixed.** The two-run behaviour is unchanged from before this task — it was the status
quo the block was written against — so nothing regressed. But the acceptance criterion is recorded as
NOT MET rather than reinterpreted as met.

*(Contradicted 2026-12-13 by the note appended directly below, which is why it is qualified rather
than left standing: the two-run behaviour is no longer the status quo. The sentence above stays as
written — this section is the honest record of what card (#112) shipped, and §7.2's own title is part
of that record.)*

**2026-12-13 — the criterion above is MET, by a mechanism this block never had, and the observation
that proves it is still pending.** Card (#113) narrowed `on.push.branches` from `[main, feature/*]` to
**`[main]`**, so a push to a `feature/*` branch no longer matches `on.push` at all and the only
trigger left that can fire for it is `pull_request`. The duplicate is therefore gone **by
construction** rather than cancelled after the fact — which is the shape 18 upstream repos converged
on, and the closest analogue (tauri-apps/tauri) has `branches: [dev]` on all 24 of its workflow files
and no unfiltered `push` anywhere. The `main` half is kept: it is the post-merge net on the branch the
ruleset protects, and a squash-merge creates a commit on `main` that no `pull_request` event ever
reports on. `pull_request:` stays **filterless** — it now carries every feature branch *and* the 30
non-`feature/*` branches out of the last 100 merged PRs.

Two things are deliberately **not** claimed here. The `concurrency:` block is unchanged, keys and all:
its `cancel-in-progress: ${{ github.event_name == 'pull_request' }}` arm still cancels a superseded
commit's PR run, which is a real win and has nothing to do with the duplicate — deleting it on the
strength of the duplicate being gone would silently drop that. And the measured cost of the duplicate
was **never** the merge latency this section's card assumed: `0` of 25 duplicated merged PRs merged
while the later leg was in flight, because both legs report on the **same** commit under the **same**
check-run name, so GitHub evaluates one required context. The real cost was 413 runner-min/day of
occupancy and 22.9 % of duplicate pairs emitting contradictory verdicts on the one context that gates
`main`.

**The run ids that would make this "observed, not asserted" are NOT recorded yet.** No automated gate
reads `on:` in this repo — no assertion on any trigger key exists in `scripts/` — so the proof has to
be a run observed in Actions: a `feature/*` probe push with no PR open (expect **0** runs), then a PR
push (expect **1** `pull_request` run where there used to be 2), then the post-merge `main` run
(expect **1** `push` run). The third needs a human with merge rights on ruleset `23875921`, and
nothing authorises an agent to merge `main`, so it is left open. The placeholder and the exact
instruments live in `docs/agents/ci-trigger-deduplication.md` §*Observed outcome*, and the
measurements, the four shapes that do not work, and the cache-writer argument are in that same file.

### 7.3 The name assertion, and the three ways the plan's draft of it failed

GitHub resolves a required check by **job name**. A rename does not fail a build — it blocks every PR
forever on a name that never appears, which looks like nothing at all. The `scripts` job in `ci.yml`
now asserts the emitted job-name template is still there, statically, with no token, no `permissions:`
grant and no `needs:`.

**The plan's draft assertion was broken, and shipping it would have been worse than shipping nothing.**
It was two whole-file `grep -Fq` patterns — a bare name prefix and a bare brace-pair suffix — claimed
to redden "the instant the template moves". Run locally against mutations before anything was pushed,
it did not:

1. **`grep -Fq 'X' ci.yml` puts the literal `X` into ci.yml.** The name prefix and the brace pair each
   occur in the draft's own grep command, so a rename left both patterns matching their own
   invocation. The draft returned **GREEN on a renamed template** — no teeth in the one case it existed
   for. This is the same silent-vacuity class as every D7 entry in #96's catalogue.
2. **The draft's warning that the expanded name string "is NOT in the file" was true of the template
   but false of the step reporting it.** An error message that *names* the required context string puts
   that string in the file too, so a whole-file grep for it matches the message and stays green through
   the very rename it exists to catch. A guard that fails open is worse than no guard. The shipped
   messages deliberately do not spell the context string out; measure with `grep -cF` before trusting
   any pattern that names it.
3. **Anchoring to `^` four spaces plus `name:` is not enough on its own.** A comment explaining the
   anchor contains the anchor text, and `grep -F` cannot tell a pattern from prose about it. The first
   anchored version reddened on the **unmodified** file — the always-red failure the whole step exists
   to prevent, and the one the plan itself warned about in a different form.

What ships obeys one rule: **every literal is assembled from shell variables**, so no pattern occurs
anywhere in the file outside the job-name line itself. One anchored test carries the load; a second
read-only grep picks the message, because one test cannot say which half moved (a rename keeps the
interpolation and loses the prose). A fourth defect was found by running it: `sfx='('"${d}..."` does
not assign `sfx` — bash concatenates the single-quoted and double-quoted parts into ONE word — so
`set -u` killed the step with "sfx: unbound variable".

**Proven four ways**, by extracting the step's `run:` block from the parsed YAML and executing it
against mutations (the harness is deliberately NOT committed: this repo has no Python tooling and
`make check` runs no `scripts/`, so a harness nothing runs is the decoration this workflow keeps
closing):

| mutation | expected | observed |
|----------|----------|----------|
| unmodified | GREEN | GREEN (exit 0) |
| job renamed, interpolation kept | RED, "no longer has a job named" | RED, that message |
| name de-matrixed to a static OS | RED, "no longer interpolates" | RED, that message |
| interpolation removed, prose kept | RED, "no longer interpolates" | RED, that message |

Plus a negative control: the draft's naive whole-file grep for the expanded context string finds **0**
occurrences in `ci.yml` as it stands, i.e. it would have been an always-red assertion.

**Observed in CI, twice.** On `feature/name-assertion-teeth-proof` (run `48949653494`) and on
`feature/required-check-block-probe` (run `48952758966`), the template was renamed and the step
reddened with:

```
##[error]ci.yml's job name no longer interpolates the matrix OS.
##[error]The ruleset's required context names the macOS leg's OS.
##[error]Process completed with exit code 1.
```

Both scratch branches were deleted afterwards; `ci.yml` on this branch is byte-identical to what was
pushed.

**What the assertion does NOT catch:** a rename of the matrix *value* (`macos-latest` becoming
something else) moves the required context string too, and this guard only pins the template. Nor does
it catch a mutation that moves the job name off the four-space `name:` position. It is a shape guard
over one line of one file, and is not claimed to be more.

### 7.4 The required check blocks — observed, not assumed

The plan listed three consequences to be stated *before* the step. Two are now measured rather than
predicted:

1. **The owner is not exempt** — `bypass_actors: []`, `current_user_can_bypass: "never"`. Confirmed
   from the live body before and after the PUT; neither changed.
2. **A rename blocks forever** — now observed end to end. PR #280 (throwaway, closed unmerged) carried
   a renamed template, so the required context never appeared in its check rollup. Result:
   `mergeable=MERGEABLE`, **`mergeStateStatus=BLOCKED`**. The merge is refused rather than waved
   through, and the name assertion reddened in the same run. This is the hazard the assertion exists
   for, demonstrated on the real ruleset rather than described.
3. **A direct push to `main` IS refused — GH013, measured 2026-12-12.**
   Documentation is genuinely split: the rulesets page says required checks gate merges "into the
   branch or tag", Terraform's provider text says a direct push needs the checks to have passed, and
   GitHub's troubleshooting note says an up-to-date, passing PR *can* be merged locally and pushed
   without re-running checks on the merge commit. **This is not settled by reading, and it was not
   settled by testing either** — answering it means attempting a push to `main`, which `AGENTS.md`'s
   standing answer (`after-tasks: review-loop`) reserves to a human and which Task 6 names as the
   first real test of this check. Whoever merges PR #278 records the outcome here.

   **RECORDED 2026-12-12 — PR #278 merged, and it answers the question by NOT testing it.** The merge
   was `gh pr merge 278 --squash --delete-branch`, which merges server-side through GitHub's own
   merge queue and produces `664127f8` on `main`. That path exercised the required check as a
   **merge gate** — and §7.4 item 2 already measured it blocking a PR whose required context never
   ran (`mergeStateStatus=BLOCKED`), so the gate is confirmed working. It says nothing about a
   **direct `git push` to `main`**, because that is a different transport: no merge commit is created
   client-side, so there is no server-side merge to gate. **The question therefore stays open**, and
   it stays open honestly rather than by omission: answering it means pushing to `main`, which is a
   human act this run was not asked to perform. Whoever does that first, records it here.

   **RECORDED 2026-12-12 — ANSWERED, and the answer is YES: a direct push is refused.** The v0.20.3
   release run attempted exactly this (`git push origin main` carrying a version bump on top of
   `20549bae`, whose CI was already green on all four legs) and GitHub rejected it:

   ```
   remote: error: GH013: Repository rule violations found for refs/heads/main.
   remote: - Required status check "Lint, test, and build (macos-latest)" is expected.
    ! [remote rejected]   main -> main (push declined due to repository rule violations)
   ```

   Note what it does NOT say: the check was not failing. It had passed — the run was `completed /
   success`. The rule demands the check be *expected on the pushed ref*, so a client-side commit that
   no PR ever carried cannot satisfy it even when an identical commit passed CI a moment earlier.
   That settles the split documentation above in favour of the Terraform reading and against the
   troubleshooting note's "passing PR can be pushed locally".

   **Consequence for the release ceremony:** the bump commit cannot be pushed to `main` directly, so
   it goes through a PR merged with `gh pr merge --squash` — the same transport that produced
   `664127f8` above. The tag is unaffected by this rule: the ruleset's `conditions.ref_name.include`
   is `~DEFAULT_BRANCH`, so `refs/tags/v*` is not covered and `git push origin v0.20.3` is not
   gated. Only the commit is.

### 7.5 Rollback

`/tmp` is a tmpfs and will not survive a reboot, so the committed copy is the one that works. The
before-body is reproduced verbatim below — it is the exact `GET` response captured immediately before
the PUT, and a PUT replaces the whole ruleset, so this is the body to send back:

```bash
gh api -X PUT repos/archimedes-codes/archimedes/rulesets/23875921 \
  --input /tmp/ruleset-before.json
```

`/tmp/ruleset-before.json`, captured `2026-12-12`, immediately before the PUT:

```json
{"id":23875921,"name":"default","target":"branch","source_type":"Repository","source":"archimedes-codes/archimedes","enforcement":"active","conditions":{"ref_name":{"exclude":[],"include":["~DEFAULT_BRANCH"]}},"rules":[{"type":"deletion"},{"type":"non_fast_forward"}],"node_id":"RRS_lACqUmVwb3NpdG9yec5SXtCWzgFsUVE","created_at":"2026-09-23T13:19:03.206+02:00","updated_at":"2026-09-23T13:19:13.423+02:00","bypass_actors":[],"current_user_can_bypass":"never","_links":{"self":{"href":"https://api.github.com/repos/archimedes-codes/archimedes/rulesets/23875921"},"html":{"href":"https://github.com/archimedes-codes/archimedes/rules/23875921"}}}
```

To roll back without the file, send only the two mutable members (the read-only ones — `id`,
`node_id`, `_links`, `current_user_can_bypass`, `source_type` — are not contracted for PUT and are
omitted on purpose):

```bash
gh api -X PUT repos/archimedes-codes/archimedes/rulesets/23875921 \
  -f name=default -f target=branch -f enforcement=active \
  -F conditions[ref_name][include]=~DEFAULT_BRANCH \
  -F 'rules=[{"type":"deletion"},{"type":"non_fast_forward"}]' \
  -F 'bypass_actors=[]'
```

Verify the rollback with:

```bash
gh api repos/archimedes-codes/archimedes/rulesets/23875921 --jq '.rules[].type'
# must print exactly: deletion / non_fast_forward — and NOT required_status_checks
```

### 7.6 What was declined, and why

- **The 370-line per-OS job refactor** (three explicit jobs sharing a composite action, for truly
  static per-OS names): **DECLINED, not escalated.** GitHub has no per-matrix-entry job `name`, so
  static names cost a refactor of a 370-line step list; §7.3's assertion pins the same template for a
  fraction of the risk, and needs no token.
- **A live `gh` query in `ci.yml`:** declined on three measured grounds — `ci.yml` has no
  `permissions:` key at all and a `gh api` call needs `actions: read` and/or `checks: read`; `gh`
  appears in no workflow in this repo except `release.yml`, and its authenticated behaviour on an
  `ubuntu-latest` runner with a default token is unverified here; and a live query cannot do this job
  anyway, because after a green matrix the name is trivially present (vacuous) and after a rename the
  matrix fails first, so a `needs:`-gated step never runs — the one case it exists for is the case it
  is silent in.
- **`required_status_checks` for `ubuntu-latest` or `windows-latest`:** not added. The macOS leg is the
  one with no local substitute; the other two have the host compiler and the mingw check.
- **`strict_required_status_checks_policy: true`:** not set (see §7.1).
- **`release.yml`:** untouched. Its `cancel-in-progress: false` is about stranded release drafts and
  is not a precedent for CI's argument.
- **The teeth-proof harness:** written, run, and deliberately not committed — see §7.3.