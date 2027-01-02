# AGENTS.md

Archimedes Desktop — a cross-platform (Windows / macOS / Linux) Tauri 2 app
that runs coding agents in-process — the desktop's own Rust runtime is the
**default** Agent harness (a native session, ADR 0022); external harnesses enter
only as user-configured ACP processes (ADR 0143). Rust backend (`src-tauri/`)
+ React 19 / TypeScript frontend (`src/`). See `CONTEXT.md` for terminology
and `docs/decisions/` for ADRs.

This file is the always-loaded half: the build bar, the conventions, and the
one-line form of every trap that changes how you work. **The evidence behind
those traps is in `docs/agents/` — read the linked file when the one-liner is
not enough, not before.** Splitting on "is this needed while writing code?"
keeps this file small enough to actually be read on every turn.

| File | Read it when |
|---|---|
| `docs/agents/flake-registry.md` | a test went red and the diff does not plausibly reach it |
| `docs/agents/test-counts-and-splits.md` | you are proving "no test was lost", or splitting a test region |
| `docs/agents/census.md` | you are about to quote a `grep -c` count of code |
| `docs/agents/file-size.md` | you are splitting a file, or about to change a size threshold |
| `docs/agents/repo-gotchas.md` | you are trusting `gh api`, `git check-ignore`, a cross-package move, a `docs/roadmap/` deletion, or a runner label |
| `docs/agents/releasing.md` | you are cutting a release |
| `docs/agents/publishing-crates.md` | you are publishing the engine crates to crates.io |

## Build & Testing

Everything validates from the repo root — the frontend with `pnpm`, the Rust
workspace with `cargo`. A branch is ready to merge when all of these are
green:

| What | Command | Where |
|------|---------|-------|
| Frontend unit tests | `pnpm test` | repo root |
| Frontend type-check + build | `pnpm build` | repo root |
| Rust tests | `cargo test` | repo root (the workspace) |
| Rust lint | `cargo clippy --all-targets` | repo root (must be 0 warnings) |
| Rust formatting | `cargo fmt --all -- --check` | repo root |

`make check` runs exactly this bar, in that order, fast-fail.

### Manually running paid Windows and macOS CI

Ubuntu and Shell scripts run the full suite (Rust tests, clippy, fmt, Vitest,
and frontend build) on normal PR events. Windows (`windows-ci.yml`) and macOS
(`macos-ci.yml`) run on PR open and on pushes to main when Rust/workflow paths
change, and run `cargo clippy --all-targets` plus platform-scoped Rust tests
(`scripts/run-platform-tests.sh`) without duplicating frontend tests or `cargo fmt`.
Later PR commits skip both paid jobs. To test the current head (including on
non-Rust PRs), use **Files changed → Review changes → Comment** and submit
exactly `/run-windows` or `/run-macos`. Use separate reviews to request both.
The workflow must be on main for review triggers to work.

Each manual job runs only for an `OWNER`, `MEMBER`, or `COLLABORATOR` reviewing the
current PR head in the same repository. As a named-operator exception,
`danielcherubini` may also trigger it with a `CONTRIBUTOR` association when the
review user login is exactly `danielcherubini`; no other `CONTRIBUTOR` user is
allowed. An approval, an old-head review, a fork PR, or another comment body
does not start it. A skipped check provides no platform verification.
Paid-runner prerequisites remain a human-admin responsibility.

`pnpm build` is `tsc && vite build`, and `tsconfig.json` sets `noUnusedLocals:
true` — so an import left behind by deleting its last JSX use is a **build
failure** (`error TS6133: 'X' is declared but its value is never read`, exit 2;
measured with a throwaway file, not inferred).
There is no eslint / biome / prettier dependency, config file, or CI step, so
this is the FRONTEND's only unused-code gate — Rust's equivalent is `cargo
clippy --all-targets -- -D warnings` in the same CI job, a different language's
gate and not a substitute.

`tsc` is invoked plain, so it checks `include: ["src"]` — which DOES include
`src/**/*.test.ts` and `.test.tsx` — and it does NOT build the
`tsconfig.node.json` reference, so `vite.config.ts` is outside `pnpm build`
entirely: an unused local there is invisible. **When removing a component:
delete the block first, then re-grep each symbol it used before dropping the
import line** — the reverse order breaks the build mid-edit with no hint which
block still needed it.

Run `cargo …` from the repo root, not from `src-tauri/`: `src-tauri` is one of
EIGHT workspace members, not the only one, and a `cd`-scoped run checks one
eighth of them. The reason is newer than the old one and different in kind — the
engine used to be a **crates.io-pinned** dependency in this checkout, so a
member-scoped run was the same suite either way; it has since moved IN as seven
members under `crates/` (the engine's own CI, `archimedes-codes/fulcrum`, is
retired and no longer runs them). So the discipline underneath is unchanged: a
command that checks less than you think still exits 0, so read what a run
actually selected.

`cargo test -p fulcrum-harness` **fails here** — but not the way this used to
warn: the package `did not match any packages`, because the rename came with the
move and nothing in this repo carries the old name. The engine IS a member now,
so `cargo test -p archimedes-codes-harness` (the umbrella) and its six
sub-crates build and run their own tests from here, in this workspace, with no
clone and no `.cargo/config.toml`.

When a change moves code between the two packages, what matters is test
**names**, not totals, and **any test count is compiler-derived or it is
wrong**. The instruments, the two ways a grep disagrees with them, and how to
prove a move lost nothing are in
`docs/agents/test-counts-and-splits.md`. The short form: enumerate with `cargo
test -- --list`, prove **loss = 0**, and never assert a total. The same rule
governs a filter: `cargo test --lib <filter>` that matches nothing prints
`0 passed; … filtered out` and still exits 0, so the evidence is **both** a zero
exit **and** a non-zero pass count — the count alone would accept `5 passed; 1
failed` at exit 1, and the exit code alone accepts the zero-match run — measured
in `docs/agents/repo-gotchas.md`.

**The Rust compiler is pinned** in the repo-root `rust-toolchain.toml`, so plain
`cargo …` from the repo root (the workspace) is the pinned one — CI installs
from that same file rather than naming a version. Do not float it: a newer rustc
adds lints, and a lint CI hits that a local toolchain cannot see reddens `main`
unreproducibly.

**`@tauri-apps/cli` is pinned** to the exact `tauri` version in the repo-root
`Cargo.lock` for the same reason: the CLI *is* the bundler that writes the
AppImage/deb/dmg/NSIS artifacts, so a Rust-side Tauri bump must move it in the
same commit. A floated CLI changes shipped output — desktop entries, bundle
metadata — that no local build reproduces. The reason is live, not historical:
an older CLI exports the now-deprecated `STATIC_VCRUNTIME` (2.11.4 still does,
2.12.2 no longer does) and a newer `tauri-build` turns that into a
`cargo:warning=` (`tauri-build` 2.7.2 — that crate's own `tauri-build/src/lib.rs:939-941`, in
your cargo registry, NOT a path inside this repo: this checkout's `src-tauri/src/lib.rs` has a
line 939 and it is the closing `);` of an unrelated magic-link test, and the pinned engine
crate's `src/lib.rs` is far too short to have one at all). The skew is easy to miss because cargo replays a build
script's stored warnings from before the fix, so check the two versions rather
than trusting the warning.

The `pi-archimedes` monorepo (the agent-side extension suite, a separate repo)
is validated with `pnpm test` + `pnpm -r exec -- tsc --noEmit` from its root.

## Releasing

See **`docs/agents/releasing.md`** — the ceremony in execution order, including
the two skill-executable steps the `release` skill cannot derive on its own
(third-version-file bump, and the human pass over the release notes).

The three rules worth knowing before you open that file:

- **The version lives in THREE files** — `package.json`, `src-tauri/Cargo.toml`
  and `src-tauri/tauri.conf.json`. A bumping tool finds the first two; the third
  is Tauri's bundle version and it is the one the updater reads, so leaving it
  behind makes the updater see the previous release as "already newer".
  `scripts/check-versions.sh` fails any PR where the three disagree.
- **A `feat:` in the payload does NOT force a minor bump.** The level tracks
  whether the release is worth upgrading for, not commit subjects — a `feat`
  that adds no UI surface and changes no API may ship in a patch. `breaking!:`
  is the one thing that must force a major. When a payload looks minor- or
  major-sized, **ASK** before tagging: the tag is the irreversible half.
- **A draft is not a shipped release.** The updater endpoint
  (`/releases/latest/download/latest.json`) serves only a published,
  non-prerelease release, so `release.yml` publishes LAST.

The human-facing half — keypair creation, the two signing secrets, verifying the
keypair before tagging (a mismatch is **warn-only** in CI), unsigned local
builds, and the Linux DMABUF variables — is `README.md`'s `## Releasing`.

## Publishing the engine crates

A **completely separate ceremony** from the one above, and it is easy to confuse
them: `releasing.md` ships the app, this ships the seven `crates/` members to
crates.io.

See **`docs/agents/publishing-crates.md`**. Three rules before you open it:

- **It is manual, on one machine, and that is the security posture.**
  `CARGO_REGISTRY_TOKEN` lives in the owner's interactive shell and there is
  deliberately no `~/.cargo/credentials.toml`. A CI publish workflow cannot read a
  local shell env, so there is no workflow — do not add one.
- **crates.io has no delete.** A version can be yanked but stays downloadable and
  the number is burned. `fulcrum-harness` 0.12.12 is an orphaned name on the
  registry forever. A **partial** publish failure is therefore the worst state
  available, and the doc has the procedure for it.
- **The engine's version (`0.12.x`) and the app's (`0.21.x`) are independent
  lines.** `check-versions.sh` refuses to compare them, on purpose.

## Conventions

- **TDD**: write the failing test first, confirm it fails, then make it pass.
- **Squash-merge** feature branches into `main` (one commit per feature).
- **A poisoned mutex: recover when the lock guards independent per-key state,
  panic when it guards one shared resource.** The discriminator, not a
  preference: `unwrap_or_else(|p| p.into_inner())` when the guarded data is a
  map of independent per-key rows (one poisoned entry must not wedge the
  others), `.expect(…)`/panic when the lock guards a SINGLE shared resource a
  panic may have left genuinely unusable. **Both existing behaviours are
  correct and must not change.** The session registry recovers (see the comment
  block above its per-session state accessors in
  `src-tauri/src/agent/session/mod.rs`); the `storage/db/` unit panics because
  `Db` holds ONE `rusqlite::Connection` in a `StdMutex` and a panic
  mid-transaction can leave that single connection unusable. **No site count and
  no sibling count is quoted here, on purpose** — this file is loaded on every
  task, and the count moves whenever a verb is added — this branch's own
  guard/run-record commits added sites to it, and `docs/agents/census.md` keeps
  the dated provenance for the figures it has carried. Measure it when you need
  it, with the
  comment-anchored command `docs/agents/census.md` gives:
  `grep -rn 'expect("db mutex poisoned")' src-tauri/src/storage/db/*.rs | grep -vc '://'`.
  Name which spelling you ran. The two-stage grep prints a different number from
  the bare one (`… | wc -l`), because `grep -n` prefixes each line with
  `path:NN:` and a comment line that begins with `//` at column 0 therefore
  contains the substring `://` — so `grep -v '://'` drops exactly the per-file
  `WHY THIS FILE PANICS` headers that QUOTE the pattern, and keeps every real
  call site. That is also its limit: a quoted occurrence sitting in an INDENTED
  comment survives the filter and inflates the "production" figure, so the number
  is anchored, not proven production. **Any NEW
  panic-on-poison site must carry a one-line rationale for why its resource is
  single and shared** — `record_messages_batch` is the in-repo example. The
  arithmetic, the per-file split, and the way each grep disagrees are in
  `docs/agents/census.md`.
- **Keep files small: 600–800 code lines is the breakpoint, and the preference is
  to split, not to keep.** A file past that band is a **context tax paid on every
  read** — it swallows the window and gets `grep`'d instead of read, which is the
  failure this rule exists to prevent. **The default move is to extract, not to
  add:** put the seam in a small file (a trait / interface / types module that
  reads in one screen) and push the per-subject bodies into siblings named after
  their subject — `storage/db/` is the in-repo worked example (`seams.rs` 92
  holds the trait wiring, `board.rs` / `tasks.rs` / `stages.rs` / `messages.rs`
  hold the SQL, all 155–336), shipped as PR #215. In TypeScript the twin is
  `types.ts` plus one module per subject. **Split on a subject boundary** — that
  is still what makes a split *correct*, and size alone with no subject to
  separate is the one case not to split (`errors.rs` was deliberately left alone
  for exactly that reason). **Subject count still decides whether a split is
  DONE**: no `describe` / `#[cfg(test)]` block may hold more than ~25 unrelated
  tests (`docs/agents/test-counts-and-splits.md`). **The instrument is code
  lines** (comments/blanks stripped, inline `#[cfg(test)]` **counted**) — NOT raw
  LOC, which runs **40–60 % larger** on these files (code lines are 62–71 % of
  raw), so an editor showing 800 lines is ~520 code lines. `scripts/check-file-size.sh` enforces it as a **ratchet**:
  **production gate 800** (seed 700, `scripts/file-size-baseline.txt`), **test gate
  1,000** (seed 1,000, `scripts/file-size-baseline-test.txt`) — the test class keeps
  its own higher number because ADR 0112 chose it to close a *relocation* dodge, not
  as a size opinion. A baselined file may not grow by even **one** code line; a rise
  is a `--update` diff a reviewer sees, never a threshold someone edits. **So CI
  refuses at exactly the top of the band.** A red here is one of two things: a
  production file **over 800 code lines with no ledger entry** — split it by subject,
  do not add the entry — or a **baselined file that gained code lines**, which is a
  decision you justify in the PR body or undo. No test source is excluded,
  so a test region is governed **wherever it lives** — inline, in `foo/tests/`, or a
  `*.test.ts(x)` sibling — and the test-class gate is what closes the relocation
  dodge. `scripts/check-lib-size.sh` checks `src-tauri/src/lib.rs` alone — the file
  with the least headroom and no local gate — so run it locally instead of waiting
  for CI. Mirror naming per ADR 0113, test-class boundary per ADR 0112 (both in
  `docs/decisions/`, by filename). **Size is NOT a defect predictor** — fix density
  is non-monotonic (600–1000 worst at 2.61 fixes/kLOC, 1000+ better at 1.79),
  size↔churn is r = 0.057 (measured at `b19dfe2e`, PR #202's squash on `main` —
  the census's own base `4c06b1de` is off-`main`, reachable only from
  `refs/remotes/ghpull/202`; instrument: pre-`#[cfg(test)]` raw size against
  pathspec-limited `git log --numstat` churn; a dated +0.040 follow-up at
  `f343d98a` left that conclusion intact and strengthened it), and 0 audit
  findings attribute a defect to length.
  **Split for navigability and read cost, never because you think long means buggy.**
  Bands, the raw-vs-code conversion, and the threshold history: `docs/agents/file-size.md`.
- **Docs**: durable design decisions live in `docs/decisions/NNNN-slug.md`
  (ADR format); the condensation convention that now governs that directory — ADR 0140, and the
  `## ADR archive: condense in place, slug-preserved` section of this same file — is stated only
  there. In-flight plans live in `docs/roadmap/<feature>.md` and are deleted on
  ship. Anything a roadmap records that must survive that deletion
  moves while the branch is still open — a durable fact or accepted defect goes
  to `docs/features/` (see `docs/features/mcp-known-gaps.md`) or an ADR, not to
  a comment in the plan.
- **Planning**: when expanding a roadmap task into a plan (`specify`), dispatch
  the `researcher` agent definition (`subagent` with `agentName: "researcher"`)
  rather than a config-less dispatch.
- **A plan that consumes a predecessor must tell the implementer to VERIFY it,
  not assert it.** When a wave plans all its tasks before any implementer runs,
  no predecessor has landed while the planners write — so "task A1 has landed"
  is false at planning time no matter what the orchestrator believes. Measured
  on `codemode`: two planners were told A1 had landed, and the one that checked
  and reported `DEVIATION:` at its own HEAD was right. Instruct
  verification-at-start and require a `DEVIATION:` report on mismatch.
  Related: `finish` deletes the plan family, so a plan that is ALSO a durable
  record must be copied out first.

### Working in this repo

- **`archimedes` is ONE compilation unit**, so a syntax error anywhere breaks
  every scoped `cargo test` run: two Rust implementation tasks can never share a
  wave. Read-only planning dispatches fan out freely. (Established with a
  planted error, not assumed.)
- **`cargo test --lib` does not rebuild `fake_worker`.** A stale
  `bin/fake_worker.rs` binary surfaces as `manager::tests` failing with
  misleading values after a protocol change; run `cargo build --all-targets`
  first when a fixture looks like it is lying.
- **`cargo check --target x86_64-pc-windows-gnu --all-targets` is the only local
  Windows proof** (the mingw target is installed). The msvc target needs
  `lib.exe` and there is no wine here, so `#[cfg(windows)]` code type-checks
  locally and only RUNS on CI's `windows-latest` leg — never describe Windows
  behaviour as behaviourally verified from this machine.
- **`#[cfg(target_os = "macos")]` has NO local proof, and "the Windows check is green" is not
  evidence about it.** The host compiler strips the arm; `cargo check --target
  x86_64-pc-windows-gnu` sets `unix = false` and strips `#[cfg(unix)]` too, so the two local proofs
  cover **2 of 3 platform arms** and the macOS arm is in neither. `aarch64-apple-darwin` is an
  installed rustup target and is NOT a usable one — `cargo check --target aarch64-apple-darwin`
  exits 101 in a C build script (GCC rejects Darwin's `-arch`; `ring` has no escape hatch; Apple's
  SDK agreement forbids the SDK on non-Apple hardware). **So a macOS-only change is not done until
  CI's macOS leg is green** — and a decision that lives inside a macOS `cfg` is in the
  wrong place: ADR 0061's `cfg`-free seam is the fix, `commands/window_state.rs::reopen_action` is
  the newest application of it, and the rule is that **if your macOS code holds a decision, the
  decision does not belong behind the cfg.** `docs/features/macos-cfg-known-gaps.md` carries the
  measurements and what is still unwatched.
- **`TMPDIR` is not a usable workaround for temp-dir pressure in the Rust suite —
  it is usable only OUTSIDE a repository.** Scope it to the frontend command and
  point it somewhere that is not inside a repository. The old reason is dead:
  the two readdir-guarded cap fixtures (`completion.rs`'s
  `completion_dir_truncates_at_the_cap`, `space_walk.rs`'s
  `collect_files_truncation_keeps_the_alphabetically_first_entries_not_readdir_order`)
  take their directory from `/dev/shm` first via `tmpfs_base_candidates()`
  and never consult `TMPDIR` on Linux, so a non-tmpfs `TMPDIR` no longer
  trips `assert_readdir_disagrees_with_sorted_order`. What is still sensitive
  is any fixture whose premise is "no ancestor repository":
  `commands::git::tests::non_git_directory_returns_none` and
  `commands::files::tests::completion::completion_dir_treats_a_gitignore_as_inert_without_an_ancestor_repository`
  fail when `TMPDIR` sits inside a repo — `ignore` 0.4.33's
  `Ignore::add_parents` probes `parent/.git` up the whole chain, and
  `git rev-parse`'s own discovery walks up to a `.git` too; `/tmp` has
  no `.git` ancestor, so the common case is safe. Measured at `69d922ea` on
  2026-12-11, four filters each `--exact --test-threads=1`: all four **pass**
  with `TMPDIR` unset, `=/tmp`, or `=` a non-repo directory; the two
  git-premise ones **FAIL, exit 101** with `TMPDIR` set to the checkout
  itself. Measurement in `docs/agents/repo-gotchas.md`; the four-cell matrix
  in `docs/features/repo-harness-known-gaps.md` (§4). (The two `sandbox` tests
  this bullet used to blame are gone:
  `src-tauri/src/agent/tools/sandbox.rs` left this tree in `eb8ac18b`, and
  `scripts/check-temp-dir-census.sh:521-526` still cites it.)
- **A full `pnpm test` can report ~170 failed files and "no tests", and that is
  not a broken suite.** Here `/tmp` is a tmpfs shared with everything else on the
  machine, and vitest creates one jsdom environment per file, each needing temp
  space; when the tmpfs fills, every file dies at IMPORT time with
  `ENOENT: … open '/tmp/<rand>/client/<sha>'` and the summary reads `Test Files
  N failed (N) / Tests no tests`. The tell is **"0 tests ran"** — a real failure
  runs tests and names them. Check `df -h /tmp`, then
  `export TMPDIR=/some/dir/on/real/disk` **for the frontend command only** — a
  repo-wide export trades a green frontend for two red Rust tests when the
  directory sits inside a repository (see the bullet above). No free-space
  threshold was measured, so do not encode one. A
  single test file re-run in isolation passes, so "it works alone" is the wrong
  conclusion. If this ever bites CI the honest fix is `pool: 'vmThreads'` /
  `isolate: false`.
- **A second cold Rust build in a sibling worktree is not affordable on this
  machine, so a wave's Rust child belongs in the PRIMARY checkout.** `target/`
  is ~150 G against ~13 G free on `/home`, and isolating the Rust child buys
  nothing anyway: two `cargo` runs against one shared `target/` serialize on
  cargo's build lock regardless. For a width-2 wave, put the Rust task in the
  primary tree and isolate the TypeScript one (`node_modules` is ~400 M from a
  warm pnpm store). The `trees-and-branches` invariant still holds: siblings
  share the object store, never the index. Check `df -h` before widening a Rust
  wave, and re-measure rather than trusting these figures.
- **Component rule: locate by content string, not by path.** When adding or
  verifying a component (a Rust module, a TS component, a test file), find it by
  its content signature — the `impl`, the trait name, the string literal —
  rather than by a hard-coded path. Paths move (the `harness` move from
  `src-tauri/` to `crates/fulcrum-core/` proved that twice), and content is what
  the claim is about, so locate by content and recompute the path at run time.
- **A boot fetch that `src/App.test.tsx` does not mock reddens tests that have
  nothing to do with it.** That file's `vi.mock("./lib/tauri")` factory spreads
  `importActual`, so an un-mocked export resolves to the real wrapper, which
  rejects outside a webview; the boot `Promise.all` rejects and its `.catch`
  swallows the reason. Measured by deleting one boot mock: **3 of the file's 41
  tests fail and only one names the fetch** — the other two are Settings /
  start-failure cases that merely need a booted store and fail on
  `activeSpacePath: null`. **When `App.tsx` gains a boot fetch, add its mock in
  the same commit.** (Only a minority of that file's tests need a booted store,
  so the blast radius is small but misleading.)
- **The suite's green depends on file order.** Many `describe` blocks in
  `src/store/sessions.test.ts` never call `resetStores()`, so they inherit
  whatever a previous block left in the store; under
  `npx vitest run src/store/sessions.test.ts --sequence.shuffle` some fail.
  Nothing runs shuffled (no `shuffle` in `vitest.config.*`, `package.json`, or
  CI), so `pnpm test` is legitimately green — but **a new test
  that asserts on store state must reset first**, or it can pass for a reason
  nobody intends. `src/App.test.tsx` is the extreme case: it never calls
  `resetStores()` and hand-writes `useSessions.setState({...})` key lists per
  test, so **when you add a store field, grep that file** rather than assuming
  the new field starts clean. `src/test/resetStores.ts` cannot reach
  module-`let` state, so a store module holding its own bookkeeping needs a
  named reset.
- **A red test whose subject the diff cannot reach is a known flake.** There is
  a registry of them, each with its evidence and its "re-run before
  investigating": **`docs/agents/flake-registry.md`**. Several are load- or
  timing-sensitive on CI across three OSes, and each entry names its own tell;
  none is a drive-by fix. **Re-run the job before investigating.**
- **`npx vitest run src/components` does NOT run
  `src/lib/toolDetailsRegistry.test.ts`**, the repo's main guard on the
  tool-details wire contract. CI is safe (its `pnpm test` has no path filter), so
  this is a LOCAL-GATE trap: a run that validates "the components" and reports
  green has not touched the registry. Run that file explicitly alongside the
  glob.
- **`make check` runs ZERO of the `scripts/*.test.sh` harnesses, and CI has a
  `Shell scripts` job whose content includes those harnesses** — so CI is strictly
  stronger than the local bar in a direction nothing advertises. Run all harnesses before
  pushing, **branching on exit codes and never on a grep of the output** (the size
  guard says "broke", not "over" — grepping for the wrong word turns a real exit 1
  into a green you invented). `check-file-size.test.sh` additionally REDS while a
  legitimate `--update` ledger line is staged-but-uncommitted, by design. Prefix
  `TMPDIR=/real/disk` to the one command, never export it repo-wide. The
  measurement behind each is in `docs/agents/repo-gotchas.md` — the CI-only
  harness set, the staged-uncommitted-ledger red, and the `TMPDIR` scoping.
- **ADR numbers collide on disk, and a plan will confidently name one that is
  taken.** `0086`, `0121` and `0131` are each used by two files — all pre-existing;
  re-measure with the command below rather than trusting this list. **Do not derive the
  number from a plan or from `max+1` alone**: the directory has gaps, so `max+1`
  avoids collisions but a gap-filler will not. **Verify against the DIRECTORY,
  not `git ls-files`** — two untracked neighbours have already held the numbers
  a tracked-only check declared free. After you pick, run
  `ls docs/decisions/ | grep -oE '^[0-9]{4}' | sort | uniq -d` and require that
  **your chosen number is not in its output**. Do NOT require the output to be
  empty: `0086`, `0121` and `0131` are already duplicated, so this prints `0086`, `0121` and
  `0131` on a perfectly healthy directory and an "expect nothing" gate can never be satisfied — a gate
  that always fails is worse than no gate, because it trains the next agent to
  wave the check off as broken noise and skip it. The rule is **no NEW
  duplicate**, not "no duplicate".
- **Run cargo from the repository root — the workspace.** A stray `cd src-tauri`
  no longer fails loudly; it silently builds one member. Before T4 there was no
  root `Cargo.toml`, so a backgrounded `cargo` with no `cd` died with `could not
  find Cargo.toml` and, at exit 101, masqueraded as a real test failure. **That
  failure mode is gone and a quieter one replaced it** — the root now holds the
  `[workspace]` manifest. Since T8b the workspace has ONE member, so a
  member-scoped run checks the same suite; what survives is the shape of the
  warning, because it reappears the moment a member is added. So write `cargo …`
  at the root, and **read the TEXT of a `cargo` failure before concluding a test
  flaked**: "could not find Cargo.toml" means the command never ran, and
  re-running it to confirm will simply fail again.
- **The engine is a SIBLING checkout, and the desktop does not build from it —
  so editing it and then testing here tests nothing.**
  `/home/daniel/Coding/Archimedes/fulcrum` (origin `archimedes-codes/fulcrum`)
  sits one directory from this repo (origin `archimedes-codes/archimedes`), and `.cargo/config.toml` is ABSENT here
  (only the `.example`), so `cargo tree -i fulcrum-harness` prints a bare
  `fulcrum-harness vX.Y.Z` with **no path suffix** — the build consumes the
  crates.io-pinned crate, never the sibling. Two silent (exit 0) hazards follow:
  an edit to the sibling followed by `cargo test` here reports green having
  tested none of that edit, and a shell with no `cd` inside a subagent commits
  into whichever of the two repos the session cwd happens to be. So a task
  spanning both says which repo each command runs in, run `git rev-parse
  --show-toplevel` before the first write and again before the first commit, and
  remember the engine's own tests are not runnable from here at all. Check
  `df -h` before deciding a sibling build is affordable.
- **Plans carry stale baselines within hours** on a busy branch: re-measure test
  counts at your own HEAD rather than trusting the plan's.
- **The squash-merge convention silently orphans the commit hashes the docs
  cite — and source comments are durable prose too.** Anchor content-first, in
  order: **file + symbol + test name**, then **ADR / issue number**, then **PR
  number**, then the **`main`-reachable squash commit** — a **branch-local hash is
  never the citation**. When a hash is the *evidence* for a claim, quote the text
  verbatim *before* the hash goes, so the claim survives the object. Counts,
  instruments (including why `{7}` is blind to the 8-hex form
  `git rev-parse --short` emits, and why `git fetch origin <sha>` proves nothing)
  are in `docs/agents/repo-gotchas.md`; the decision and its rejected
  alternatives: ADR 0125.
- **A source-path anchor that names an engine symbol is rank 1 only if the same sentence names
  the tree the file lives in.** The engine extraction moved a large part of what used to sit
  under `src-tauri/src/agent/` into the published engine crate, and it was **partial** — a
  sibling in the same directory can have stayed while the file you cite left — so a directory
  is never evidence that a file inside it is still here, and no "everything under that
  directory moved" claim is safe. A re-anchor therefore names the crate and **never its
  version**: the number is read from `src-tauri/Cargo.toml` (confirmed against the repo-root
  `Cargo.lock`) at the moment you need it, because a version quoted in this file goes stale the
  instant a release bumps the pin — the `docs/agents/census.md` discipline, measure when you
  need it. The moved / mixed / still-present split for the files one dated report covered is
  `docs/reviews/2026-10-04-codebase-improvement.md` line 3, and it is that report's own
  population, not a general map of the engine; the instrument, the spelling rule and the whole
  measured anchor population are `docs/research/engine-side-symbol-anchors-the-classification.md`,
  and the decision is ADR 0125's amendment of 2026-12-03.
- **`gh api` writes its error body to STDOUT, not stderr** — so `2>/dev/null`
  does not suppress a 404/422, and a `-n "$(...)"` truthiness test is **true for
  every failure**. Branch on exit status
  (`gh api … >/dev/null 2>&1 && …`), never on captured output.
- **Resolve a GitHub comment id from `issues/<n>/comments`, never from a
  repo-wide "latest"** — `gh api … /issues/comments` without an issue number
  returns the repo's newest comment, and a `PATCH` against it **destroys an
  unrelated human comment**, with no way back (GitHub stores only the current
  body). Echo the id and confirm its `html_url` points at the issue you meant.
- **A grounding report's silence is not a measurement of absence.** When a doc
  claims some case was "never measured", **read the primary source it is
  summarizing** — the issue body or comment — before writing that claim. A
  sub-claim resting on an upstream report's coverage is resting on someone
  else's completeness. (This shipped a wrong "unmeasured, not refuted" finding
  into a research doc and an ADR; it had been measured, and the flag lost — the
  opposite conclusion.)
- **Moving a file between the two packages breaks three things no path grep
  finds**: the orphan rule (E0117, invisible to every path-based audit),
  integration tests that lint source text by path, and `Path::is_file()` not
  appending `EXE_SUFFIX` where `CreateProcessW` does. All three, with the
  detection commands, are in `docs/agents/repo-gotchas.md`.
- **A pin that passes on the broken thing is worse than no pin**, and several
  shapes hide it — assert *equality* against a known-good root, scope a
  source-text scan to the function's own body, remember that only a mutation
  that **still compiles** and changes what something **returns** tests
  behaviour, and check that a scan's delimiter is the **subject's own** closing
  brace rather than the next item's — a window a neighbour delimits is set by
  geography, so both its extent and its verdict are owned by something the
  subject does not control. Worked examples and the shapes themselves are in
  `docs/agents/repo-gotchas.md` — deliberately not counted here, so the next
  addition cannot leave a stale number in this sentence.
- **Do not `git add -f` a file under `docs/roadmap/` — `cp` it into the sibling
  worktree instead.** The directory is gitignored and plan families are working
  memory, but an ignored, untracked file **does not exist in another worktree**,
  so a child dispatched at wave width ≥2 cannot read its own plan. The fix is
  `cp docs/roadmap/<feature>-taskNN-*.md <worktree>/docs/roadmap/` immediately
  after `git worktree add`. Force-adding is what produced a PR carrying 14 files
  of grounding reports beside a 4,500-line refactor. Untracked files there are
  **unrecoverable** (no `git checkout`, no stash, no dangling blob), so fold
  anything durable into `docs/features/` or an ADR FIRST, print the match list
  before the `rm`, and use the `finish` skill's cleanup loop rather than
  deviating from it.
- **`git check-ignore <path>` exits 1 for a path that is already TRACKED**,
  which reads exactly like "the ignore rule is gone" — trust
  `git check-ignore --no-index -v` instead. Likewise **`docs/roadmap/`'s ignored
  files do not appear in `git ls-files --others --exclude-standard`**; use
  `--others --ignored --exclude-standard` to see them. Exactly **one** file there
  has no durable copy in git — the second name this bullet printed was a file
  that never existed — and the two TRACKED files are deliberate durable
  follow-ups, cited from tracked prose *and* from source: **never delete either**.
  **Name the tree before quoting a count** (re-measured 2026-12-03): primary
  checkout `ls` **24** / tracked **2** / ignored-untracked **22**; a fresh
  worktree **2 / 2 / 0**. "It's gitignored" is not "it's disposable" — check for
  a durable home first. Evidence: `docs/agents/repo-gotchas.md`.
- **A green suite proves nothing about a `docs/roadmap/` deletion** — no test
  reads that directory. The proof is the directory count and the presence of the
  files that must survive.
- **The `docs/features/` front-matter did not parse as strict YAML — swept on
  2026-12-02 in `9a83bdbf`** (37 keys across 30 files, `docs/features/` **and**
  `docs/research/`; `docs/decisions/` was already clean), so do not "fix" it
  again. The rule that survives the sweep: a bare ` #` inside a front-matter
  VALUE silently truncates it, so **inside front-matter write `(#123)`, never a
  bare `PR #123`** — and `docs/features/tool-call-output.md` and
  `tool-card-zcode-style.md` deliberately carry no front-matter at all, so
  authoring a `verified-by` for either would fabricate a claim of verification.
  The three mechanisms, the `>-` fix shape and why the mandated awk check cannot
  certify a fix: `docs/agents/repo-gotchas.md`.

## Standing answers

Pre-answered decisions for agent sessions in this repo. One fork per line:
`<key>: <value>`. An agent holding a key here acts on it and says so in one
line instead of asking. Legal keys and values:
`~/.agents/skills/research/guides/guide-standing-answers.md` — a value that is
not legal there is ignored, not guessed.

```
tracker-mirror: skip
after-tasks: review-loop
approval: auto-approve
pending-reviewers: wait
```

pending-reviewers: wait was recorded on 2026-12-28 after the owner chose to wait for required CI and merge only when green; pending required checks still block merging, and this key covers only pending human review requests.

Recorded 2026-12-09 from the `tool-call-duration` run (card #97): "review first then pr" — run
`review` to completion, then open a PR, never merge to `main` unasked. The `open-pr` **delivery**
needs no second line: `implement` DERIVES it from this key and states it in the handoff, so do not
add a `delivery:` line duplicating that. `finish`'s fork is `merge-mode` (`pr-then-merge` /
`direct`) — separate, still uncovered — so a run reaching `finish` directly can still be asked.
Acting on any of this costs one line naming it; a conversation instruction outranks it.

`tracker-mirror: skip` was recorded on first use from the image-marker research run: research
reports and designs stay on the Task card and in `docs/research/` — nothing is mirrored to a GitHub
issue.

`approval: auto-approve` was recorded on first use from the ADR-archive fold plan run (card #103,
2026-12-11). **What it does:** `specify`'s HARD BREAK and `research`'s Phase 4 stop stop *asking* —
the plan is attached to the card, the Session is claimed, and the run reports in one line.
**What it does not do:** it never routes a session into implementing. The gate's second half — "only
load `implement` on explicit user confirmation" — is about *this session starting to build*, and
nothing pre-answers it. A run holding this key still ends at "the plan is on the card"; the board's
launch is what starts the work, in a fresh Session. That half stays a question or a board click, by
design, because it is the one fork whose wrong answer burns a whole session's context on a plan
nobody read.

⚠ **This key is genuinely risky and it is recorded here deliberately, not by default.** It
pre-answers the two gates whose entire job is a human looking at the output before it moves. `finish`
Step 2's pending-human-reviewers fork is **excluded** from it and must be opted into by its own
explicit key (`pending-reviewers: wait` / `merge-anyway`).

## ADR archive: condense in place, slug-preserved

Decided by the owner 2026-12-10 on card #103. `docs/decisions/` IS being rewritten so every
surviving ADR reads as one current statement — body plus its amendment stack folded in. That
decision is settled; **the shape below is not up for renegotiation, and the two rules that make it
safe are**:

- **Never renumber and never rename.** Every `NNNN` number and every filename stays byte-identical.
  Measured at `4d9191a7`: **3,976 lines** outside `docs/decisions/` cite an `ADR NNNN`, plus 93
  full-filename citations and 16 `docs/decisions/NNNN-….md:LINE` anchors, and **no test, script or CI
  step reads the directory** — so an orphaned citation is silent forever. Slug preservation makes
  all 4,069 of those valid by construction; deleting files would orphan 238+ with no instrument able
  to notice. The 16 line-number anchors are the only citations any fold can break, and they are the
  ones to repair.
- **Do not delete superseded files.** Deleting has precedent (ADR 0022 removed 7 files in `056e9742`,
  and the archive already carries 9 gaps: `0001`–`0005`, `0009`, `0012`, `0058`, `0059`) but those
  were whole retired generations. **No commit in this repo's history has ever rewritten a surviving
  ADR body**, and ADR 0125's 2026-12-03 carve-out — the one sanctioned in-place edit — excludes "a
  deleted sentence" and "a changed conclusion" by name. So this rewrite is a **replacement of the
  append-only convention, not an extension of it**: it needs a new ADR superseding ADR 0093's
  Consequences clause in the open, not a quiet edit across the 22 files that restate that clause.

This overrides ADR 0093's "`docs/decisions/` is append-only — never edit a merged decision's body"
for the files it touches, and it is recorded here rather than only in a research report because that
rule lives exclusively inside `docs/decisions/` (`AGENTS.md` and `CONTEXT.md` never stated it) and
22 files restate it in their own words.

Three traps that have already cost a measurement on this card, all verified — read them before
folding anything:

1. **`## Amendment` is only HALF the amendment population.** A second inline grammar carries **76
   markers across 41 files** — `**AMENDED …**`, `> **Amended …**`, `**Superseded …**`, and the
   mid-line `(Amended by ADR NNNN …)`. Load-bearing amendments exist **only** in that dialect:
   `0037`, `0094` (its D8 reversed by `0095`), `0107` (roster-is-six), `0119` (the partial-supersession
   scope note), `0120`, `0137` (its self-amendment), `0023`, `0060` (mid-bullet), `0078`, `0090`.
   A fold keyed on `grep '^## Amendment'` alone silently drops every one of them.
2. **`status:` discriminates nothing and `superseded-by:` is forward-only and often partial.** It is
   `accepted` on all **132** files that have one — including the fully superseded `0042` and the
   partially superseded `0017`/`0031`/`0032`/`0092`/`0098`. (`0129` is the 133rd file and has **no
   front matter at all** — no `---` fence — so any front-matter parser drops it; normalise it in the
   same pass.) Of the 10 non-empty `superseded-by:` fields, **every one still carries live inbound
   citations**: `0098` → **79** lines (its core `on_enter_skill` decision STANDS and is edited by
   `NodeSettingsBody.tsx`), `0031` → 63, `0119` → 53 (only **§7** falls, not the file). Read the
   successor's prose before believing any pointer.
3. **Do not "fix" the engine-side anchors in `0006`, `0007`, `0029`, `0061`.** They cite a *sibling*
   repo (ZCode, pi, wry/tauri) deliberately, as provenance. The staleness worth repairing is the
   other family — 18 files whose anchors moved into the published `fulcrum-harness` crate and are
   absent from this checkout (`0064` carries 7 dead anchors with zero amendment). Measured
   separately, the desktop-shaped class ADR 0125 calls *"a defect, with no exemption"* is **4 tokens in
   3 files**: `0064` (×2, both `agent/harness/prompt.rs`), `0079`'s `agent/harness/prompt.rs` and
   `0087`'s `agent/harness/provider/mod.rs` — each names a file that resolves nowhere here, though both
   spellings do resolve in the sibling crate. Membership turns on the resolution rule, and getting it
   wrong is easy: **a desktop-shaped `agent/X` token is dead only if `src-tauri/src/agent/X` is absent**
   — the spelling `agent/…` means `src-tauri/src/agent/…`, so testing `src-tauri/agent/…` is an
   off-by-one-directory test that makes live tokens look dead. `0088`'s `agent/session/router.rs` was
   checked that way and **resolves**, so it is not in the class; `0064`'s own `agent/session/router.rs`,
   `agent/session/mod.rs` and `agent/web/render.rs` tokens resolve too, which is why `0064` is a member
   for exactly its two `prompt.rs` tokens and not for the file whole. `0088`'s two
   `src/worker/*` tokens are **not** in this class: both are already `fulcrum:`-prefixed, the labelled
   form ADR 0125 exempts. `0091`'s `crates/fulcrum-core/src/…` tokens are an adjudicated class that
   stays, by its own two recorded amendments. The rest is deferred.

Evidence, the full 133-row classification, and the per-file folds: `docs/research/adr-archive-condensation-what-binds-today.md`.
