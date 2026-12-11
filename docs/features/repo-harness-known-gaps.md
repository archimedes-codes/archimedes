---
status: live
last-verified: 2026-12-11
verified-by: >-
  everything below re-measured at `69d922ea` on 2026-12-11 — the tree of this branch at its base,
  `git rev-parse --short HEAD` → `69d922ea` — by direct instruments: `grep -rn "mktemp" src-tauri/`
  (zero matches); `find src-tauri -name 'sandbox*.rs'` (nothing); the content grep
  `grep -n 'mktemp\|sandbox' scripts/check-temp-dir-census.sh`, which is what anchors the stale
  citation (the comment block sits at `:521-526`, and the same justification repeats at `:1260`
  and `:1266`, so this record cites the file plus the quoted comment text rather than line numbers
  alone); 18c's own awk predicate re-run against both size ledgers — it prints the literal
  `entry 16: 1151 > 1109` against `scripts/file-size-baseline-test.txt` and nothing against
  `scripts/file-size-baseline.txt`; the prebuilt `--lib` test binary built from this exact commit
  (`target/debug/deps/archimedes_lib-999b383d802fd51d`, built 2026-12-11 from a clean tree at
  `69d922ea`, run with `--exact --test-threads=1` and full filter paths, every row scored on a
  non-zero pass count and never on an exit code), over the four named tests under `TMPDIR` unset
  (all four pass), under a non-repo btrfs directory (all four pass) and under the repo checkout
  itself (the two git-premise tests FAIL with exit 101, the two readdir-cap tests pass in every
  row). THE CARD'S CAUSE IS NOT A CLEAN BILL OF HEALTH AND WAS RE-MEASURED FOUND WRONG: card (#107)
  asserted that `TMPDIR` set anywhere reddens four tests because `ignore`'s `require_git` walk
  consults a parent chain that can resolve outside `/tmp`; re-measured at `69d922ea` the
  parent-chain probe is real (`ignore` 0.4.33 `Ignore::add_parents` probes `parent/.git` for every
  ancestor up to `/`, `dir.rs:218-246`, consumed at `dir.rs:560-561`) but it CANNOT fire from
  `/tmp`, which has no `.git` ancestor; the corrected mechanism is that the two git-premise tests
  fail only when `TMPDIR` points INSIDE a repository, the two readdir-cap fixtures take their
  directory from `/dev/shm` first and never consult `TMPDIR` on Linux, and all four pass with
  `TMPDIR` unset, `=/tmp`, or `=` a non-repo directory. This file records what the tree measured,
  not what the card asserted — the tree wins. Related: PR (#273), the run that measured the four
  findings this file durably records, numbered (#1)-(#4) in its section headings.
---

# Repo harness — known gaps

Accepted, unfixed defects in this repo's own checking harness — the shell guards and the size
ledgers under `scripts/` — plus the record of one stale instruction this repo has carried. They
live here because the plan family that measured them (`docs/roadmap/`-deleted plans) is deleted on
ship, and the card bodies that recorded them are not repo artifacts; per AGENTS.md's Docs rule a
durable fact or accepted defect moves to `docs/features/` while the branch is open. Read this
before "fixing" any of the four below, and before concluding that a guard's green says anything
about the thing its comment claims.

## `scripts/check-temp-dir-census.sh` cites a file that left the tree (#1)

**The defect.** The census's comment block — the `-type d` justification at `:521-526`, with the
same claim repeated in the self-test's case-8 comment at `:1260` and `:1266` (line numbers as of
`69d922ea`; the durable anchor is the quoted text, located with
`grep -n 'mktemp\|sandbox' scripts/check-temp-dir-census.sh`) — says the `-type d` filter is
load-bearing because of files minted by "`sandbox.rs`'s confined-shell Landlock positive control":

> `-type d` IS LOAD-BEARING, and it is not a rounding decision. Two `tmp.*`
> REGULAR FILES per run are minted by `TMPDIR=/tmp mktemp` inside `sandbox.rs`'s
> confined-shell Landlock positive control
> (`a_confined_command_works_normally_inside_the_boundary`,
> `a_confined_shell_can_still_do_ordinary_things` — the only two such sites in
> `src-tauri/`).

At HEAD there are no such sites and no such file:

- `grep -rn "mktemp" src-tauri/` → **zero matches** (re-measured 2026-12-11 at `69d922ea`).
- `find src-tauri -name 'sandbox*.rs'` → **nothing** (re-measured 2026-12-11 at `69d922ea`).
- `src-tauri/src/agent/tools/sandbox.rs` was deleted in `eb8ac18b` (2026-11-05, "Move the engine
  into fulcrum-core: harness, tools, mcp, providers, worker (Fulcrum T1–T8) (#158)"); the engine's
  tests now live in the sibling `archimedes-codes/fulcrum` checkout, whose tests are not runnable
  from this repo at all.
- Neither test name appears in the `--lib` binary's 1445-entry `--list`
  (`… --list | grep -c ': test$'` → `1445`; grepping that list for the two names → nothing).

The same stale justification repeats at `:1260` and `:1266`, inside the self-test's case-8 comment
("A regression here means someone made the guard permanently red over `sandbox.rs`'s two confined
`TMPDIR=/tmp mktemp` files").

**Why it is not red.** The guard still passes: its subject is `crash-*.log` files in the test-data
directory, not these tests, so nothing about the census run changed when `sandbox.rs` left. This is
a stale justification in a comment, not a failing check — which is exactly why nothing caught it.

**Accepted, not fixed.** Editing a shell script's comment in a docs task is out of scope, and the
census's `-type d` reasoning may still be right for a reason nobody has re-derived (the fulcrum-side
tests may still mint those files; this repo's greps cannot see them). Do not "simplify" `-type d`
away on the strength of this section alone — the census's own comment says a permanently red guard
is a guard nobody reads, and that argument predates the citation going stale.

**Re-check:** `grep -rn "mktemp" src-tauri/` and `find src-tauri -name 'sandbox*.rs'`. Both are
expected to be empty at HEAD; when they stop being empty, this section is the stale one and the
census is right again.

## `scripts/file-size-baseline-test.txt` has an out-of-order row (#2)

**The defect.** Entry 16 of the TEST ledger is `1151
src-tauri/src/storage/batching/tests/mod.rs`, sitting *below* entry 15, `1109
src-tauri/tests/provider_oauth_flow.rs`. The ledger's own header says "largest first", and
`scripts/check-file-size.sh` writes it numerically descending
(`LC_ALL=C sort -t"$TABS" -k1,1rn -k2,2`, `check-file-size.sh:556`). Measured directly at
`69d922ea` (2026-12-11): rows 14-17 read `1152`, `1109`, `1151`, `1072` — the two middle figures
are swapped.

**Why nothing catches it.** 18c's ordering predicate
(`scripts/check-file-size.test.sh`, "the ledger's recorded figures run largest-first") runs only
against the **production** ledger — `real_baseline` is bound at `check-file-size.test.sh:1118` to
`scripts/file-size-baseline.txt`; the test ledger is held as a path string but gets no sortedness
assertion. Every `sort` in `check-file-size.sh` ranks freshly-measured data, and `read_baseline`
treats the ledger as a set — so a hand-edited or half-updated out-of-order ledger produces a
perfectly green guard. Re-measured at `69d922ea`: running 18c's own awk predicate against the TEST
ledger prints `entry 16: 1151 > 1109` (the literal output — no prefix); against the production
ledger it prints nothing.

The probable cause is a `--update` interrupted between writing the two ledgers; `sort` itself is
not the culprit (measured in isolation, the exact sort command orders `1152/1109/1151/1072/1051`
correctly descending). **Not attributed to a commit** — the interrupted-run explanation is inferred
from the reproduction, not proven from history.

**Accepted, not fixed.** Repairing it needs a hand-move or `--update`, and `--update` rewrites
**both** ledgers — measured on an isolated copy at `69d922ea`: the production book loses two rows
(`agent/provider_auth/refresh.rs`, `App.tsx`) and shifts five figures, and the test book shifts
seven. That is a ratchet change, not a docs change. See `docs/agents/file-size.md` for the
placement rule (a `N` row goes where `LC_ALL=C sort -k1,1rn` puts it — after every row larger,
before every row smaller) and for why the duplicate-row trap matters more than this one.

**Re-check:** 18c's predicate against the file —

```bash
awk -F'\t' '!/^#/ && NF == 2 { seen++; if (seen > 1 && $1 > prev) print "entry " seen ": " $1 " > " prev; prev = $1 }' scripts/file-size-baseline-test.txt
```

Expected output while this defect is live: the literal line `entry 16: 1151 > 1109`. Expected
after a repair: nothing.

## `scripts/check-file-size.test.sh`'s 18c predicate compares figures as strings (#3)

**The defect.** 18c's assertion compares the ledger's figures with `$1 > prev` under `-F'\t'` and
**no `+0` coercion** (`scripts/check-file-size.test.sh:1227-1228`, verbatim):

```bash
assert_eq "the ledger's recorded figures run largest-first" "" \
  "$(awk -F'\t' '!/^#/ && NF == 2 { seen++; if (seen > 1 && $1 > prev) print "entry " seen ": " $1 " > " prev; prev = $1 }' "$real_baseline")"
```

So the comparison is **lexicographic**: `"909" > "1109"` is true, because `9` sorts after `1`. The
predicate therefore only "passes" on a ledger whose largest figure happens to have the most digits
— a 4-digit production ledger where `1152` leads is safe by luck of the digit count, and any
crossing of a digit-count boundary (a 999→1000 move in either book, or a hand-inserted row of the
wrong digit class) can make the predicate pass on a genuinely mis-ordered ledger, or fail on a
correctly-ordered one. The ledger's authoritative order is numeric-descending; the guard never
checks that order numerically.

**Accepted, not fixed.** The harness's own TEETH case depends on the current semantics — changing
the comparison changes what the guard asserts, and that is a shell-harness change, not a docs
change. The fix, when someone makes it, is `($1+0) > (prev+0)` plus an assertion run against the
TEST ledger too (closing gap #2's blind spot); it must be re-measured against the TEETH case in the
same change. See `docs/agents/repo-gotchas.md` for the general lesson (an instrument that checks a
property with the wrong comparator is worse than no instrument, because its green is load-bearing).

**Re-check:** the predicate quoted above, run against both ledgers
(`scripts/file-size-baseline.txt` and `scripts/file-size-baseline-test.txt`) and read for digit-count
crossings; or re-run `bash scripts/check-file-size.test.sh` read-only and note that no case fails
while both of this file's ledger defects are live.

## The AGENTS.md TMPDIR bullet was stale, and the card's replacement cause was wrong too (#4)

**The old claim, verbatim** (`AGENTS.md:238-246` at `69d922ea`, recorded here so a reader who finds
the old text in an old branch or a stale checkout knows which is right):

> - **`TMPDIR` is not a usable workaround for temp-dir pressure in the Rust
>   suite.** Two `commands::files` tests (`completion.rs`, `space_walk.rs`, via
>   `assert_readdir_disagrees_with_sorted_order`) PANIC on unix unless the temp
>   dir's `readdir` is unsorted — i.e. a tmpfs — because their "the survivors are
>   the alphabetically first" assertion needs raw order to disagree with the sort.
>   Two `sandbox` tests shell out to `TMPDIR=/tmp mktemp`, pinning `/tmp`
>   explicitly. So pointing `TMPDIR` at a real disk fixes most tests and breaks
>   those four. (Both halves re-measured, not copied from the plan that recorded
>   them.)

Two of its four load-bearing clauses are false at `69d922ea`, and the card that recorded the
finding (card #107, run measured under PR #273) asserted a cause that is **also** wrong.

**The measured matrix at `69d922ea`** (2026-12-11; instrument: the prebuilt `--lib` binary
`target/debug/deps/archimedes_lib-999b383d802fd51d`, built from this exact commit from a clean
tree, run with `--exact --test-threads=1` and full filter paths; every cell scored on a non-zero
pass count, never on an exit code — a zero-match filter also exits 0):

| `TMPDIR` | `git::non_git_directory_returns_none` | `completion::…_without_an_ancestor_repository` | `completion_dir_truncates_at_the_cap` | `space_walk::collect_files_truncation_keeps_the_alphabetically_first_entries_not_readdir_order` |
|---|---|---|---|---|
| *(unset)* | ok, 1 passed / 1444 filtered out | ok, 1/1444 | ok, 1/1444 | ok, 1/1444 |
| `/home/daniel/tmpdir-rge` (btrfs, verified non-repo: `git rev-parse` → fatal) | ok, 1/1444 | ok, 1/1444 | ok, 1/1444 | ok, 1/1444 |
| **the repo checkout itself** | **FAILED, exit 101**, `panicked at src-tauri/src/commands/git.rs:167:9` | **FAILED, exit 101**, `panicked at …/files/tests/completion.rs:484:5` | ok, 1/1444 | ok, 1/1444 |

(The `/tmp` row of the original matrix is omitted here because this run re-measured three rows,
not four; `/tmp` was measured earlier the same day at the same commit and behaved like the
non-repo row.)

**The correction, in the three sentences that carry it:**

1. The four tests are **not** broken by a non-default `TMPDIR`. The two readdir-guarded fixtures
   (`completion_dir_truncates_at_the_cap`,
   `collect_files_truncation_keeps_the_alphabetically_first_entries_not_readdir_order`) take their
   directory from `tmpfs_base_candidates()`, whose first candidate is `/dev/shm`
   (`test_support.rs:220-227`, consumed via `support.rs:96-114`), and never consult `TMPDIR` on
   Linux while `/dev/shm` is writable.
2. The two git-premise fixtures (`commands::git::tests::non_git_directory_returns_none`,
   `completion_dir_treats_a_gitignore_as_inert_without_an_ancestor_repository`) **are** sensitive
   to `TMPDIR`, but only when the `TMPDIR` directory sits **inside a repository** — `ignore`
   0.4.33's parent-chain probe (`dir.rs:218-246`, gate at `:560-561`) and `git rev-parse`'s own
   discovery both walk up to a `.git`. `/tmp` has no `.git` ancestor (verified:
   `cd /tmp && git rev-parse --show-toplevel` → `fatal: not a git repository`), so the common case
   is safe.
3. The advice that survives is narrower than the bullet's: scope `TMPDIR` to the one frontend
   command **and point it somewhere that is not inside a repository**.

The card (#107) said `TMPDIR` set *anywhere* reddens the four tests because "`ignore`'s
`require_git` walk consults a parent chain that can resolve outside `/tmp`". The mechanism is real;
the conclusion is not — a parent-chain probe from `/tmp` finds no `.git` and cannot fire, and the
four tests pass everywhere except inside a repository. **Where the card and the tree disagree, the
tree wins, and this file says so.**

**The correction's commit.** The `AGENTS.md` rewrite lands in the same run as this file, under the
commit subject `docs: correct the TMPDIR bullet — the four tests are not TMPDIR-sensitive any more`
(Task 1 of the same consolidation); a reader holding an old branch will see the old bullet there,
and this section is the record of which text is right and why. The old bullet itself was written in
`5b18d1e3` (2026-10-25, "docs: record the TMPDIR/readdir portability fact in AGENTS.md") — one day
**before** `df86df8f` (2026-10-26, "test: one self-removing scratch-dir guard in test_support
(#96 task 01)") moved the two cap fixtures onto `/dev/shm` first, which is when the bullet's
premise stopped being true.

**Re-check:** the matrix above, re-run with the newest `--lib` binary
(`ls -t target/debug/deps/archimedes_lib-* | grep -v '\.d$' | head -1`) and the four full filter
paths under `--exact --test-threads=1`, once with `TMPDIR` unset and once with `TMPDIR` set to the
checkout itself. **Do not export `TMPDIR` repo-wide** — prefix one command with it. If
`non_git_directory_returns_none` now *passes* with `TMPDIR` set to the checkout, stop: the
ancestor-probe behaviour has changed and this section needs re-deriving, not re-quoting.