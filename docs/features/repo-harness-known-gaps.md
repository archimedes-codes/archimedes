---
status: live
last-verified: 2026-12-11
verified-by: >-
  everything below re-measured at `69d922ea` on 2026-12-11 — the tree of this branch at its base,
  `git rev-parse --short HEAD` → `69d922ea` — by direct instruments: `grep -rn "mktemp" src-tauri/`
  (zero matches); `find src-tauri -name 'sandbox*.rs'` (nothing); the content grep
  `grep -n 'mktemp\|sandbox' scripts/check-temp-dir-census.sh`, which is what anchors the stale
  citation (the comment block is the one opening "`-type d` IS LOAD-BEARING", and the same
  justification repeats in the self-test's `# Case 8: A PLANTED REGULAR FILE MUST NOT FAIL` comment,
  so this record cites the file plus the quoted comment text rather than line numbers
  alone); 18c's own awk predicate re-run against both size ledgers — it prints the literal
  `entry 16: 1151 > 1109` against `scripts/file-size-baseline-test.txt` and nothing against
  `scripts/file-size-baseline.txt`; the comparison inside that predicate then measured with its
  own forced-form instrument and found NUMERIC, not the textual one an earlier reading of the same
  awk asserted (section (#3) records the measurement, the refutation, and what it leaves standing); the prebuilt `--lib` test binary built from this exact commit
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
before "fixing" any of the **eight** below, and before concluding that a guard's green says anything
about the thing its comment claims. One of the first four (#3) is not a defect: it records a claim
this file made, the measurement that refuted it, and the two smaller things that remain of it. The
last four (#5), (#6), (#7) and (#8) are what the widening of the walk to `crates/` left standing: two
holes it exposes — a remainder that no number can gate, and a band the ratchet cannot see — one
measured defect in the instrument that reports the first of them, which (#5) depends on and inherits,
and one open threshold decision it shipped without settling, which (#8) records.

**Stamps.** Gaps (#1)–(#4) were measured at `69d922ea` on 2026-12-11, which is what the front
matter's `last-verified` records. Gaps (#5), (#6) and (#7) were measured at `a51160c6` on 2026-12-15
and gap (#8) at `260a107e` on 2026-12-15, and all four carry their stamp inside the section;
**the front-matter date was deliberately NOT advanced**,
because nothing in (#1)–(#4) was re-verified on that date and bumping it would imply otherwise.

## `scripts/check-temp-dir-census.sh` cites a file that left the tree (#1)

**The defect.** The census's comment block — the `-type d` justification, the comment opening
"`-type d` IS LOAD-BEARING, and it is not a rounding decision", with the
same claim repeated in the self-test's case-8 comment (`# Case 8: A PLANTED REGULAR FILE MUST NOT FAIL`,
located with
`grep -n 'mktemp\|sandbox' scripts/check-temp-dir-census.sh`, which is why this paragraph names no line
numbers) — says the `-type d` filter is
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

The same stale justification repeats in the self-test's case-8 comment — the one opening
`# Case 8: A PLANTED REGULAR FILE MUST NOT FAIL`, which reads:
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
(`LC_ALL=C sort -t"$TABS" -k1,1rn -k2,2`, inside `update_class_ledger` — the sort that writes
`new_baseline` and then `cat`s it into the committed ledger). Measured directly at
`69d922ea` (2026-12-11): rows 14-17 read `1152`, `1109`, `1151`, `1072` — the two middle figures
are swapped.

**Why nothing catches it.** 18c's ordering predicate
(`scripts/check-file-size.test.sh`, where `real_baseline` is bound to
`scripts/file-size-baseline.txt`) runs only against the **production** ledger; the test ledger is held
as a path string but gets no sortedness
assertion. Every `sort` in `check-file-size.sh` ranks freshly-measured data, and `read_baseline`
treats the ledger as a set — so a hand-edited or half-updated out-of-order ledger produces a
perfectly green guard. Re-measured at `69d922ea`: running 18c's own awk predicate against the TEST
ledger prints `entry 16: 1151 > 1109` (the literal output — no prefix); against the production
ledger it prints nothing.

**The attribution is `4cce1441`, measured from history, and it reproduces** (2026-12-08, *feat
(scratchpad): the session survives a restart — persist, re-attach, and stop claiming it is
incognito*). Both commits are `main`-reachable. At `94af00d1` the row sits in
order: its figure is `1079`, two rows below `1109 …/provider_oauth_flow.rs`, so the book is
correctly descending (`… 1124 fulcrum_seams.rs, 1109 provider_oauth_flow.rs, 1086
db/tests/sessions.rs, 1079 batching/tests/mod.rs …`). At `4cce1441` the same row's figure is edited
**in place**, `1079 → 1151`, and `1151` outruns its neighbours, so the inversion is born; the
commit's own ledger diff is the whole story — `1079` becomes `1151` **without moving**, which
puts the figure above `1109`'s row but leaves the row where it stood. That reading survives because
an in-place
figure edit is exactly the change no instrument can see: the guard has no ordering variable at all
and no assertion checks the test book, so raising a figure past its neighbour is green everywhere.
`sort` itself is not the culprit (measured in isolation, the exact sort command orders
`1152/1109/1151/1072/1051` correctly descending).

**Mechanism and attribution are different claims, and neither stands in for the other.** The
interrupted-`--update` hazard is real and stays recorded — a bare run re-sorts unconditionally, so
one that died between the two books would leave both internally sorted — and it is why this row was
first read as an interrupted run, from the reproduction alone. What the history settles is which
mechanism produced THIS row, and it is not that one.

**Accepted, not fixed.** Repairing it needs a hand-move or `--update`, and `--update` rewrites
**both** ledgers — measured on an isolated copy at `69d922ea`: the production book loses two rows
(`agent/provider_auth/refresh.rs`, `App.tsx`) and re-measures **three figures** — `config.rs`
**1301→1281**, `MessageList.tsx` **771→756**, `tray.rs` **909→905** — while the test book
re-measures **five named figures** and `skills.test.ts` and `provider_oauth_flow.rs` move position —
and that run's own summary counted the movement as a **sixth** test figure even though its per-row
list substantiates only the five, the discrepancy being recorded rather than papered over. Both
tallies are `docs/agents/file-size.md`'s item 4, whose per-row list is the authority here; the run
was **not** re-executed to settle the count, because re-running `--update` is the one mutation this
record exists to warn against. That is a ratchet change, not a docs change. See
`docs/agents/file-size.md` for the placement rule (a `N` row goes where
`LC_ALL=C sort -k1,1rn` puts it — after every row larger,
before every row smaller) and for why the duplicate-row trap matters more than this one.

**Re-check:** 18c's predicate against the file —

```bash
awk -F'\t' '!/^#/ && NF == 2 { seen++; if (seen > 1 && $1 > prev) print "entry " seen ": " $1 " > " prev; prev = $1 }' scripts/file-size-baseline-test.txt
```

Expected output while this defect is live: the literal line `entry 16: 1151 > 1109`. Expected
after a repair: nothing.

## The 18c ordering predicate compares NUMERICALLY — and its coverage, not its comparator, is the gap (#3)

**The claim this section replaces, and why it was refuted.** An earlier reading of this file asserted
that 18c's ordering predicate compares the ledger's figures textually, on the strength of a `-F'\t'`
split carrying no `+0`, and argued a digit-count crossing from it. **That claim was false and is not
restated anywhere in this file.** It is recorded here anyway, because the reasoning that produced it
reproduces itself in the next reader: the awk really does have no `+0`, so the next person to read
line 1227 really does conclude the same thing.

```bash
assert_eq "the ledger's recorded figures run largest-first" "" \
  "$(awk -F'\t' '!/^#/ && NF == 2 { seen++; if (seen > 1 && $1 > prev) print "entry " seen ": " $1 " > " prev; prev = $1 }' "$real_baseline")"
```

**The measurement that refuted it — 2026-12-11, re-run against the committed scripts at `69d922ea`;
`git diff --stat 69d922ea HEAD -- scripts/` prints nothing, so every figure in this section is the
same figure the earlier reading measured.** One awk, one pair, three ways of comparing it. `FIRES`
means the predicate's `print` would have run:

```bash
printf '1086\tx\n909\ty\n' | awk -F'\t' '{if(NR==1){p=$1}else{
  printf "verbatim       : %s\n",(($1>p)?"FIRES":"silent");
  printf "forced-string  : %s\n",((($1"")>(p""))?"FIRES":"silent");
  printf "forced-numeric : %s\n",((($1+0)>(p+0))?"FIRES":"silent");}}'
```

    verbatim       : silent
    forced-string  : FIRES
    forced-numeric : silent

(GNU Awk 5.4.1.) **Verbatim tracks the numeric reading and disagrees with the textual one.** The
pair is `1086` over `909` — the ledger's own digit-count crossing, entries 8 → 9 of
`scripts/file-size-baseline.txt`, `src-tauri/src/agent/errors.rs` at `1086` and
`src-tauri/src/commands/tray.rs` at `909` — and it is the discriminating pair: forcing the operands
to strings is the only one of the three readings that would have fired.

**The mechanism is POSIX's strnum rule, and it has nothing to do with `+0`.** A field assigned from a
split is a *string* — `-F'\t'` does change how awk tokenises — but a string that looks like a number
is tagged a **strnum** and carries its numeric value along with its text, so a comparison against
another numeric-looking operand is a **numeric** comparison however the field arrived. `-F'\t'` is
why `"909"` and `"1109"` are different strings at all; it is not what decides how they compare. The
rule also fires on a figure carrying its neighbour, which is the same rule seen from the far side: a
`999` row sitting ABOVE a `1000` row — a real inversion — prints `verbatim : FIRES` while the
forced-string reading prints `silent`, measured 2026-12-11 with the instrument above fed `999`
first and `1000` second. Read the other way round, a `1000` row above a `999` one — correct
descending order, no inversion — prints `verbatim : silent` and the forced-string reading `FIRES`,
the same shape as the pair this section opens with. The first half is the case that matters: a
string reading would have let a real inversion pass.

**What the real predicate actually does.** Run against the committed ledger, verbatim:

- `scripts/file-size-baseline.txt` → **nothing**. `1086` at entry 8 above `909` at entry 9 is
  correctly DESCENDING and must print nothing; it does. Under the refuted reading it would have
  printed `entry 9: 909 > 1086` and reddened a correctly-ordered ledger — that contradiction is why
  the reading was wrong, not merely unproven.
- `scripts/file-size-baseline-test.txt` → the literal `entry 16: 1151 > 1109`, gap #2's row and
  gap #2's only symptom.
- A synthetic two-row book holding a real `708` → `736` inversion (`736` BELOW `708`) →
  `entry 2: 736 > 708`. The predicate catches the inversion it exists to catch.

**The durable lesson, which is worth more than the claim it replaces.** The absence of `+0` does not
make an awk field comparison textual, and there is no textual-comparison warning printed anywhere to
warn you. An instrument can look wrong and be right; the way to settle it is to force both operands
to the reading in doubt and compare, which is the instrument above — not to read the source and
reason from its shape. A second, smaller reason the old claim never reproduced: the digit-count
argument was built on a pair the predicate never sees. `1086` and `909` are never compared with each
other, because `prev` is the previous entry's figure; the pair only exists as an abstraction, and the
abstraction was the wrong one.

**Accepted, not fixed — and what is actually left.** Two things survive the refutation, and neither
is a defect in the predicate:

- **The ordering property is unchecked by the GUARD and checked only for the PRODUCTION book by the
  harness.** `grep -c '\bprev\b' scripts/check-file-size.sh` → **0**: the guard never looks at order
  at all, every `sort` in it ranks freshly-measured data and `read_baseline` treats the ledger as a
  set, so an out-of-order ledger is green to the guard and red only in 18c — which CI's `scripts`
  job runs, as its **`Test the file-size ratchet check`** step (`run: bash
  scripts/check-file-size.test.sh`, in the `Shell scripts` job of `.github/workflows/ci.yml`; the step
  name is the anchor and no line number is quoted, because the number moves whenever anything above it
  changes — ADR 0125 §2 ranks file + symbol + test name first and does not rank `file:LINE` at all)
  and `make check` does not (`Makefile:424-429` is
  `cargo fmt --check`, `clippy`, `cargo test`, `pnpm build`, `pnpm test`). The test ledger gets no
  sortedness assertion at all, which is gap #2 and is the part worth acting on.
- **18c could be pointed at the TEST ledger too.** That is a RECOMMENDATION, not a defect: nothing is
  broken today, the predicate is correct as written, and adding a comparison is a shell-harness
  change that must be re-measured against 18c's own TEETH case in the same change. It is listed here
  only so it is not mistaken for an oversight.

The sibling to read is `docs/agents/file-size.md`, in its ledger-ordering section — that is where a
reader repairing an out-of-order row actually needs to go, for the placement rule and for why the
duplicate-row trap outweighs this one. It does not carry the refuted comparator: its own ordering
item was corrected to NUMERIC in this same review round, and `docs/agents/repo-gotchas.md` says
NUMERIC too, so there is no stale sibling left to name here.

**Re-check:** the three-way instrument above, then the predicate verbatim against both ledgers
(`scripts/file-size-baseline.txt` and `scripts/file-size-baseline-test.txt`) and against a synthetic
inversion such as `708`-then-`736`. Expected, while this holds: `silent / FIRES / silent` for the
pair, nothing against the production ledger, `entry 16: 1151 > 1109` against the test ledger,
`entry 2: 736 > 708` for the inversion. A `silent` forced-string reading would mean the strnum rule
no longer holds on the awk in use and this section needs re-deriving, not re-quoting.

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

## The sub-1,000 inline-test remainder is guarded by prose alone, and the coverage that is missing is its coverage, not its threshold (#5)

**Measured 2026-12-15 at `a51160c6`.** Instrument for every figure below: `scripts/check-file-size.sh`'s
own `code_lines` (`check-file-size.sh`, the `code_lines()` definition, whose body is the literal
`grep -vcE '^[[:space:]]*(//|\*|/\*|$)'`) over the guard's own `walk_tracked_files` and
`classify_file`, both sourced from the script rather than reimplemented, so these are the same
numbers CI computes. Anchors in this document name a SYMBOL, never a line: three repair passes on
this branch found every `file:LINE` citation in it displaced by the widening it documents, and a
displaced line anchor is worse than no anchor because it still looks checkable.

**The gap.** ADR 0112 ("The size ratchet governs TEST sources as their own class, gated at the same
1,000 code lines as production") closes the relocation dodge only where the moved region is over the
test gate, and says so in as many words: "**The 1,000 gate does not close the dodge for a file whose
inline region is smaller than 1,000.**" What closes that remainder, the same ADR says, "is not a
number": it is `AGENTS.md`'s subject-count rule — no `describe` / `#[cfg(test)]` block over ~25
**unrelated** tests. That rule is enforced by nothing. `grep -rn 'test attributes\|#\[test\]\|#\[tokio::test\]'
scripts/ .github/workflows/` → **0 matches**; `make check` is `cargo fmt --check`, `clippy`,
`cargo test`, `pnpm build`, `pnpm test` and touches no such rule either. So the whole of the
sub-1,000 remainder rests on a reader choosing to obey a sentence.

**The engine holds that shape at scale.** Of the **31** production files under `crates/` over the
800 hard gate, **19** carry an inline region over 700 code lines, measured with the guard's own
`inline_test_split` (`check-file-size.sh`, the `inline_test_split()` definition) — the first cut of an
instrument that is itself defective, recorded as (#6). The denominator is worth stating because two
files do not carry the shape at all: 30 of the 31 have an inline region (the 31st is
`crates/archimedes-codes-harness-worker/src/fixtures/worker.rs`, 812 code lines, no `#[cfg(test)]`
anywhere), and 11 of those 30 carry a region of 700 or under — `harness/prompt.rs` at 689 is the
largest of them. Reproduce the numerator with the guard's instruments:

```bash
# Source the guard's OWN two functions — do not retype the predicate, and do not paste a
# line range: the ranges drift every time the script gains a comment. Extract each
# definition BY NAME with awk, reading from the closing brace at column zero, which is
# the only top-level brace this script's functions have.
source <(awk '/^(code_lines|inline_test_split)\(\) \{/{p=1} p{print} p&&/^\}/{p=0}' scripts/check-file-size.sh)
for f in $(git ls-files -- 'crates/*.rs'); do
  n="$(code_lines "$f")"
  if (( n > 800 )); then
    cut="$(awk '/#\[cfg\(test)\]/{exit} {print}' <"$f" | grep -vcE '^[[:space:]]*(//|\*|/\*|$)' || true)"
    cut="${cut:-0}"
    if (( cut < n )) && (( n - cut > 700 )); then
      printf '%s\t%s\n' "$((n - cut))" "$f"
    fi
  fi
done | wc -l      # 19, at a51160c6
```

Written as `if` blocks rather than the shorter `(( … )) && …` chain on purpose: an arithmetic test
that fails exits 1, and a reader who pastes the chain into a `set -e` shell has to know whether that
status kills the loop or only the iteration. The `if` spelling does not depend on the answer.

**Why it is not red.** A guard reddens a measured number. There is no number to measure here: the
rule counts *subjects*, and a subject is a judgement about what a block's tests have in common. The
guard's own header already disclaims the role this would need — it is "A LOOK-AT TRIPWIRE, NOT A
DEFECT THRESHOLD: subject count is still what decides whether a split is done (AGENTS.md)". Nothing
contradicts that division of labour; the remainder is simply where it stops.

**Why a numeric gate at 25 would be WRONG — this is the part to keep.** A gate at 25 would not be a
stricter version of the rule, it would be a gate on a different quantity, and it would fire in the
one place `docs/agents/test-counts-and-splits.md` rules the code is *correct*:

- The rule's trigger is **subject count**, and its own words are "no single block may hold more than
  ~25 **unrelated** tests". The 25 is a tripwire to go find the boundary, explicitly "not a number
  to satisfy".
- The same doc's "cases the rule PERMITS" section names
  `src/components/ChatStreamMentionPicker.test.tsx`'s
  `describe("ChatStream — the mention/file-completion pickers (ADR 0031/0033)")`, which "holds ~60
  tests over **ONE subject** … Far over 25 and correct — do not split it."
- So a hard gate at 25 reddens a block the doc permits, and gates the *count* the doc says is not the
  trigger. It would also be wrong in the other direction: the same doc holds "a 20-test block that
  spans two is already wrong", which no threshold of any size catches.

The quantity the rule names is not computable by `grep`, and no instrument in this repo counts test
*attributes* at all — the 0 matches above are the measurement of that absence. This is the same
failure shape as (#3): the gap is in what is covered, not in the number chosen. A gate at 25 would
narrow coverage of the wrong thing while looking like it had closed the gap.

**Accepted, not fixed — and the fix needs a decision, so none is proposed here.** Two decisions have
to be made before any of this can be built, and neither is this file's to make: whether the tripwire
is allowed to be a count at all (if it is, it contradicts the permit rule above and
`docs/agents/test-counts-and-splits.md` has to change first), and what an *enforceable* proxy for
"unrelated" would be — subject-named blocks, per the counter-example the same doc cites, is the only
candidate the tree offers. Until one of those is made, the follow-up is to decide, not to implement.
Do not add a count gate on the strength of this section alone.

**Re-check:** `grep -rn 'test attributes\|#\[test\]\|#\[tokio::test\]' scripts/ .github/workflows/`
(expected: nothing, while this gap is live), and the loop above (expected: `19` at `a51160c6`; a
different figure is drift in the tree, not this gap closing). Cross-links:
`docs/research/file-size-ratchet-crate-blindspot.md`, which measured the `crates/` blind spot this
widening closed and is where the 181-file figure comes from; ADR 0112's "honest boundary of that
claim" paragraph, which is the hand-off this gap is about.

## The 700–800 band is unguarded against a dropped ledger entry, and the widening put four engine files in it (#6)

**Measured 2026-12-15 at `a51160c6`.** Same instrument as (#5): the guard's own `code_lines` over
`walk_tracked_files` + `classify_file`.

**The gap, in the harness's own words.** `scripts/check-file-size.test.sh` records it in case 18e's
header comment ("THE BASELINE IS MACHINE-GENERATED, NOT HAND-AUTHORED"), at the "WHAT IT PINS NOW"
bullet about a file over the 700-line seed threshold with no entry — the guard "does NOT refuse this
itself — it refuses an un-ledged file only above the **800 HARD_GATE**, so a 700-to-800 file can be
dropped from the ledger and then grow freely", and the harness measured an **800**-code-line file
whose ledger entry was deleted exiting 0, and "exits 0 again after growing to **999** lines". Two
anchors, no line numbers: the case header and the phrase `800 HARD_GATE` — gap #3's predicate
re-verification is the same rule applied, naming the awk predicate and the ledger it reads rather
than a line in either). The seed the entry is *lost* against is
`SEED_THRESHOLD=700` and the gate it is *refused* against is `HARD_GATE=800`
(the `HARD_GATE` and `SEED_THRESHOLD` assignments in `check-file-size.sh`'s `THE NUMBERS` block), so
the band between them is where deleting one row is free.

**Four engine files now sit in that band**, measured with `code_lines` over the engine `.rs` files
under `crates/`, all four ledgered in `scripts/file-size-baseline.txt` as of `a51160c6`:

| code lines | path |
|---|---|
| 789 | `crates/archimedes-codes-harness-core/src/provider_auth/budget.rs` |
| 758 | `crates/archimedes-codes-harness-core/src/provider_auth/litellm_oauth.rs` |
| 749 | `crates/archimedes-codes-harness-coding/src/hostenv.rs` |
| 719 | `crates/archimedes-codes-harness-web/src/providers/duckduckgo.rs` |

The surrounding denominators, same run: **181** engine `.rs` files tracked (`git ls-files --
'crates/*.rs' | wc -l`), of which the guard's walk classifies **146 production + 35 test**; **35**
engine production files over the 700 seed; **31** over the 800 gate; the **four** above in the band
between. The band's edges are unambiguous at this HEAD — no engine production file measures exactly
700 and none measures exactly 800, so "over 700" and "700-and-over" are the same 35, and "over 800"
and "800-and-over" are the same 31. Before the widening the band held only `src-tauri/` files and no
engine file was in it at all; the widening did not create the hole, it moved four files into it.

**Why it is not red.** It cannot be. Nothing reddens on a *missing* row: `read_baseline` treats the
ledger as a set and the guard's refusals are all "this file is over the gate and is not in the book".
A file at 719 with its row deleted is under the gate, so there is no refusal to make, and the ratchet
comparison has no recorded figure to grow from. The only thing that sees the deletion is the harness's
own 18e predicate, and 18e is the harness's teeth, not the guard's — CI's `scripts` job runs
`bash scripts/check-file-size.test.sh` as its **Test the file-size ratchet check** step (the step
name is the anchor), and `make check` does not run it at all.

**Accepted, not fixed.** Closing it means widening the guard's un-ledgered refusal from
`HARD_GATE=800` down to `SEED_THRESHOLD=700`, which is a change to what the guard refuses and not a
docs change: it has to be re-measured against 18e's own TEETH cases in the same change, and against
the four files in the table above, because it would newly refuse the deletion of each of their rows.
That decision — whether the guard's floor moves to the seed, or whether the guard stays at the gate
and 18e stays the only thing watching the band — is the follow-up's to make, so no fix is proposed
here. What this section records is only that the band is now wide enough to matter outside
`src-tauri/`, and that four named files are standing in it.

**Re-check:** the guard's `code_lines` over the engine `.rs` files, counting production files in
`700..=800` (expected: the four above, at `a51160c6`), and case 18e's header comment for the
`800 HARD_GATE` / `999` measurement. If the guard's un-ledgered refusal ever starts at the seed
rather than the gate, this section is the stale one and the band is closed. Cross-link:
`docs/research/file-size-ratchet-crate-blindspot.md`.

## `inline_test_split` cuts at the first `#[cfg(test)]`, and four engine files decorate a `use` with one (#7)

**Measured 2026-12-15 at `a51160c6`.** Both figures below come from the guard's own functions,
sourced from `scripts/check-file-size.sh` rather than retyped: `code_lines` and `inline_test_split`,
by the definitions of those two names — anchored by symbol because the line numbers this document
used to carry for both were displaced twice by the widening it documents.

**The defect.** `inline_test_split` cuts a file at the **first** line matching
`/#\[cfg\(test)\]/` (`awk '/#\[cfg\(test)\]/{exit} {print}'`) and prints everything above the cut as
production and everything below it as inline tests. That is correct for the shape the function was
written for — one `#[cfg(test)] mod tests` at the bottom — and wrong for a file where a
`#[cfg(test)]` decorates a conditional `use` near the top, because then the cut lands before the
production code instead of after it. **Four engine files, at five sites, have a `#[cfg(test)]`
decorating a `use` rather than a test module**:

- `crates/archimedes-codes-harness-coding/src/harness/tool_specs.rs` — **two** sites, `:3` and `:7`,
  both decorating a `use` from `archimedes_codes_harness_core` (`quoted_defect_raw`, and
  `provider_types::{ToolCall, MAX_DEFECT_RAW_BYTES}`). Its real test module is the `#[cfg(test)]` at
  `:404`, over `mod tests`.
- `crates/archimedes-codes-harness-worker/src/harness/loop.rs` — `:48`, over `use
  archimedes_codes_harness_coding::tools::{ContentBlock, ToolResult}`.
- `crates/archimedes-codes-harness-worker/src/harness/loop/turn.rs` — `:17`, over `pub(super) use
  crate::harness::turn_primitives::declared_alias_of`.
- `crates/archimedes-codes-harness-worker/src/worker/manager/mod.rs` — `:42`, over `pub(crate) use
  subagent_flow::{…}`.

Three of the four are in `archimedes-codes-harness-worker`. Reproduce, keeping the hits whose next
line is a `use` — **including `pub(super) use` and `pub(crate) use`**: the awk block below admits both
forms, and they are the only two of the five sites a bare-`use` grep can lose. This sentence once
claimed that such a grep matched only `tool_specs.rs`, two of the four files, because "the other three
sites carry a visibility qualifier," and both halves of that were wrong by measurement — re-run at
`260a107e`, a bare-`use` grep (`^[[:space:]]*use`) finds **three sites across two files**,
`tool_specs.rs` at `:3` and `:7` plus the unqualified `loop.rs:48`, and exactly **two** of the five
sites carry a qualifier (`turn.rs:17`, `manager/mod.rs:42`). The grep that does return `tool_specs.rs`
alone is the one that admits the visibility qualifier, which finds **five sites across four files** —
the whole set, not a subset, so no grep can single out `tool_specs.rs` by dropping sites. Anchoring is
NOT the discriminator here either, and the reading that reached for it was measured and rejected:
**none of the five sites is indented**, all five sit at column 0, so an anchored `^use` variant returns
the same three sites in the same two files as the bare form and admitting the qualifier at column 0
restores all five. The lesson the sentence was reaching for survives, but attached to the right
grep: an exhaustiveness claim written from the wrong one disagrees with the tree — by two files and
two sites in this instance — and the awk block below is written so the five sites cannot be lost by
the reader's grep rather than by the tree's.

```bash
git ls-files -- 'crates/*.rs' | while read -r p; do
  awk -v P="$p" '/#\[cfg\(test\)\]$/{prev=1; next}
    prev==1{ if ($0 ~ /(^|[[:space:]])(pub\([a-z]+\)[[:space:]]+)?use[[:space:]]/)
               print P":"NR-1"\t"NR"\t"$0; prev=0 }' "$p"
done      # 5 sites across 4 files, at a51160c6
```

**The measured cost, on `tool_specs.rs`, from both instruments — which produced which.** The guard's
own pair, run on that one file:

```bash
source <(awk '/^(code_lines|inline_test_split)\(\) \{/{p=1} p{print} p&&/^\}/{p=0}' scripts/check-file-size.sh)
f=crates/archimedes-codes-harness-coding/src/harness/tool_specs.rs
w="$(code_lines "$f")"; echo "$w$(inline_test_split "$f" "$w")"
```

- **`code_lines` says 1,385; `inline_test_split` prints `(production 1 + inline tests 1384)`** — the
  guard's figure, and it is wrong in the direction that reads as *maximal* dodge. Its "1 production
  line" is the file's single non-test import (`use serde_json::json;` at `:1`); everything else,
  including 400 lines of production code, is counted as tests because the cut fired at `:3`.
- **The real split, at the test module at `:404`, is 264 production + 1,121 inline tests** — measured
  with the same `code_lines` predicate applied to the two halves: `head -n 403` → **264**, and
  `tail -n +405` → **1,120**, plus the `#[cfg(test)]` attribute line itself, which the head-count
  excludes and the whole-file count includes. **264 + 1,121 = 1,385**, the whole-file figure, which
  is the check that the halves are right and that only the *boundary* moved.

So the two instruments differ by 263 lines on this file's production half, and the guard's reading is
the one an agent will act on: a reader who runs `inline_test_split` on `tool_specs.rs` and reports
"1 production line" concludes the file is a shell, when 264 of its 1,385 code lines are production.

**Why it is not red.** The split is never compared against a gate. `inline_test_split`'s own comment
states the design constraint that leaves this open: "Nothing here can turn into a second instrument:
the value is only ever interpolated into a message, never compared against a gate or a threshold."
A message is not checked, so a wrong message is green. And on today's tree the function does not run
at all on any of the four files: the split is only printed for a production file the guard is already
refusing, and all four are baselined and none has grown, so a run of the guard at `a51160c6` prints
their figures nowhere — `bash scripts/check-file-size.sh` exits 0 and names none of them. The harness
mirrors the same cut in `instrument_cut_lines` (`check-file-size.test.sh`, that function's own
definition), whose comment
says the mirror exists "so the two cannot drift silently"; that guard is against the two *instruments*
drifting, not against either one being wrong, and both carry the identical first-match cut, so they
drift together and stay agreeable.

**Accepted, not fixed.** It is a genuine, measured defect in the instrument; it is **not** caused by
the `crates/` widening, which only made these four files visible, and fixing it is out of scope here.
The fix is not obvious either, and needs a decision rather than an edit: cutting at the first
`#[cfg(test)]` *followed by a module* would handle all five sites and is the narrow change, but it is
a change to what the guard prints in a red message, and 18b's split case pins that message's exact
shape — `fixture inline_split_reported` asserts the literal string
`src-tauri/src/splitreport.rs: 1011 code lines (production 1000 + inline tests 11)`, and its
cross-check asserts the production half equals `instrument_cut_lines`'s figure — so any change to
the cut has to be re-measured against that case in the same change. **Note what that case does NOT
cover, because it is why the defect is still green:** its fixture is
`#[cfg(test)]` immediately followed by `mod tests {`, the correct shape, so the first-match cut and
the module cut agree on it and the case cannot see the difference. A fix has to add the
decorated-`use` shape to 18b, not merely survive it. Whether the split should instead be reported
per test module is a larger question and belongs to the same follow-up. This section exists so that
the figure is not rediscovered: record the number as 264 + 1,121, never as 1 + 1,384.

**Re-check:** the awk above (expected: 5 sites, 4 files, at `a51160c6`), then the two-instrument run
on `tool_specs.rs` (expected: whole `1385`, guard's split `(production 1 + inline tests 1384)`,
real split `264 + 1,121`). If `inline_test_split` has been taught to cut at a module boundary, this
section is the stale one and should be deleted rather than re-quoted. Cross-link:
`docs/research/file-size-ratchet-crate-blindspot.md`; the numerator in (#5) is measured with the
defective instrument and inherits its defect.

## The engine's 43 grandfathered ledger figures are frozen by measurement, not endorsed by the thresholds they were seeded against (#8)

**Measured 2026-12-15 at `260a107e`.** Instruments below are the repo's own — `git ls-files`, the two
size ledgers as committed, and `verdict_class`'s three arms read out of `scripts/check-file-size.sh`
rather than paraphrased. No threshold was re-derived and no ledger was re-run to produce this section.

**The provenance, in the research doc's own Q3 timeline.** Every threshold the ratchet runs on was
decided in a window in which the engine was not in the tree at all:

| Hash | Date | Event | `crates/` files |
|---|---|---|---:|
| `eb8ac18b` | 2026-11-05 | engine moved in as `fulcrum-core` — the only pre-guard appearance | 157 |
| `820baf6b` | 2026-11-05 | engine **removed**, became a rev-pinned git dependency | 0 |
| `22f61dd1` | 2026-11-17 | the ratchet is born: `HARD_GATE=1000`, `SEED_THRESHOLD=700`, both ledgers | 0 |
| `1c302095` | 2026-11-22 | ADR 0112 + 0113 committed | 0 |
| `d3e552ea` | 2026-11-23 | **`HARD_GATE` 1000 → 800**; `AGENTS.md`'s 600–800 band | 0 |
| `265c2a6c` | 2026-12-14 | engine moves IN as seven `archimedes-codes-harness-*` members | 202 |

`HARD_GATE=800` and `SEED_THRESHOLD=700` today are the assignments of those names in
`check-file-size.sh`'s `THE NUMBERS` block; the test
class's `TEST_HARD_GATE` and `TEST_SEED_THRESHOLD` are both 1,000 two assignments below them. The engine's rows
are **35** in `scripts/file-size-baseline.txt` and **12** in
`scripts/file-size-baseline-test.txt`, counted as `grep -c $'\tcrates/'` over each — **47** ledger
rows the engine did not have before `265c2a6c`, which is the figure ADR 0112's 2026-12-15 amendment
independently states. Of those 47, the **43** the research doc names — "widening without a
simultaneous ledger reseed reddens CI on 43 files" — are the engine files this section is about.

**What the research doc rules, and what this branch then did.** `docs/research/file-size-ratchet-
crate-blindspot.md` says at its Gaps section: "**The threshold decision is unmade.** Nothing in this
report decides whether 800/1,000 applies to engine code or must be re-derived. **A person must settle
it** before (a) vs (b) can be chosen," and its Next step calls that question "the only fork that
changes the shape of the fix." The branch then shipped the widen-and-reseed, which is option (a) only
if 800/1,000 is defensible for engine code, and the fork was not settled first. The record that it
was left open existed nowhere else in the repo when this section was written: a grep for the research
doc's own phrasing of the unmade decision, `git grep -ln 'threshold decision is unmade' -- docs/`,
returned the research doc alone, and `git grep -ln 'grandfather' -- docs/decisions/` returns nothing
at all — no ADR accepts the engine's figures at 800/1,000. (The first of those two now also matches
this section, because this section quotes it; the second does not, and that is the one worth
re-running.) ADR 0112's 2026-12-15 amendment asserts the opposite of a problem where there
is none: "**The thresholds and the dodge arithmetic are unchanged by the widening**," which is true of
the VALUES and silent on whether they are RIGHT for a tree they were never derived from.

**So the 43 figures are frozen, not endorsed.** Each was seeded by `--update` measuring the file as it
happened to be on the day the walk reached `crates/`, and nothing in that act asked what the
threshold should be for engine code. Read the ledger as "this file is recorded at N and may not
grow," never as "N is where this file was judged acceptable."

**Why it is not red.** Because no verdict ever reads `gate` for a file that has a ledger row.
`verdict_class` (`check-file-size.sh`, that function's own definition) walks its three arms in order:
the exempt arm — the one under `if ((exempt_hit))` — compares `measured_count > gate`, the
un-ledgered arm — the one under `if [[ -z "$baseline_count" ]]` — also compares `measured_count >
gate`, and the arm a baselined file reaches — the one whose condition is `((measured_count >
baseline_count))` — is this and only this:

```bash
    if ((measured_count > baseline_count)); then
      n_here=$((n_here + 1))
      split=""
      ((report_split == 0)) && split="$(inline_test_split "$root/$path" "$measured_count")"
      printf '  %s: %s > baseline %s%s — either shrink it or re-run with --update and justify it in the PR body\n' "$path" "$measured_count" "$baseline_count" "$split" >>"$violations_class"
    fi
```

The arm's own lines contain no read of `gate` at all, and that is the fact this section
rests on — not an absence across the whole function. `verdict_class` does contain the word
elsewhere, and naming those places is stronger than the absence, because it says where the gate
binds: it is declared in the function's `local` list and assigned from `class_gate "$cls"`, compared
in the exempt arm's only test (`if ((measured_count > gate))` under `if ((exempt_hit))`) and in the
un-ledgered arm's only test (the same comparison under `if [[ -z "$baseline_count" ]]`), and printed
in both of those arms' violation messages and in the red-run's class header
(`printf '  %s class — gate %s, ledger %s:\n'`). The load-bearing subset is the two
comparisons, and neither is reachable by a file that HAS a ledger row: the exempt arm has already
`continue`d, and so has the un-ledgered arm. A file with a row reaches only the arm
quoted above, whose single test is `measured_count > baseline_count`. The engine's largest such
file measures 789 code lines (`crates/archimedes-codes-harness-core/src/provider_auth/budget.rs`, whose ledger row reads
`789`), and it is green at 789 whether the gate is 800, 1,200 or unset; only a file the ledger does
not have is ever compared against the gate. That is what makes the threshold question reversible
rather than a blocker: a future decision that engine code needs different numbers is a `--update`
re-run that rewrites the rows, and nothing is permanently blessed by having been seeded once.

**Accepted, not fixed.** Settling the threshold is a decision for a person and not for this register,
and proposing one here would be the same mistake in the other direction — a number written down by
somebody who has not weighed the engine's test distribution would become the de facto answer by
existing. What this section fixes is the record, not the number: the fork was open when the widening
shipped, it is still open, and the green above must not be read as an endorsement of 800/1,000 for
`crates/`. Whoever settles it owes ADR 0112 a fresh amendment, which is what its own amendment already
demands of "a future card that wants to move a threshold," and owes the 43 rows a re-seed measured
against whatever the settled numbers turn out to be.

**Re-check:** `grep -c $'\tcrates/' scripts/file-size-baseline.txt scripts/file-size-baseline-test.txt`
(expected: 35 and 12), then `verdict_class`'s three arms read in order (expected: `gate` is
compared in the exempt arm — the one under `if ((exempt_hit))` — and in the un-ledgered arm, the one
under `if [[ -z "$baseline_count" ]]` — the only two comparisons
in the function — and in the baselined arm, the one whose condition is `((measured_count >
baseline_count))`, it is compared nowhere), then `git grep -ln 'grandfather' -- docs/decisions/`
(expected: nothing). If an ADR ever settles the threshold for engine code, this section is the stale
one and should be deleted rather than
re-quoted. Cross-link: `docs/research/file-size-ratchet-crate-blindspot.md` (its Gaps section, items 1
and 4); ADR 0112's 2026-12-15 amendment,
`docs/decisions/0112-the-size-ratchet-governs-test-sources-as-their-own-class-gated-at-the-same-1000-code-lines.md:148`.
