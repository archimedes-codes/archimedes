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
never from GitHub Actions. **It has happened: all seven are live on crates.io at
`0.12.12`**, published from `main` at `fdbfae96`, and none of the automation was
involved. The rest of this file is written for the ceremony that comes next — a
version bump, a new sibling, a re-publish — because the rules do not change when
the state of the world does. Where a section describes the *first* ceremony
specifically, it says so.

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
there is no CI step. (That section is marked **historical**: the ceiling it
describes was the state of the first ceremony. The argument for no CI step
stands without it, and returns when a new name ships.)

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
  blocked on the first publish landing. **This was the expected verdict of a
  first ceremony**, and it exits 0; with all seven published the answerable
  count is 7 and this verdict no longer appears.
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
   seven engine names were cache misses before the first publish — that is the
   state a **first** ceremony meets, and it is why this check **refuses
   (exit 2)** rather than reporting the names as available. Now that they are
   published the seven are cache entries, so the check answers. Refresh a stale
   cache with `cargo update -w <pkg>`, or close the gap by hand — see *Answering
   check 6 against the live registry* below.
7. **The dry-run sweep, in publish order**, plus `cargo package --list` for all
   seven. See the next section — this is where the ceiling was.

### Answering check 6 against the live registry

Check 6 reads a cache, so on a **first** ceremony it cannot answer for a name
nobody has ever fetched — the cache-miss path is expected there, and the
refusal above is correct. What happened on `fdbfae96` was `7 of 7 crates could
not be answered from the index cache` (exit 2), and the gap had to be closed by
hand against the registry itself. **This is the documented way to close it.**

Two endpoints answer it and they need **different headers**, which is what makes
picking the wrong one look like a broken registry:

```bash
# the sparse index — what check 6 reads. NO User-Agent needed, ever.
curl -s 'https://index.crates.io/ar/ch/archimedes-codes-harness-core' | tail -1
# 200; the last line is one JSON record per version, and its "yanked" flag
# matters as much as its "vers".

# the registry API — needs a User-Agent that identifies you.
curl -s -o /dev/null -w '%{http_code}' \
  -H 'User-Agent: your-name (you@example.com)' \
  https://crates.io/api/v1/crates/archimedes-codes-harness-core
# 404 = the name is FREE · 200 = it exists (read .crate.max_version)
```

`404` from the API means **free** here, the opposite of the usual intuition — a
name nobody has ever claimed and a name that does not exist look the same. And
**`403` is not an answer about the name at all**: it is the tell that the
`User-Agent` header is missing. Without one crates.io returns `403` on *every*
request to `/api/v1`, for names that exist and for names that do not, and the
body says why: *"We require that all requests include a `User-Agent` header"*.
That `403` is close enough to "cannot answer" to be misread as either "the name
is taken" or "the registry is unreachable", so send the header.

Both behaviours measured on 2026-12-15: `403` with the header cleared (curl 8.21
sends `User-Agent: curl/8.21.0`, which the API rejects as a bare client
identification), `200` + `max_version` and `404` with one; `200` on the index
with the header cleared too.

## The six unanswerable dry-runs

**HISTORICAL — this is the ceiling the FIRST ceremony ran under, and it has
passed.** All seven crates are on crates.io at `0.12.12` now, so the siblings
resolve from the registry and **all seven dry-run**. Re-measured on this same
tree at `0.12.12`, cargo 1.99.0, after the publish:

```
cargo publish -p archimedes-codes-harness-web --dry-run  -> exit 0
    warning: crate …-web@0.12.12 already exists on crates.io index
    Packaged 40 files, 311.9KiB (69.2KiB compressed)
    Compiling archimedes-codes-harness-web v0.12.12   <- the sibling graph compiles too
    Uploading …   warning: aborting upload due to dry run
```

Exit `0` for `web`, `codemode`, `coding`, `mcp`, `worker` and the umbrella, each
with that `already exists` warning and its `Packaged N files` line. So the
preflight's registry check answers all seven from the cache now, and its sweep
switches to `packed` mode by itself — the last bullet below is the live case
rather than the plan. The reasoning that follows is kept because it is
the reason there is no CI publish step, and that does not expire: on a **first**
publish of any new sibling name the ceiling returns exactly as written.

**The limitation nobody should rediscover.** Measured on this repo at
`0.12.12` with cargo 1.99.0, before the first publish landed:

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

So **six of the seven were UNANSWERABLE until the first publish lands.**
Consequences, all deliberate:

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

**crates.io rate-limits the CREATION of a new crate, and it is the likeliest way
this ceremony stops in the middle.** The first one did — twice. Seven new names
in one session tripped it; the refusal names a time to wait until:

```
error: failed to publish archimedes-codes-harness-worker v0.12.12 to registry at https://crates.io

Caused by:
  the remote server responded with an error (status 429 Too Many Requests): You have
  published too many new crates in a short period of time. Please try again after
  Tue, 15 Dec 2026 11:04:29 GMT and see https://crates.io/docs/rate-limits for more details.
```

Four things about it are measured, and all four change what you do:

- **The limit is on NEW CRATE NAMES, not on publishing versions.** Seven new
  names in one session is what tripped it; crates.io's published policy is a
  burst of 5 brand-new crates, then 1 per 10 minutes, against a *separate* and
  much looser budget for new versions of existing crates (burst 30, then
  1 per minute). **A routine version bump of an already-published crate is not
  at this risk.** That is what tells you which publishes to be nervous about:
  the first ceremony of a family, and any genuinely new name — not the fourth
  `0.12.13`.
- **The wait grows, so a fixed sleep is not enough.** The second refusal, ten
  minutes after the first, said `11:14:29` where the first said `11:04:29` — the
  bucket had not refilled and the server pushed the deadline out again. **Read
  the timestamp the server names and wait past it**; a hardcoded `sleep 600`
  will lose that race twice and burn a publish slot on a refusal you could have
  avoided.
- **A 429 refused the UPLOAD, after everything else had succeeded.** For `worker`
  the crate had already packaged — 54 files, 2.5 MiB, re-measured on this tree
  afterwards — and compiled cleanly. Nothing was half-registered, nothing was
  corrupted, and re-running the same crate once the deadline passed published
  it. **A 429 is recoverable by retrying that crate.** Do not "fix forward", do
  not bump the family, and do not read it as the partial failure below.
- **The tell is the literal text.** `429` and `Too Many Requests` on stderr, and
  "published too many new crates" in the body. Anything else is not a rate
  limit: a real failure looks like a packaging or resolve error, and it sends
  you to *After a partial failure* below. **Wait-and-retry-this-crate versus
  stop-and-read the procedure is the whole difference**, and it is legible from
  that one line.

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
retrying.** ⚠ **A `429 Too Many Requests` is NOT this state** — it is a refusal
to upload that left the registry untouched, and the fix is to wait for the
deadline the server named and re-run that one crate. Everything below is for a
failure that actually changed the registry. Telling them apart is the
`429` / `Too Many Requests` text on stderr; if it is not there, read on.

The family is now split across the registry: some crates exist at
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

## Verify a publish actually worked

The guard proves what **this tree** would publish. It says nothing about
whether a **consumer** can now resolve what went up — and that is the claim
worth proving, because the failure mode is silent and a green build does not
rule it out.

**`cargo add --dry-run` will lie to you about it.** Measured in a throwaway
crate outside this repo:

```bash
cargo add archimedes-codes-harness@0.12.12 --dry-run
#   Updating crates.io index
#     Adding archimedes-codes-harness v0.12.12 to dependencies
# warning: aborting add due to dry run          <- the only honest line
$ echo $?
0
```

It prints "Adding …" and exits `0` and **writes nothing**: `Cargo.toml`
still had an empty `[dependencies]`. The witness is the same either way — a
fresh crate has no `Cargo.lock` at all and `grep` on it returns exit `2`, "No
such file"; a crate that already has one keeps zero registry-sourced packages.
The `cargo build` that followed then exited `0` in 0.05 s, because it built a
crate that depended on nothing. **A false "a consumer resolves all seven" was
reported on the strength of that build.** This is exactly the repo's standing
trap — *a command that checks less than you think still exits 0* (AGENTS.md,
under the `cargo …` from the repo root rule) — wearing a new costume:
`--dry-run` reports what it **would** do, and the exit code covers only the
resolution, never the write.

What actually proves it, same crate:

```bash
cargo add archimedes-codes-harness@0.12.12   # NO --dry-run
# Locking 276 packages … Adding archimedes-codes-harness v0.12.12, + the six siblings
grep -c 'source = "registry' Cargo.lock      # 276
grep -c 'source = "path' Cargo.lock          # 0 (exit 1 — nothing by path)
cargo build                                  # exit 0, and NOW it means something
```

The recipe, in full:

1. `cargo new --lib /tmp/consumer-check` — **outside this repo**. Inside it, or
   under a workspace root, cargo resolves the engine by `path` and the test
   proves nothing about the registry.
2. `cargo add <crate>@<version>` with no `--dry-run`.
3. `cargo build` in that directory.
4. **Inspect the lockfile, not the exit code.** Every engine crate should appear
   with `source = "registry+https://github.com/rust-lang/crates.io-index"`
   at the version you published; an entry with no `source` at all is a path
   dependency, and it proves nothing. That field is the only part of a build a
   command that did nothing cannot fake.

Measured on 2026-12-15 against `0.12.12`: all seven engine crates in the lock,
each `registry+https://github.com/rust-lang/crates.io-index`, zero path-sourced
packages, 276 registry packages locked, and the build compiling the engine from
the registry.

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