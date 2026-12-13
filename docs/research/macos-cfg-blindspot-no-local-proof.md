---
status: current
last-verified: 2026-12-12
verified-by: >-
  Four dispatched researcher angles against this tree at 9e8f6aa9 plus live GitHub reads, all on
  2026-12-12. The load-bearing claims were RE-RUN, not copied: two angles independently reproduced
  `cargo check --target aarch64-apple-darwin` failing in `objc2-exception-helper`'s C build script,
  and this session re-ran `cargo tree -i ring --target aarch64-apple-darwin` to settle the one
  contradiction between them (§2). The ruleset was re-read with `gh api` in this session. Angle 3
  ran a block-aware cfg analyzer rather than a grep, per `docs/agents/census.md` — its instruments
  are named inline because the bare-grep figure is wrong by 34% in this tree.
task: tsk_229c4ba3-34fa-45b5-b356-2a0ecd4377d9
---

# A `#[cfg(target_os = "macos")]` block has no local proof — and the fix is smaller, and in a different place, than the card assumed

> **This file is a dated record of what was measured on 2026-12-12, and its findings are not
> re-derived here.** Card #112. The rule that falls out of it — what may and may not be concluded
> about macOS from a green local build bar — is written up at
> [`docs/features/macos-cfg-known-gaps.md`](../features/macos-cfg-known-gaps.md), which is the file
> to read for the claim and this one for the measurements behind it. Where the two disagree, this
> report is the older statement and the feature file records what was re-measured later.

## Executive Summary

The card is right about the mechanism and right that memory failed. It is **wrong about the size
of the surface, wrong about one direction's feasibility, and wrong about where the gate belongs** —
and all three corrections point the same way: toward a much cheaper fix than "build a cross
toolchain".

1. **The blind spot is real, and it is narrower than the card implies.** Of 13 compile-time
   macOS-naming `#[cfg]` sites in `src-tauri`, **exactly one is production code that ships**: the
   `RunEvent::Reopen` arm in `run_event_callback`. Six more are tests, two are file-gated test
   binaries, three are module wiring whose macOS branch a Windows runner *also* builds. The
   card's "not exotic here" overstates it — macOS is tied with Windows (13 each) and a quarter of
   Linux (58), and only **one** of those 13 is unreachable by every local proof.

2. **The blind spot is also less total than "invisible".** A *syntax* error inside a false `cfg`
   **is** reported by the host compiler; cfg-stripping runs in macro expansion, after parsing. What
   is invisible is everything **semantic** — the exact class PR #277 hit (E0638, E0308 ×2, E0277).
   This matters because it bounds what any future local check would add.

3. **Direction 1 (a working local cross-check) is NOT achievable on this machine, and the card's
   stated reason is not the real blocker.** It is not "no SDK" first — it is **GCC 16.2.1 rejecting
   Darwin's `-arch` flag**, because there is no Clang. And the gap is **not one crate, it is at
   least three**: `objc2-exception-helper` and `mac-notification-sys` have a `DOCS_RS=1` escape
   hatch, but **`ring` does not**, and `ring` is provably in the darwin graph. The two cheap
   workarounds both fail measurably. A real fix needs an Apple SDK, which Apple's licence forbids
   running on non-Apple hardware.

4. **Direction 2's shape is wrong, but the underlying instinct is right — and the real gate is
   already available and free.** A required status check named
   `Lint, test, and build (macos-latest)` can be added to the **already-active** ruleset
   (id 23875921) in ~4 lines of JSON, zero CI minutes. But the measurement that reframes the card:
   **of 42 mergeable merged PRs, 9 merged with a RED run on their head SHA and 5 merged before
   their own CI finished.** PR #263 merged **25.7 minutes before** its only run concluded. CI does
   not gate anything today. The macOS hole is one instance of an ungated merge process.

5. **The recommendation is Direction 4 — which is not on the card.** The repo already contains a
   named, cited template for eliminating this class: **ADR 0061's `cfg`-free seam** — take the
   platform as a *parameter*, so the branch is type-checked and testable on the host. Its own words:
   *"Platform-dependent behaviour now needs a `cfg`-free seam, and this one is the template."* The
   repo has applied it (ADR 0061, `build.rs`, `autostart_launch.rs`) and **has not applied it to the
   one production site that caused this incident.** Do that, and the "done when" is met without any
   toolchain work, because there is then no unreachable macOS-only code to be blind to.

---

## Findings

### §1 The incident, verified as the card describes it

Every factual claim in the card was checked against GitHub and `git`; **all hold**, with one
correction on the fix hash's status.

| Claim | Verdict | Evidence |
|---|---|---|
| Local gates were green | **VERIFIED** (as stated; not independently re-run for this report) | card body |
| CI red on `macos-latest` at `cargo clippy`, both runs | **VERIFIED** | runs `48912806302` (push) + `48912824283` (pull_request), both `failure`; macOS leg only, ubuntu/windows/Shell-scripts green |
| Four errors: E0638, E0308 ×2, E0277 | **VERIFIED** verbatim from the job log | `E0638 ×1`, `E0308 ×2`, `E0277 ×1` |
| All on PR-added lines | **VERIFIED** | `src-tauri/src/lib.rs:1046, 1063, 1634, 1688` at `6cc65a66`; all four are `+` lines in `git diff 8d37b83d 6cc65a66` |
| `cargo test` never ran, so the macOS pin never executed | **VERIFIED** | every step after `cargo clippy` (step 10) reported `skipped` |
| Fixed in `4285e516` | **VERIFIED, with a caveat** | the commit exists (3 files, `lib.rs` +86/−, `window_state.rs` +40), but `git merge-base --is-ancestor 4285e516 main` → **NO**: squash-merge orphaned it. Its *content* is on `main` inside `9e8f6aa9`. Per ADR 0125 and `docs/agents/census.md`, cite **PR #277**, not the hash |

The structural point the card makes is the whole of it, and it is sharper than stated: the PR added
**three** `#[cfg(target_os = "macos")]` attributes — the `Reopen` arm, the pin **test**, and a test
helper — so **the test written to pin the behaviour was itself inside the blind spot.** The
tree still says so, in `src-tauri/src/lib.rs`:

> `//   UNPINNED there. NO harness in this repository lifts that cfg (nothing in`
> `//   `scripts/` does), so the cfg-lifted run this body saw in development is`
> `//   not reproducible from the tree and is not a standing check on anything.`

And the fix commit's own message independently reached this report's §2 conclusion, in writing,
before it was measured:

> `macos-latest` failed at `cargo clippy` on BOTH runs, so the `RunEvent::Reopen` arm added by this
> PR **has never compiled anywhere**. … CI's macOS leg is the only proof available, before and
> after this commit.

**Is this a first occurrence?** No — and that is the strongest argument against relying on memory.
The *class* has reddened CI at least four times on Windows (`61a343ef`, `75620976`, `98abaf4d`,
`70bffe1b`), and it was **predicted in prose twice before it fired**: ADR 0056 (`cargo
clippy`/`check` "stay green while macOS `cargo test` reddens") and ADR 0057 (same). PR #277 is the
first macOS-only *compile* failure to reach PR CI, not the first platform-scoped compile failure.

---

### §2 Direction 1 — a local cross-check: NOT POSSIBLE here, for a reason other than the one named

**VERIFIED, reproduced independently by two angles.** `aarch64-apple-darwin` **is** an installed
rustup target, which is exactly why it reads as available and is not:

```
$ cargo check --target aarch64-apple-darwin --lib
EXIT=101   ELAPSED=13s
warning: objc2-exception-helper@0.1.1: cc: error: unrecognized command-line option '-arch'
error: failed to run custom build command for `objc2-exception-helper v0.1.1`
```

The failing command, verbatim from the build script:
`"cc" "-O0" … "-arch" "arm64" "-mmacosx-version-min=11.0" … "-xobjective-c" … "src/try_catch.m"`

**Three corrections to the card's account:**

1. **The first wall is not the SDK — it is the compiler.** Local `cc` is **GCC 16.2.1**. The `cc`
   crate emits `-arch <arch>` only when `cmd.is_like_gnu()` (`cc-1.4.6/src/lib.rs:3155-3166`, whose
   own comment says the flag "works both on GCC and Clang"). Linux GCC rejects it. Under Clang the
   same path would instead take `apple_sdk_root()` → `xcrun --show-sdk-path` — the SDK failure the
   card expected. **Both walls exist; you hit the `-arch` one first.** So "get an SDK" alone does
   not fix it; you need a Clang-based cross toolchain *and* an SDK.
2. **It is not one crate, it is at least three.** Enumerating every crate depending on `cc` and
   intersecting with the darwin graph:

   | Crate | Genuine C compile for darwin? | `DOCS_RS=1` escape? |
   |---|---|---|
   | `objc2-exception-helper 0.1.1` | yes (`.m` via `cc::Build`) | **yes** |
   | `mac-notification-sys 0.6.15` | yes (`objc/notify.m`) | **yes** |
   | **`ring 0.17.14`** | yes (`curve25519.c`) | **NO** |
   | **`libsqlite3-sys 0.35.0`** | yes (`rusqlite` = `features = ["bundled"]`) | **NO** |
   | **`rquickjs-sys 0.14.0`** | yes | **NO** |

   The named suspects are mostly *innocent* — `core-foundation-sys`, `security-framework-sys`,
   `core-foundation`, `security-framework`, `objc2*`, `block2`, `dispatch2` all have **no
   `build.rs`** and are pure `extern "C"` + `#[link]`. That is good news for the shape of the
   problem and bad news for the workarounds.
3. **`x86_64-apple-darwin` is not installed and fails differently** — `error[E0463]: can't find
   crate for 'core'`, before any build script. The two flavours are not interchangeable.

**The two cheap workarounds, measured and rejected:**

- `DOCS_RS=1 cargo check --target aarch64-apple-darwin` — gets **exactly one crate further**, then
  dies in `ring`, which has no escape hatch and genuinely compiles `crypto/curve25519/curve25519.c`.
- A stub `cc` on `PATH` that `exit 0`s — clears the two escapable crates, then dies in `ring`'s
  archiver: `ar: …/curve25519.o: No such file or directory`. A smarter stub that creates the `-o`
  target also failed: **`ring` needs real object files.**

**There is no cargo flag to skip build scripts.** `cargo check --help | grep -i script` → no match;
build scripts *do* run under `check` (observed). Cargo's only escape is `target.<tuple>.<links>`
overrides, which apply **only to crates declaring a `links` key** — and none of the four declare
one. Upstream confirms the shape: [rust-lang/rfcs#3748 (`CARGO_CHECK` env var)](https://github.com/rust-lang/rfcs/pull/3748)
is **open since 2024-12-21, no FCP**; [rust-lang/cargo#15529](https://github.com/rust-lang/cargo/issues/15529)
confirms build scripts still run under `check`; RFC 4013 `required-targets` has an empty
"Implementation:" field.

**The legal constraint is real and it closes the container route.** Apple's *Xcode and Apple SDKs
Agreement* §2.7: *"You agree not to, install, use or run the Apple Software or Apple Services on
any non-Apple-branded computer or device"* (§1 defines "Apple Software" as the Xcode Developer
Tools **and the Apple SDKs**). `cross-rs` states the consequence in its own README: Darwin images
are *"which we cannot ship pre-built images of."* Running macOS in a Linux container is not a
tooling gap — a darwin target needs the XNU kernel.

> **One live exception, recorded honestly.** [`tpoechtrager/osxcross-open-sdk`](https://github.com/tpoechtrager/osxcross-open-sdk)
> is a macOS SDK built from open source only, explicitly designed to be shareable in public images
> and CI. **Verified live this session**: exists, `GPL-2.0`, created **2026-11-25** — 17 days old,
> 3 stars. Its `docs/TESTED.md` lists `winit`, `core-graphics`, `core-text`, `cpal` as built
> **with tests**, and `wry`/`tao`/`wgpu`/`enigo`/`global-hotkey` as **built but not tested** — i.e.
> it roughly covers this app's macOS surface, but with no Foundation/AppKit *headers*, and with a
> maturity this repo should not bet a gate on. **This is the only credible route to Direction 1,
> and it is a research project, not a setup step.**

**The one genuinely useful partial result:** the cross-check *does* type-check darwin-gated Rust
*dependencies* before it dies — `objc2-quartz-core`, `objc2-web-kit`, `dispatch2`,
`core-graphics-types` were observed `Checking`. So a slice of the macOS **dependency** surface is
already covered on Linux for free. It is `src-tauri`'s **own** macOS code that never is.

> **A contradiction between two angles, and how it was settled.** Angle 4 inferred from a
> build-script source read that "this repo's dep graph would let a darwin cross-`check` pass with
> no SDK"; Angle 1 measured the opposite. **Angle 1 is right**, and this session settled it with
> the one command that decides it: `cargo tree --target aarch64-apple-darwin -i ring` → exit 0,
> `ring v0.17.14 ← rustls ← {reqwest, hyper-rustls, tauri-plugin-updater} ← archimedes`. **`ring`
> is in the graph and has no escape hatch.** Angle 4's inference was drawn from a shallower read
> that missed `ring`'s edge. Recorded here because the generalisable rule is Angle 4's: *a darwin
> cross-`check` succeeds iff no selected dependency compiles C for the target* — and for this repo,
> that condition is **false**, measured.

**Verdict on Direction 1: reject.** Not "expensive" — **not available**. Every route needs an SDK
this machine may not lawfully hold, or a 17-day-old open SDK that cannot cover Foundation/AppKit
headers. Corroborating caution from a project that tried the same shape: `baadc0de/orrery`
records `--target aarch64-apple-darwin` "fails compiling `ring-0.17.14/crypto/curve25519/curve25519.c`
… **not a statement about Windows or macOS. Only a CI run can answer.**"

---

### §3 The blind spot, measured — and it is one line of shipping code

Angle 3 ran a **block-aware** cfg analyzer rather than a grep, which matters more here than the
census doc's own warning suggests: a single-line anchor finds **5 of 13** macOS sites, because
eight are multi-line `#[cfg(...)]` attributes whose `macos` token sits on the second line. And a
bare `grep -c '#\[cfg'` over-reports the whole cfg surface by **34%** (369 raw vs 243 block-aware),
since 126 of those lines are prose quoting the attribute.

| Class | Count | Notes |
|---|---|---|
| **PRODUCTION — ships** | **1** | the `RunEvent::Reopen` arm in `run_event_callback` (`src-tauri/src/lib.rs`, the `#[cfg(target_os = "macos")]` immediately preceding `if let tauri::RunEvent::Reopen { has_visible_windows, .. } = &event`) |
| production-adjacent, not shipped | 3 | `pub mod plugin;` / `pub use plugin::production;` — macOS branch is built by a **Windows runner too** |
| test | 6 | incl. the `Reopen` pin test and its `despace` helper |
| test binary, file-gated | 2 | `#![cfg(all(unix, not(any(macos, android, ios))))]` |

Platform comparison (block-aware, same analyzer): `linux 58 · unix 48 · macos 13 · windows 13 ·
android 8 · ios 8`. **macOS is not an outlier in volume.** The asymmetry is in *coverage*: the host
compiles the Linux and `unix` arms, the mingw check compiles the Windows arm, and **neither compiles
the macOS arm** — which is 1 of 13 shipping sites.

**`#[cfg]` versus `cfg!` — the separation that makes the fix cheap.** Only **2** executable `cfg!`
expressions name macOS, and **both are blind-spot-free by construction**, because a `cfg!` is
evaluated at runtime and *both arms are type-checked on the host*:

- `src-tauri/src/commands/autostart_launch.rs` — `cfg!(any(target_os = "macos", windows))` inside
  `pub(crate) fn hidden_launch_supported() -> bool`; both arms are `bool` literals.
- `src-tauri/tests/provider_headers.rs` — `if cfg!(target_os = "macos") { "/usr/bin/false" } else
  { "/bin/false" }`; both arms are `&str`.

**The repo already knows this and has a name for it.** ADR 0061's Consequences, verbatim:

> **Platform-dependent behaviour now needs a `cfg`-free seam, and this one is the template.**
> `key_focus_grab_needed(is_windows: bool, …)` takes the platform as an argument. A
> `#[cfg(windows)]` arm cannot be tested by the platform that ships the fix, and CI on
> Linux/macOS is silent about it.

The template is implemented (`key_focus_grab_needed(cfg!(windows), &trigger)` at the call site),
`build.rs` follows the same shape (`std::env::var("CARGO_CFG_TARGET_OS")` rather than a `#[cfg]`),
and `autostart_launch.rs` does too. **The one site that caused this incident is the one site that
was not converted.**

**The `Reopen` arm cannot be converted wholesale** — `tauri::RunEvent::Reopen` genuinely does not
exist on non-macOS, so a `cfg`-free *pattern match* is impossible. But the arm's **body** is one
call: `raise_attention_window_inner(handle)` behind a `!*has_visible_windows` test. The decision is
already pure; only the pattern is impure. A seam that takes `has_visible_windows: bool` (or a
`ReopenAction` enum) makes the decision type-checked and testable on every host, leaving the
unreachable surface to the two lines that *must* reference the macOS-only variant. **That shrinks
the blind spot from "an arm" to "a two-line irrefutable match", and a match's exhaustiveness is
checked by the compiler on every platform.**

**What the mingw check additionally misses.** It compiles with `target_os = "windows"` and
`unix = false`, so `#[cfg(unix)]` is stripped too — and 19 files under `src-tauri/src` are gated on
`unix`/`linux` at top level, including `attention/delivery/bus.rs` (the D-Bus notification
transport). **The two local proofs together cover 2 of 3 platform arms.** Ran green, `Finished dev
profile in 1m 49s`, *with the macOS arm present and never examined* — the mechanism is cfg-stripping
before name resolution, not a lint.

**Correction to the card's framing on what "invisible" means.** A *syntax* error inside a false
`cfg` **is** reported (measured, rustc 1.99.0: `let }` → `error: expected pattern`, exit 1), because
cfg-stripping is an AST folder running after parsing
([rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/appendix/stupid-stats.html),
[reference](https://doc.rust-lang.org/reference/conditional-compilation.html)). A *type* error is
not (`let y: u32 = "x"` → exit 0). So the blind spot is **semantic only** — which is precisely the
class PR #277 hit, and precisely what a `cfg`-free seam recovers.

---

### §4 Direction 2 — the gate exists, is free, and is aimed at the wrong hole

**An active ruleset already exists on `main`** — verified live this session:

```
$ gh api repos/archimedes-codes/archimedes/rulesets
[{"enforcement":"active","id":23875921,"name":"default"}]
$ gh api repos/archimedes-codes/archimedes/rulesets/23875921 --jq '.rules | map(.type)'
["deletion","non_fast_forward"]
```

`branches/main/protection` → 404 "Branch not protected" is true but **inconclusive** — the modern
mechanism is the ruleset, and it is active. It carries **no `required_status_checks` and no
`pull_request` rule**, so `main` can be pushed to directly and merged with any CI result. The repo
is **public** (so rulesets and Actions are free) and this session holds `admin: true`.

**The check-run name a required check would use, verbatim:**

```
Lint, test, and build (macos-latest)
```

(from `ci.yml`'s `name: Lint, test, and build (${{ matrix.os }})`; confirmed against a red commit
and a green one.)

**But the measurement that reframes the card — CI gates nothing today.** Joining merged PRs to
their run data on `head.sha`:

| | |
|---|---|
| matched / merged PRs | 42 / 99 |
| **merged with a RED run on their head SHA** | **9** |
| **merged before their own CI run finished** | **5** |

PR #263 is the clean case: its only run concluded `failure`, and it merged **1544 s (25.7 min)
before** that run finished. And on the card's own PR — merge commit `9e8f6aa9` had all three
matrix legs `in_progress` **at the instant of the merge**.

The mechanism is `ci.yml`'s trigger block: `on: push: branches: [main, feature/*]` **plus**
`on: pull_request`. A push to any `feature/*` branch with an open PR fires **two** full 4-job
workflows, and the second run's verdict is discarded by whoever merges the first. **That, not the
macOS cfg, is the dominant failure mode** — 9 red merges in 42 against one macOS compile error ever.

> **Rate caveat, stated plainly:** only 42 of 99 merged PRs matched run data (GitHub returns
> 100 runs/page; three pages ≈ 300 runs do not cover all 99 histories). The three headline cases
> are individually verified by run id, so the **direction** holds; the **rate** is INFERENCE.

**Gate shapes, ranked:**

| Shape | Cost | Catches | Silent-pass risk | Verdict |
|---|---|---|---|---|
| **Fix the double-trigger** (drop `feature/*` from `on.push.branches`, or add `concurrency` to cancel the loser) | ~2 YAML lines | the mechanism behind **9/42 red merges** | low | **Cheapest real win, and it is not on the card** |
| **Required status check** `Lint, test, and build (macos-latest)` on the existing ruleset | ~4 JSON lines, 0 CI min | PR #277's exact case, at merge | **medium**: rename drift → a PR blocks *forever* on a name that never appears (socially worse than red); a *skipped* leg never expands `${{ matrix.os }}` | Available, cheap. Adopt only with the static per-OS job split below |
| **+ static per-OS job names** (the pnpm pattern) | ~3 job stubs + a composite action | as above, minus the skipped-leg hazard | low | Do **only if** the required check is adopted |
| **Local script**: diff adds macOS `#[cfg]` **and** macOS leg not provably green | ~40–80 sh lines + a fixture harness | same case, *before push* | **highest**: `gh` absent / rate-limited / **timeout** / zero-check-runs all look green if you branch on output | Reject — see below |
| **CI job re-running clippy for darwin** | SDK plumbing | would catch it, if it ran | n/a | **Reject** — §2, reproduced |
| **Reorder steps so the compile is early** | 0 | nothing new | — | **Already satisfied** — see below |

Two of those rejections are worth keeping as findings:

- **The local `gh` script is worse than no gate here.** A commit whose checks have not started
  returns `{"total_count":0}` with **exit 0**; a script asking "are any macOS checks failing?" and
  grepping for `failure` gets no match and reports **green**. Observed live. `gh` also writes its
  error body to **stdout**, so `n=$(gh api … | jq length)` yields `1` from an error object's keys on
  *every* failure, and in this sandbox `gh` was repeatedly observed to print then hang. The gate
  would have to invert its default (no answer = red), which makes it unusable offline — and this box
  has no macOS host, so offline is most of the time.
- **Step ordering is already optimal.** `cargo clippy --all-targets -- -D warnings` is **already the
  first step that compiles the crate**. On the actual red run the macOS leg failed in **2 min 38 s**
  (clippy itself: 92 s) — there was no 13-minute build preceding it; those figures are *green* runs'
  totals including `cargo test` and `pnpm test`.

**Precedent cuts both ways, and the counter-precedent matters.** `tauri-apps/tauri`,
`tauri-apps/tray-icon` and `alacritty` all use **CI matrices with no Linux→darwin cross-compile at
all** — Tauri's `lint-rust.yml` runs `cargo clippy --target …` per native OS row, and its Android
row uses `cross`. So Direction 1 has no upstream precedent in this ecosystem. Against that,
`tailscale/tailscale-rs` explicitly **excludes** macOS from PR/push workflows and runs it on
nightly only — a project with the same shape deciding macOS should *not* block PRs. This repo is
being asked to reverse that trade.

---

### §5 What the documentation currently claims — three live defects

1. **`rust-toolchain.toml` states something false about the workflow it pins.**
   ```
   # place the pair is reliably recorded. No `targets`: every job builds its own
   # host (ci.yml is Linux-only, release.yml runs one OS per job), so nothing
   # cross-compiles.
   ```
   **"ci.yml is Linux-only" is false** — `ci.yml` runs
   `os: [ubuntu-latest, windows-latest, macos-latest]` and its own comment says *"Every OS this app
   ships on runs the FULL AGENTS.md bar, not just Linux."* Two files state opposite facts about the
   same workflow. **"Nothing cross-compiles" is also false at the tag**: `release.yml` runs
   `--target universal-apple-darwin` and does `rustup target add aarch64-apple-darwin
   x86_64-apple-darwin` by hand — *because* `rust-toolchain.toml` lists no `targets`. This is a
   defect in the file every job reads first.

2. **`AGENTS.md` gives Windows an honesty rule and gives macOS nothing.** The Windows bullet is
   explicit: *"never describe Windows behaviour as behaviourally verified from this machine."* The
   only macOS mention in the whole file is the product line ("a cross-platform (Windows / macOS /
   Linux) Tauri 2 app"). **There is no rule of the form "there is no macOS proof and here is what
   that means"** — on the platform with strictly *less* local coverage. That silence is the
   documentation half of the card's Direction 3, and it is real.

3. **`ci.yml`'s own comment names the wrong gates.** It records the hazard as
   *"`#[cfg(unix)]`/`#[cfg(target_os = "linux")]` hygiene that only a Windows/macOS compile proves"*
   — the two arms the local checks **do** cover — and never names `#[cfg(target_os = "macos")]`, the
   one neither covers. The comment is right about the mechanism and incomplete about the case.

Also found, and it is the clearest instance of the card's thesis: **ADR 0141's Amendment claims
"What is verified is that the arm compiles."** At the tree where that was written, the arm **did
not compile** — the fix commit is titled *"the four compile errors that made PR #277's macOS leg
never build"* and its body says the arm *"has never compiled anywhere."* A claim of compilation
verification was made **by an instrument that cannot compile it.** Worth correcting when that file
is next touched — noting that `docs/decisions/` is under the owner's condensation regime (AGENTS.md:
never renumber, never rename, and an in-place edit needs the superseding ADR).

**No existing document covers this topic.** `grep -rln -i 'blind spot|never compiled|no macOS
host' docs/` → 20 files, all incidental. `docs/features/*-known-gaps.md` is the sanctioned home
(AGENTS.md: *"a durable fact or accepted defect goes to `docs/features/`"*), 13 of 14 carry
identical `status` / `last-verified` / `verified-by` front-matter, and
`docs/features/autostart-into-tray-known-gaps.md` is the closest topical neighbour.

⚠ **Terminology trap:** `CONTEXT.md` defines **Gate** as *"A Session's paused-on-the-user wait for
an answer"* — a prompt, not a build gate. A new document should say "the local build bar" or "the
macOS compile arm", never "the macOS gate".

---

## Evidence

**Local, re-run this session or by a dispatched angle against this tree** (`9e8f6aa9`, worktree
`archimedes-macos-cfg-blindspot`, branch `feature/macos-cfg-blindspot-research`):

- `cargo check --target aarch64-apple-darwin --lib` → **exit 101, 13 s**, 0 workspace crates
  compiled; first root cause `cc: error: unrecognized command-line option '-arch'` in
  `objc2-exception-helper v0.1.1`'s build script. Reproduced by **two independent angles**.
- `cargo tree --target aarch64-apple-darwin -i ring` → **exit 0**; `ring v0.17.14 ← rustls ←
  {reqwest, hyper-rustls, tauri-plugin-updater} ← archimedes`. **Settles the §2 contradiction.**
- `cargo check --target x86_64-pc-windows-gnu --all-targets` → **green** (`Finished dev profile in
  1m 49s`) with the macOS arm present and never examined.
- `cargo check --target x86_64-apple-darwin --lib` → `error[E0463]: can't find crate for 'core'`
  (target not installed; fails before any build script).
- `rustup target list --installed` → `aarch64-apple-darwin`, `x86_64-pc-windows-gnu`,
  `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`. `zig`, `cargo-zigbuild`, `cargo-xwin`,
  `osxcross` all **absent**.
- `rustc 1.99.0`: false-`cfg` **syntax** error → exit 1; false-`cfg` **type** error → exit 0.
- `gh api …/rulesets` → active ruleset `23875921`, rules `["deletion","non_fast_forward"]`;
  `gh api …/branches/main/protection` → 404. Repo `public`, permissions `admin: true`.
- `gh api …/commits/6cc65a66/check-runs` → 9 check-runs; `Lint, test, and build (macos-latest)`
  `failure`, other legs `success`.
- `git merge-base --is-ancestor 4285e516 main` → **NO**.

**Web / upstream** (all checked 2026-12-12): Apple *Xcode and Apple SDKs Agreement* §1/§2.2/§2.7
(apple.com/legal/sla/docs/xcode.pdf); rustc book platform-support and tier policy;
rust-lang/rust#129432 (*"`SDKROOT`/`DEVELOPER_DIR`: Linking… ideally `cargo check` shouldn't be
influenced by them at all"*); rust-lang/rfcs#3748 (open), rust-lang/cargo#15529 (open), RFC 4013
(unimplemented), RFC 3477 (`cargo check` catches only a subset); rust-lang/rfcs#3841 (x86_64-apple-
darwin → Tier 2, merged); `cross-rs/cross` README; `tpoechtrager/osxcross-open-sdk` + `docs/TESTED.md`
(live-verified); `tauri-apps/tauri` and `tray-icon` and `alacritty` CI configs; `tailscale/
tailscale-rs` ci.yml; `pnpm/pnpm` pacquet-ci.yml (the static-job-name pattern).

**Credibility note:** every load-bearing claim rests on official source, a live `gh` read, or a
command run in this session. Blog/Q&A sources (Stack Overflow, individual docs sites) were used
only to corroborate and are labelled as such in the angle reports.

---

## Unresolved Contradictions

1. **`osxcross-open-sdk` coverage — unresolved, and it is the only open door to Direction 1.**
   `OpenAntiGrav` reports `cargo check --target aarch64-apple-darwin` passing on Linux with no SDK;
   `orrery` reports the identical command failing on `ring`'s C. Both honest; the difference is the
   dependency graph. **For this repo the question is settled (fails — `ring` is in the graph)**, but
   whether the open SDK would satisfy `ring` + `libsqlite3-sys` + `rquickjs-sys` is **unmeasured**.
   Its `TESTED.md` shows no Foundation/AppKit headers, and the project is 17 days old.
2. **Whether the org wants required checks.** This session holds `admin` and could add them.
   Whether a required check on a solo-maintainer repo is net-positive given a **24-minute median
   CI wait** is a judgement this report does not make.
3. **The 5/42 and 9/42 merge rates** rest on a 42-of-99 matched subset (§4). Direction verified,
   rate not.
4. **`cargo clippy --target <cross>` vs `cargo check`** — `simee` says clippy type-checks too;
   `iron-monitor` prescribes `check`. No authoritative source found on whether clippy's lints fire
   identically under `--target`. Immaterial given §2, but unverified.

---

## Gaps

| # | Gap | Mark |
|---|---|---|
| G1 | `x86_64-apple-darwin` with std installed — never measured (needs a download). Expected to hit the same C wall | INFERENCE |
| G2 | The census filtered on the token `macos`. A `#[cfg(not(target_os = "linux"))]` site **admits macOS without naming it** and would be invisible to that instrument. A full per-target evaluation of all 243 predicates was not completed (a `cfg_attr(mobile, …)` site tripped the tokenizer) | **SPECULATION — the largest unmeasured item, and it could change §3's "1 production site"** |
| G3 | Whether `osxcross-open-sdk` would let this repo's graph type-check. Unmeasured | UNMEASURED |
| G4 | Angle 1's sandbox degraded mid-run (SIGKILLs), so its fake-`cc` run may not have reached `src-tauri` on a normal host. Does not change the verdict — `ring` needs real objects and `-arch` needs Clang either way | sandbox artifact, not a repo property |
| G5 | The 9/42 and 5/42 rates (§4) | INFERENCE on rate |
| G6 | `cargo test` was **never run** on the macOS leg for PR #277, so no macOS *behavioural* claim in this report is evidence. Nothing here says the app works on macOS | VERIFIED absence |

---

## Recommendation and next step

**Do all three of these, in this order. None requires a toolchain, an SDK, or an owner action.**

**1. Convert the one production site to ADR 0061's `cfg`-free seam — this is the fix that meets the
card's "done when".** The `RunEvent::Reopen` arm's decision is already one pure call
(`raise_attention_window_inner` behind `!*has_visible_windows`); only its pattern is impure. Pull
the decision into a `cfg`-free function taking the platform as data, leaving an irrefutable
two-line match on the macOS-only variant. The compiler then checks that decision **on every host**,
the existing pin test stops being macOS-gated, and — the part that matters — **the class of defect
stops existing rather than being detected.** The repo has the template, the vocabulary, and two
prior applications. *This is the one item worth planning from this report.*

**2. Fix the double-trigger in `ci.yml` (~2 lines).** `on.push.branches: [main, feature/*]` plus
`on.pull_request` fires two full workflows per push and discards the second's verdict — the
mechanism behind 9 red merges in 42 measured PRs. Cheapest real win available, and it is not on the
card. Optionally pair it with a required status check on `Lint, test, and build (macos-latest)` on
the existing ruleset — but adopt the **pnpm static-job-name pattern** at the same time, or rename
drift turns a red build into a PR that blocks forever on a name that never appears.

**3. Correct the documentation, and record the negative claim.** Three defects, all cheap:
`rust-toolchain.toml`'s false "ci.yml is Linux-only / nothing cross-compiles"; `AGENTS.md`'s
macOS silence next to its explicit Windows honesty rule; and `ci.yml`'s comment naming the two
gates the local checks *do* cover. Then a `docs/features/macos-cfg-known-gaps.md` in the existing
3-key front-matter convention, carrying the negative claim where a plan and a reviewer will read
it — and ADR 0141's "the arm compiles" corrected when that file is next touched.

**Rejected, with reasons on the record:** Direction 1 (no lawful, available SDK; `ring` has no
escape; two workarounds measured failing); the local `gh` script (worse than no gate — a not-yet-
started run reports green, and `gh` fails silently in this sandbox); the CI darwin-clippy job
(reproduced blocker); step reordering (already optimal — red arrived in 2 min 38 s).

**Plan the work from this report, starting with item 1.** Items 2 and 3 are line-scale and could
ride the same branch; item 1 is a behaviour change with a test, so it wants the `specify` →
`implement` path from the card.

---

**Re-measured 2026-12-13 (card #113): item 2 landed — the `on.push` half of it — and the COST it
claimed was refuted, though its mechanism was confirmed at scale.**

Three sentences above go stale, and all three are **left as written on purpose**: this is a dated
research record, each figure was true when it was measured, and the convention this file's siblings
use is a dated re-measurement appended at the end rather than an in-place rewrite (precedent:
`docs/research/board-notes-success-ink-the-three-notes-lose-amber.md`'s 2026-12-12 block, which says
outright that the sentence above is left as written for exactly this reason). One artifact to
name: the append's lone diff deletion is that same "no newline at end of file" artifact — the
base file ended `.` with no trailing newline, so appending re-emits its last line, and the base
is a **byte-identical 34,791-byte prefix** of this file. The three sites, in the order they
appear:

1. **§4's mechanism paragraph and its "dominant failure mode" claim.** The mechanism is **confirmed,
   and confirmed at scale**: `on: push: branches: [main, feature/*]` plus a filterless
   `on: pull_request` did fire two full runs per push, and measured over the last 300 `ci.yml` runs
   that was **96 duplicates — 32.0 % of all runs and 95.0 % of that window's 101 `feature/*`
   pushes**, costing **4,197 runner-minutes on the duplicate legs = 413 min/day**. What did *not*
   survive is the attribution built on top of it: **"That, not the macOS cfg, is the dominant failure
   mode — 9 red merges in 42"** is a **rate over 42 of 99 merged PRs**, and this report's own
   rate-caveat block already called that rate INFERENCE while verifying the three headline cases
   individually by run id. Measured over a wider window, those merges were **human latency, not the
   duplicate**: **0 of 25** duplicated merged PRs merged while the later leg was still in flight, the
   two legs' required-check conclusions land a **median 3.3 min** apart, and human merge lag is a
   **median 10.2 min** with a **max of 848 min**. PR #263's 25.7-minute head start is real and is a
   latency case, not a duplicate case.
2. **The gate-shapes table row "Fix the double-trigger … ~2 YAML lines / the mechanism behind 9/42
   red merges".** The **cost** column was right — the shipped change is one word inside one list. The
   **catches** column was the refuted figure, for the reason in (1). And the row's parenthetical
   alternative, *"or add `concurrency` to cancel the loser"*, is now measured rather than speculated:
   **no concurrency shape can do it.** `github.ref` differs per event (`refs/heads/<branch>` against
   `refs/pull/278/merge`), so both halves of any group key differ; a key that *does* unify
   (`ci-${{ github.head_ref || github.ref_name }}`) still only cancels, queues or pends — nothing
   suppresses a run — which one leg is cancelled is **not deterministic**, and `cancelled` sits
   outside the success set, so it **blocks the merge**. Strictly worse than two runs.
3. **Recommendation item 2 ("Fix the double-trigger in `ci.yml` (~2 lines)").** Done, with the
   narrowing this report's Option A describes: `on.push.branches: [main]`, `pull_request:` left
   filterless, no `paths:` filter on either trigger (a filter-skipped workflow leaves required checks
   **Pending** and blocks merges), and the `concurrency:` block kept untouched for its
   `cancel-in-progress` half. This report also predicted the other half of item 2 — the required check
   on `Lint, test, and build (macos-latest)` — **and that part has since landed**: ruleset `23875921`
   carries it as of `2026-12-12T09:31:47+02:00`, which is what §7.1 of
   `docs/features/macos-cfg-known-gaps.md` records. The static per-OS job split it demanded was
   **declined** (card #112), so the name-assertion step inside `ci.yml` is what stands in its place.

**What this report did not have, and what changed the decision.** Both runs' check runs land on the
**same commit** — the PR head SHA. Verified on head `4f4733a1` (PR #286): eight identically named
check runs on one commit, four per run. Two same-named check runs on one commit are **one required
context**, because GitHub's rule is name-only matching (*"Required status checks do not take
workflow, matrix, or event trigger types into account"*). So there was never a second verdict to wait
for and never a second gate to satisfy, which is why the merge-latency claim above is refuted rather
than merely unproven. The genuinely dangerous number is elsewhere: the two legs **disagreed about the
required context in 22 of 96 pairs (22.9 %)** — same commit, opposite verdicts — though all 22 predate
the ruleset and **0 of 13 post-ruleset pairs** disagreed.

**Still unmeasured after the change**, named rather than closed: the disagreeing-legs probe (a
`feature/*` branch with a PR open, one leg engineered red and one green, merge attempted — it is no
longer a prerequisite, because there is no second leg left to disagree with, and a future reintroduction
of one must run it first); the identity of a `cancelled` step (`gh api …/actions/jobs/<id>` returns
`"steps": []` for a cancelled job); and the post-merge `main` run's verdict.

**Where the record now lives:** `docs/agents/ci-trigger-deduplication.md` carries the decision, the
four rejected shapes and the observed-outcome placeholder. The full measurement is
`docs/research/ci-duplicate-runs-the-merge-gate-hazard-is-untested-not-present.md`, written on branch
`feature/ci-duplicate-runs-research` and **not merged to `main`** at the time of writing — and it is not in
this checkout either, so its absence is not evidence against any figure above;
`docs/agents/ci-trigger-deduplication.md` is the durable copy.
