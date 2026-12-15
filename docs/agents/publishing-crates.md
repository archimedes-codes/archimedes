# Publishing the engine crates to crates.io

The publish ceremony for the seven engine crates under `crates/`, in the order it
is executed. It sits beside `releasing.md` because the two are easy to confuse and
have nothing to do with each other:

| | `releasing.md` | **this file** |
|---|---|---|
| What ships | the desktop app (GitHub release + `latest.json` updater manifest) | the seven engine crates (crates.io) |
| Who runs it | a tag push, then `release.yml` | **a human, on one machine, by hand** |
| Reversible? | yes — a draft release can be deleted | **no — crates.io has no delete** |
| Version line | the app's, `0.21.x` | the engine's, `0.12.x` |

`release.yml`'s `publish` job means the GitHub release. It has nothing to do with
crates.io and this document does not touch it.

## Why this is manual, and why that is the security posture

The crates are published **from this machine, locally, as a manual ceremony** —
never from GitHub Actions.

`CARGO_REGISTRY_TOKEN` is set in the owner's interactive shell environment here,
and there is deliberately **no `~/.cargo/credentials.toml`**. That is not an
oversight to be fixed: the token lives in the session and never in a file on disk
and never in GitHub's secret store. Two consequences follow, and both are the
reason this document exists:

1. **A workflow cannot do this.** An Actions job reads secrets from GitHub's
   secret store, not from a developer's shell. A publish workflow was written
   against that assumption and deleted; it could never have worked, and the
   `environment:` gate it relied on named an environment that does not exist —
   which GitHub resolves by silently creating an **unprotected** one, i.e. worse
   than having no gate at all. The commit message that removed it carries the
   detail.
2. **Nothing automated stands between a mistake and an irreversible artifact.**
   No CI job dry-runs these crates any more, and none will. The preflight below
   is the only gate, and a human has to choose to run it.

Do not "restore CI coverage" by adding a publish workflow. If you are tempted,
read *The six unanswerable dry-runs* below first — that is the other half of why
there is no CI step.

## The two version lines are independent, on purpose

There are two version numbers in this repo and they **must not be compared**:

- **the engine's line** — `0.12.12` today — carried by all seven
  `crates/archimedes-codes-harness*/Cargo.toml` manifests, and the number that
  goes to crates.io;
- **the app's line** — `0.21.0` today — carried by `package.json`,
  `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json`, and the number the
  updater manifest announces.

The engine family was a separately-published crate before it moved into this repo
as workspace members, and it kept its own numbering. Forcing the two histories to
move together would mean an app release dragging the engine's number with it, and
an engine publish dragging the app's.

`scripts/check-versions.sh` enforces exactly this and no more. It asserts the
seven engine members agree on ONE version, and separately that the app's three
files agree — and it **refuses to compare the two lines**, by a deliberate
decision recorded in its own source:

> The app's OWN version (package.json / src-tauri / tauri.conf.json) is a
> SEPARATE line and is deliberately NOT compared to the engine's … Comparing them
> would force two unrelated version histories to move together.

So a passing `check-versions.sh` printing `versions match: 0.21.0` is telling you
the **app's** line is consistent. The engine's version is printed separately by
the preflight as `engine version: 0.12.12 (the app's 0.21.x line is unrelated and
is not compared)`. Both numbers being present and different is correct.

It also **enumerates members from the root manifest** rather than a hardcoded
list of seven, so an eighth member is caught rather than skipped, and it refuses
to pass on fewer than two version-bearing members — a set too small to be the
real workspace.

## The publish order, and why the umbrella is last

Get the machine-readable order from the script, never by retyping it:

```bash
bash scripts/check-publish-ready.sh --print-order
```

That prints exactly seven crate names, one per line, and nothing else — it is the
single copy of the order. Today:

1. `archimedes-codes-harness-core`
2. `archimedes-codes-harness-web`
3. `archimedes-codes-harness-codemode`
4. `archimedes-codes-harness-coding`
5. `archimedes-codes-harness-mcp`
6. `archimedes-codes-harness-worker`
7. `archimedes-codes-harness` — **the umbrella, last, always**

**Why the umbrella is last.** Every inter-crate dependency carries BOTH
`version` and `path`:

```toml
archimedes-codes-harness-core = { version = "0.12.12", path = "../archimedes-codes-harness-core" }
```

In-tree, cargo resolves by `path`. But a **consumer** resolving the published
umbrella has no paths — it resolves those six by `version`, against the registry.
The umbrella re-exports all six, so publishing it first would put a crate on
crates.io whose dependencies resolve to nothing. That version is broken forever;
there is no delete.

The order is **not** a topological sort. `mcp` depends on `coding` and `worker`
depends on `mcp`, so a topological order is also legal — but a stable hand-written
order a human can read top-to-bottom is worth more than a machine-derived one
nobody can audit. If a new dependency ever violates this order, `cargo publish`
fails with the missing-version error and **the order is wrong**: fix the order, do
not publish anyway.

## The preflight

Run it from the **repo root**, with the token exported in the same shell:

```bash
export CARGO_REGISTRY_TOKEN=…        # your own crates.io API token
bash scripts/check-publish-ready.sh --expect-unresolvable
```

`--expect-unresolvable` is required for the **first** publish and explained below.
Read the script's `--help` for the full flag list.

**Run it unpiped.** `bash scripts/check-publish-ready.sh | tail` reports the
*pipeline's* exit status, not the script's — a refusal has been read as a pass
that way. Either run it bare or keep the status with `set -o pipefail`.

The exit code is the contract:

| Exit | Meaning | What to do |
|---|---|---|
| `0` | nothing failed | read the **verdict line** too — see below |
| `1` | a check FAILED — do not publish | fix it, re-run |
| `2` | a question could not be answered | refused, **not** passed — fix the cause |

**Exit 0 does not by itself authorise the upload.** The verdict line is the other
half, and there are three of them:

- `READY: <version> …` — every crate was actually dry-run.
- `NOT READY YET: <version> — 1 of 7 …` — the answerable crates were; the rest are
  blocked on the first publish landing. **This is the expected result of a first
  ceremony**, and it exits 0.
- `NOT CHECKED: <version> — … SKIPPED BY REQUEST` — you passed `--skip-dry-run`,
  so check 7 never ran and nothing above is a statement about packaging.

What each of the seven checks means:

1. **The eight `scripts/*.test.sh` harnesses.** `make check` runs *zero* of them,
   so this is the only moment the operator sees them run. A missing or empty
   `scripts/` is a refusal, never an empty pass.
2. **The seven engine crates agree on one version** — delegated to
   `check-versions.sh`, not reimplemented, so it cannot drift from the CI check.
3. **Nothing packaged is uncommitted** (`Cargo.toml`, `Cargo.lock`, `crates/**`).
   `cargo package` builds from the **working tree**, so a dirty manifest publishes
   bytes that exist in no commit and therefore in no review.
4. **HEAD is attached and pushed.** A detached HEAD, or a branch ahead of its
   upstream, means the version on crates.io corresponds to no ref anyone can open
   — permanently, since there is no delete. Note *behind* is deliberately not a
   refusal: the commit is an ancestor of the server's branch, so it is reviewable.
5. **`CARGO_REGISTRY_TOKEN` is set.** Presence only. The value is never read,
   printed, logged, or passed on a command line — cargo reads it from its own
   environment. Checked here so a missing token stops the run *before* six crates
   are up rather than halfway through the seventh.
6. **The version does not already exist on the registry.** Read from cargo's own
   sparse index cache — the same witness `check-lock-yanked.sh` uses, so it is
   offline and not a function of when it ran. **A cache miss is UNKNOWN, never
   "free"**: a crate nothing has ever fetched is absent from the cache, and all
   seven engine names are cache misses today. So this check **refuses (exit 2)**
   rather than reporting the names as available. Refresh it first:
   `cargo update -w <pkg>`, or check by hand with
   `curl -s https://index.crates.io/<2>/<2>/<name> | tail -1`.
7. **The dry-run sweep, in publish order**, plus `cargo package --list` for all
   seven. See the next section — this is where the ceiling is.

## The six unanswerable dry-runs

**This is the limitation nobody should rediscover.** Measured on this repo at
`0.12.12` with cargo 1.99.0:

```
cargo publish -p archimedes-codes-harness-core --dry-run   -> exit 0    (packages, compiles, aborts before upload)
cargo publish -p archimedes-codes-harness-web --dry-run    -> exit 101
    error: failed to prepare local package for uploading
    Caused by: no matching package named `archimedes-codes-harness-core` found
      location searched: crates.io index
```

…and the same for the other five, each naming the sibling it could not find:

| Crate | Exit | The sibling it could not resolve |
|---|---|---|
| `core` | **0** | — (nothing unpublished it needs) |
| `web` | 101 | `…-core` |
| `codemode` | 101 | `…-core` |
| `coding` | 101 | `…-core` |
| `mcp` | 101 | `…-coding` |
| `worker` | 101 | `…-codemode` |
| `archimedes-codes-harness` | 101 | `…-codemode` |

**This is structural, not a bug.** `cargo publish` verifies what a **consumer**
would resolve. It resolves a sibling `path` dependency against the **registry**,
by design, because that is what the published crate's users get. It is also not a
function of order: `cargo package -p <web>` after core is already packaged still
cannot dry-run web, because the lookup is against the index either way.

So **six of the seven are permanently UNANSWERABLE until the first publish
lands.** Consequences, all deliberate:

- The preflight reports them as **UNANSWERABLE with the reason** — never as a
  pass, never as a red. A permanently-red guard gets muted; a silent skip is the
  permanently-green shape. Naming the ceiling is the only honest third option.
- Without `--expect-unresolvable`, those six are **fatal** and the run exits 1 —
  the strict default, correct for a re-publish where a crate cargo cannot resolve
  *is* a defect. Pass the flag on the first ceremony, where their failure is the
  state of the world rather than a fault.
- The `cargo package --list` half of check 7 runs for **all seven** and needs no
  token and no registry. It proves the file set. **Its limit is measured too:**
  adding `exclude = ["src/**/*.rs"]` to a `[package]` drops every source file from
  the listing and `cargo package --list` **still exits 0** (cargo only refuses to
  *upload* a package with no `src/lib.rs`, at publish time). So treat it as a
  description of the tree, not as a gate. The compile proof for the other six is
  the workspace's own `cargo test` and `cargo clippy --all-targets`.
- **This is why there is no CI step for any of it.** On a pull request the sweep
  printed one green line and six documented skips. A check that is red,
  skipped-by-design, or uninformative by default earns its mute faster than it
  earns its keep.
- After the first publish, **re-run the preflight**: the answerable count should
  rise, one crate per newly-published sibling. Once some siblings are on the
  registry the sweep switches to `packed` mode automatically, derived from the
  registry check's answer rather than asked for.

## Publishing

The order comes from `--print-order`, so the loop and the preflight cannot
disagree:

```bash
while read -r crate; do
  cargo publish -p "$crate" || { echo "STOPPED at $crate — see PARTIAL FAILURE below"; break; }
done < <(bash scripts/check-publish-ready.sh --print-order)
```

No `--allow-dirty` anywhere. If a dry-run or a publish wants that flag, the tree
is dirty and check 3 should have stopped you — the flag would be papering over
the check.

## Irreversibility, and what to do after a PARTIAL failure

**crates.io has no delete.** A version can be **yanked** — hidden from fresh
resolves — but it stays downloadable forever and **the version number is burned
permanently**. There is no rename either.

This repo already carries the proof: **`fulcrum-harness` 0.12.12 is on the
registry under the old name, forever.** Nothing in this repo carries that crate
any more — the engine moved in as `archimedes-codes-harness*` members — and
nothing can remove it. It is an orphaned name that will outlive the repo. Do not
try to reclaim it, and do not publish to it.

### After a partial failure — some crates up, one failed

**This is the worst state this ceremony can reach, and it is not recoverable by
retrying.** The family is now split across the registry: some crates exist at
`0.12.12` and some do not, and no consumer can resolve the missing ones.

1. **STOP. Do not re-run the loop from the top.** A crate already published cannot
   be republished at the same version; `cargo publish` will fail on it, and a loop
   that ignores the failure will walk past it and burn more versions.
2. **Establish exactly which crates are up.** The publish output names each one;
   confirm against the registry rather than memory:
   `curl -s https://index.crates.io/<2>/<2>/<name> | tail -1` per crate.
3. **Read the failure before doing anything else.** The common cause is a
   packaging defect in one crate, and that defect is now in a published version of
   its siblings if they were already up.
4. **Do not yank as a first move.** Yanking hides a version from new resolves but
   does not remove it, does not free the number, and leaves the siblings pointing
   at a version that is still there. It makes the breakage *less visible* without
   fixing it.
5. **Fix forward with a new version.** Bump all seven manifests together (check 2
   enforces they agree), commit, push, re-run the preflight, and publish the whole
   family again at the new number. The partially-published version stays on the
   registry as a burned, yanked-optional husk — that is the cost, and it is
   permanent. Record it.
6. **If the failed crate is the umbrella**, the six siblings are fine and
   consumable; only the umbrella is missing. Publishing the umbrella alone at the
   *next* version still leaves a gap, so prefer the clean family bump.

The prevention is the preflight: checks 3, 4 and 6 exist precisely so the
ceremony does not start in a state that can only end this way, and check 7's
`packed` mode is what lets a half-published family be finished safely once some
siblings are on the registry.

## Verifying the guard itself

```bash
bash scripts/check-publish-ready.sh --self-test
```

It plants fixtures and re-invokes the **shipped** functions, never a copy of
them, and proves the guard can still go red. The two cases that decide whether it
means anything are the vacuity floors: an **unanswerable registry question is a
refusal** (exit 2, not a pass), and a **tree with no harnesses is a refusal** (not
an empty pass).

If you change any check, re-run this. A guard whose sweep silently checked nothing
would report green, and the harness is what proves it cannot.