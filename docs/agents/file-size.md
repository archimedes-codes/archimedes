# File size: the instrument, the bands, and why the bar moved

Read this before splitting a file because it is long, before quoting a size
number, or before changing a threshold in `scripts/check-file-size.sh`.

The **rule** lives in `AGENTS.md` (the size bullet). This file holds the
arithmetic, the history of the threshold, and the ways the instruments disagree.

**No count here is a target.** Each is correct only for the commit it was
measured at — re-measure with `bash scripts/check-file-size.sh` before quoting
one.

## Two instruments, and they are not interchangeable

| Instrument | What it counts | Who uses it |
|---|---|---|
| **code lines** | comments and blanks stripped; an inline `#[cfg(test)] mod tests` **counted** | `scripts/check-file-size.sh`, every threshold in the ledgers |
| **raw LOC** | `wc -l`, everything | what a human eyeballs in an editor |

Code lines run **~62–71 %** of raw LOC on this repo's large files, so the two
disagree by a third or more (all three rows below are `94af00d1`'s, stamped
2026-12-03 — they reproduce exactly there with the two commands named under
`## The bands, measured at `94af00d1``; at `11109433` the first row reads
raw 2330 / code 1307):

```
src-tauri/src/agent/session/router.rs     raw 2384   code 1471   (62 %)
src-tauri/src/agent/session/naming.rs     raw 2836   code 2007   (71 %)
src/store/sessions.test.ts                raw 7451   code 5543   (74 %)
```

So **"800 lines" is ambiguous by ~350 lines.** Every threshold in this repo is
**code lines**. When a human states a size in raw LOC, convert before acting.

## The bands, measured at `94af00d1`

**Stamped 2026-12-03, not re-measured.** Every figure in this section — the 584
files, all eight band cells, and the three raw-LOC counts below — reproduces at
`94af00d1` (PR #215's squash on `main`, whose head was `2fb9a2a7`), and it is
that commit, not this one, that they describe. The instrument is
`scripts/check-file-size.sh`'s `code_lines` classifier run over
`git ls-files -z -- src-tauri/src src-tauri/tests src crates` (extension-filtered to
`.rs`/`.ts`/`.tsx`, classified by `classify_file`); raw `wc -l` on these same files
runs **a median 44 % larger** — measured 2026-12-03 across the 62 files at or above
600 code lines at `94af00d1`, where the spread is wide (6 % to 122 %), so treat
"raw is 40–60 % bigger" as a rule of thumb and the ~62–71 % code-division ratio
recorded in `## Two instruments, and they are not interchangeable` as the figure to
convert with. The same stamp lives in
the script today at `scripts/check-file-size.sh:89`, which names the PR head
`2fb9a2a7`; `94af00d1` is the `main`-reachable squash, and a branch-local hash is
not a citation anchor (ADR 0125 §2), so this file cites the squash.

**The pathspec above gained `crates` on this change; the 584 below did not.** Every
figure in this section is `94af00d1`'s, and at `94af00d1` the walk had three roots, so
`crates` names the instrument **as it reads today** and not as it read then — a
re-measure of that commit with today's script is not a re-measure of that commit. The
walk as it stands now selects **1,093** files over the same extension filter, **181**
of them under `crates/` (the seven `crates/archimedes-codes-harness*` engine crates).
So 584 is a dated count of a three-root tree, not the current denominator, and the gap
is the widened root rather than drift in the three it used to name.

1,093 source files (`src`, `src-tauri/src`, `src-tauri/tests`, `crates`; `.rs`, `.ts`,
`.tsx`) is what the walk selects **today**, and unlike the section below it is stated
current rather than dated: **181** of the 1,093 are engine, **912** are the three
pre-widening roots, and the 584 above is neither a subset reading of that denominator
nor a re-measure of it. The band table below stays **584**'s — its cells are a
cell-by-cell measurement of a three-root tree, were not recomputed over four roots, and
the 584 was not rewritten into 1,093, because a figure in this file is only quotable
with the stamp beside it.

584 source files (`src`, `src-tauri/src`, `src-tauri/tests`; `.rs`, `.ts`,
`.tsx`), split by whether the path is a test source:

| code lines | production | test |
|---|---|---|
| ≥ 600 | 14 | 48 |
| ≥ 700 | 12 | 36 |
| ≥ 800 | 9 | 26 |
| ≥ 1000 | 8 | 19 |

In **raw** LOC the same tree reads ≥ 600: 117 files, ≥ 800: 75 files,
≥ 1000: 54 files (also `94af00d1`'s; the same instrument at `11109433` reads 154 / 98 /
76). The production/test skew is the point: **the long tail is
overwhelmingly test sources**, which is why the test class is governed where it
lives rather than excluded (ADR 0112).

## Why the bar moved from "look at it" to "split it"

The policy was originally **1,000 code lines, and size alone is never a reason to
split**, justified by defect data. That data is real and is recorded below — but
it measured a different axis than the one that bites now.

* What was measured: **fix density** and **churn correlation**.
* What was **never measured**: a number for **what a file costs an agent to read.**

The *concern* is not new and must not be presented as new: **ADR 0112 already
records it**, in its rejected-alternatives section, as the requester's position
that "a huge test region is a real navigation and context cost to be *acted on*"
(`docs/decisions/0112-…-1000-code-lines.md:74-76`) — which is why the test class
is gated rather than merely reported. What is absent is a **quantification** of
it. So the 600–800 bar below is a **judgment band chosen from the repo's split
precedent**, not a figure derived from a measurement; do not cite it as measured.

A 1,400-code-line
file is not a defect risk, it is a **context tax paid on every read**, and it is
read with `grep` because nothing in it is findable by name. The bar is therefore
about **navigability and context cost**, not about bugs. Read the defect numbers
below as *refuting "big files are buggy"*, which they do, and not as *refuting
"big files are expensive to read"*, which they do not touch.

So the two claims now coexist, and neither is a mistake:

- **Size does not predict defects.** (measured, below)
- **Size does predict read cost.** (the reason for the 600–800 band)

## The defect data — do not re-litigate it

Fix density by size band is **non-monotonic**: the 600–1000 band is the worst at
**2.61 fixes/kLOC**, and 1000+ is *better* at **1.79**. Correlation between size
and relative churn is **r = 0.057**. **0** defects in the `docs/features/*-known-gaps.md`
set and **0** audit findings attribute a defect to file length.

**Stamped 2026-12-03 — the base of that `r` and of the two fix-density figures above.**
They come from `docs/research/production-godfile-census-and-the-size-metric.md`, whose
own base is `4c06b1de` — **and `4c06b1de` is off-`main`**: it is reachable only via
`refs/remotes/ghpull/202`, whose tip is `18347688` and whose parent is `4c06b1de`. The
durable `main`-reachable anchor for that tree is **`b19dfe2e`** (PR #202's squash), so
cite `b19dfe2e` and name `4c06b1de` only as the census's own base, off-`main`. Four
definitions are required before the figure reproduces, and the census states none of them:

- **file set** — the census's two walks, minus `/tests?/` and `.test.`;
- **n = 111** — files at **pre-`#[cfg(test)]` raw** ≥ 200 lines (full raw ≥ 200 gives 117,
  which is the wrong set);
- **size variable** — **pre-`#[cfg(test)]` raw**, *not* code lines;
- **churn** — Σ(added+removed) from a **pathspec-limited** `git log --numstat <rev> -- <path>`.

A later pass measured **+0.040** with the same instrument at `f343d98a` (2026-12-02, that
pass's own measurement, dated); **the conclusion — relative churn is noise — survives and
strengthens**. **This pass did not re-derive the r series at all**: the census ships no
re-runnable churn command, so there is nothing here to re-run, and that gap is stated
rather than papered over. `r = 0.820` (size ~ *absolute* churn) is a table row of the
census at its `:505` and is deliberately **not** restated here.

This is why the split trigger is still a **subject boundary**, never a line
count, and why `errors.rs` (1,135 code lines whole-file, of which **497 are
production** and the rest its inline test module — both figures `94af00d1`'s,
stamped 2026-12-03; at `11109433` it is 1,086 whole-file with 448 production) was deliberately **not** split:
a coordinated move bought nothing measurable. Splitting for size alone, with no
subject to separate, trades a real cost for a hypothetical one.

## The ratchet, as it is wired today

`scripts/check-file-size.sh` walks **two classes**, each with its own gate, seed
threshold and ledger:

| Class | Hard gate | Seed threshold | Ledger |
|---|---|---|---|
| production | 800 | 700 | `scripts/file-size-baseline.txt` |
| test | 1,000 | 1,000 | `scripts/file-size-baseline-test.txt` |

Ledger contents as measured at `94af00d1`: **10** production entries, **19** test
entries (`grep -cE '^[0-9]+' scripts/file-size-baseline.txt` → 10 and the same
over `scripts/file-size-baseline-test.txt` → 19 at that commit; they reproduce
there digit-for-digit). **The ledger's authoritative current contents are
whatever `bash scripts/check-file-size.sh --update` produces, and this file
deliberately does not restate them** — a restated count is stale within days,
which is the whole defect this section documents. A
baselined file may not grow by even **one** code line — a rise is a `--update`
diff a reviewer sees, never a threshold someone edits. Run it and it prints one
positive line **per class**; check both.

Two deliberate asymmetries, both recorded in the script's own comments:

- The test class is seeded at **1,000, not 700**, so 19 test files are ledgered
  at once instead of 36 (both figures are `94af00d1`'s, stamped 2026-12-03: the
  test ledger holds 19 entries there and 36 test-class files sit at or above 700
  code lines; at `11109433` that second figure is 47). The test-class *gate* is what closes the relocation
  dodge — a file cannot shed lines into its own inline test module to shrink.
- **Five production files sit in the 700–1,000 band and are not exempt** —
  `provider_auth/refresh.rs` 866, `commands/skill_remotes.rs` 797,
  `chat/MessageList.tsx` 771, `commands/tasks.rs` 735, `storage/db/mod.rs` 730 —
  measured at `11109433` (2026-12-03) with the predicate stated here: production
  files with **700 ≤ code_lines ≤ 999** under the guard's own classifier,
  **minus** the members of `exemption_table()`
  (`scripts/check-file-size.sh:344-350`). Ordinary logic is what a ratchet is for.
  **Separately, two exempt files also sit in that range** — `scene.ts` 729 and
  `palettes/everforest.ts` 707 — and they **are** exempt, each for its own
  documented reason (no automated check can see a broken split in `scene.ts`; the
  published-hex tables in `everforest.ts` cannot be edited down without changing a
  shipped colour). An earlier version of this bullet called all four of the then-listed
  files "not exempt", which asserted the opposite of the script, and it listed
  `commands/update.rs` at 734 — that file is **633** code lines at `11109433`, left the band
  entirely (it crossed below the 700 seed at `4fa1a9f3`) and its ledger row was since
  dropped in `92822352`. Under the 800 gate, `refresh.rs` is the only one of those five
  that crosses, and it stands on its ledger entry rather than an exemption.

## The ledger is ordered — and only one harness ever sees it

Both ledger headers say "largest first" (`file-size-baseline.txt:3`,
`file-size-baseline-test.txt:3`), and the order is real — enforced for one of
the two books, `scripts/file-size-baseline.txt`, and enforced by nothing at all
for the test book (item 1) — just not where a reader would look. The
authoritative spelling is
`LC_ALL=C sort -t"$TABS" -k1,1rn -k2,2`: figure numeric-descending, ties broken
by path, and it is what `--update` writes every ledger with
(`update_class_ledger`, `scripts/check-file-size.sh:665`; a second and a third
ranking of freshly-measured data at `:799` and `:969` use the same shape). Five things follow from it.

1. **The order is numeric-descending, and the guard never checks it — only one
   harness does, and only for one book.** Every `sort` in `check-file-size.sh`
   ranks *freshly-measured* data (`:526` sorts the walk, `:665` and `:799` and
   `:969` rank measurements); `grep -c '\bprev\b' scripts/check-file-size.sh` prints **0**
   at `69d922ea` — the script has no ordering variable at all — and
   `read_baseline` (`:567`) parses the ledger as a set — malformed lines refused —
and never compares a row to the one above it. A hand-spliced or out-of-order ledger gets a perfectly green guard.
   The only sortedness assertion in `scripts/` is 18c claim 1 in
   `scripts/check-file-size.test.sh:1280-1281` — "the ledger's recorded figures
   run largest-first" — and it reads `real_baseline`, bound at `:1171` to
   `scripts/file-size-baseline.txt`, **the production book only**. The test
   ledger's path is spelled once at `:1174` and no sortedness assertion reads
   it, so an out-of-order **test** ledger is invisible to both instruments.
2. **The predicate compares figures NUMERICALLY — its missing `+0` does not
   change that, and the live defect is not the comparator at all.** The
   assertion's awk runs `-F'\t'` with **no `+0`**, yet `$1 > prev` is a
   **numeric** comparison: under POSIX a field that looks like a number keeps
   numeric value, and GNU Awk 5.4.1 carries it as a `strnum`, so the missing
   coercion changes nothing here. Measured 2026-12-11 at `69d922ea`
   (`git diff --stat 69d922ea HEAD -- scripts/` prints nothing, so these are the
   committed scripts). The counterfactual, one pair three ways — `FIRES` means
   the `print` would have run: `printf '1086\tx\n909\ty\n'` through the same
   awk gives `verbatim=silent forced-string=FIRES forced-numeric=silent`, and
   `(( $1 + 0 ) == $1)` names the mechanism, printing `strnum` for both figures.
   The discriminator is the committed ledger: entries 8→9 of
   `scripts/file-size-baseline.txt` are `1086 src-tauri/src/agent/errors.rs`
   above `909 src-tauri/src/commands/tray.rs`, a genuine digit-count crossing
   that is numerically CORRECT, and 18c's awk verbatim prints **nothing**
   against that book while the forced-string form prints
   `entry 9: 909 > 1086`. Silence from the real predicate is the correct numeric
   answer and the wrong text one. The reading is **not** carried by the tree
   staying small — an earlier version of this item argued the divergence merely
   needs a figure of 10000+ against a 4-digit neighbour, which the instrument
   above already decides: measured here, `10000` above `9999` prints
   `verbatim=silent forced-string=FIRES forced-numeric=silent`, the same shape
   as the crossing at entries 8→9, and every figure in both books is digit-only
   today (20 production entries, 18 test entries, **none** non-digit-only), so
   `strnum` holds for the whole ledger and not merely for that pair. The live
   defect is that a contributor does not know where a row goes — the guard never
   checks ordering (item 1), and the one assertion that does checks the
   production book only. **The rule:** a `N` row goes where
   `LC_ALL=C sort -k1,1rn` would put it — after every row larger than it,
   before every row smaller. Measured
   2026-12-11 at `69d922ea`, the exact awk 18c runs against throwaway copies of
   the real ledger with `736 src-tauri/src/commands/tray.rs` spliced in three
   ways (each output below is the predicate's literal stdout):

   | placement | resulting sequence | predicate output |
   |---|---|---|
   | after the `708` row | `… 711, 708, **736**, 704` | `entry 20: 736 > 708` |
   | directly **above** the `737 src/components/settings/EmailSection.tsx` row | `… 743, **736**, 737, 735 …` | `entry 16: 737 > 736` |
   | directly **below** it (between `737` and `735`) | `… 743, 737, **736**, 735 …` | *(no output)* |

   Both failing rows are red for the ordering rule — the second fails because
   the ledger's own sequence is `743, 737, 735`, so a `736` cannot sit above
   the `737` row at all — and the only clean placement is the third.
3. **A duplicate row loosens the ratchet, and no instrument catches it.**
   `verdict_class` looks a measured path up by exact match and takes the
   **first** matching row (the pre-build keeps the first — `((already)) &&
   continue`, `:838` — and the lookup breaks on the first hit, `:869-872`),
   so a second, smaller row
   for a path already in the ledger silently drops that file's effective floor:
   a planted second `736` row above the existing `909` row for
   `commands/tray.rs` would drop the floor from 909 to 736 — with a green
   guard, weaker ratchet. Instrument:
   `grep -c $'\t<your/path>$' scripts/file-size-baseline.txt` must print `1`
   for every path you touch.
4. **`--update` is a full regeneration, not an in-place edit — do not run it as
   a reflex.** It rebuilds **both** ledgers from the freshly measured
   `measured.<cls>` files (`update_class_ledger`, `:640`; the write side at
   `:664`, the two calls at `:1196-1197`): it **drops** any row whose file fell
   below the class's seed, left the tree, or is exempt, and it **re-sorts
   unconditionally**, so a hand-splice repair shows up in the diff as pure
   ordering noise. Measured on an isolated copy of the tracked tree at
   `69d922ea` — a full `git init` copy, the grounding researcher's run;
   2026-12-11, and not re-run here, because re-running it is the one mutation
   this section exists to warn against — it exits 0 and rewrites both ledgers:
   production re-measures `config.rs` **1301→1281**, `MessageList.tsx`
   **771→756**, `tray.rs` **909→905**, and **drops `agent/provider_auth/refresh.rs`
   (866) and `App.tsx` (711) entirely**; the test ledger re-measures **five**
   figures — `sessions.test.ts` **5543→5537**, `SettingsPage.test.tsx`
   **2089→2030**, `ChatStream.test.tsx` **1760→1730**, `SidePane.test.tsx`
   **1051→1042**, `ChatStreamDirectoryCompletion.test.tsx` **1241→1225** — with
   `skills.test.ts` and `provider_oauth_flow.rs` moving position. (The run's
   summary counted that movement as a **sixth** test figure; its per-row list
   only substantiates the five re-measured figures named here, so the
   discrepancy is recorded, not papered over.) **The rule:
   add or move a row by hand**; let `--update` be a separate, deliberate commit
   if it is ever run. Two cautions that cost real time during planning:
   - **The root argument does not sandbox it.** `check-file-size.sh --update
     <root>` writes the ledgers **under `<root>`**, so copying only the script
     and passing the real repo as the root rewrites the real repo. To measure it
     safely, copy the **whole tracked tree** into a temp dir and `git init`
     there — the guard refuses a non-checkout root (the `git rev-parse`
     refusal at `:845-846`, with the production-root check at `:848-849`),
     so a bare file copy will not run at all.
   - **A copy plus `git init` is NOT enough — the files must be STAGED.** `git init`
     makes the copy a checkout, so the root check passes, but `walk_tracked_files`
     reads `git -C "$root" ls-files` (`:516`) and a fresh repo has **no tracked
     files**. Measured on a throwaway copy holding one 750-line `.rs`: unstaged,
     the guard exits **1** with `the walk is BLIND: 0 production file(s) walked`;
     after `git add -A`, `1 production file(s) walked`. So the failure is LOUD,
     not silent — the guard refuses rather than measuring nothing, which is the
     right shape for a ratchet — but the recipe without the staging step cannot
     produce a measurement at all. Stage the copied sources (`git add -A`) first.
     Note the floor is 250 walked files and is measured over BOTH classes, so a
     small copy clears it only by being large enough; the guard's own message says
     a walk that lost ONE class entirely is a known limit it does not catch.
   - **An interrupted `--update` leaves the two ledgers in different states** —
     the general hazard, not this row's history: item 5 attributes the
     out-of-order test row from the commits, and an interrupted run re-sorts
     unconditionally, so it could not have produced a single out-of-order row.
   One safety property does hold: `--update` refuses to regenerate from a tree
   it could not read (the unreadable-file walk refusal at `:923-962`, its
   `--update`-specific message "the baselines were NOT rewritten" at `:956`),
   because doing so would drop files from the ratchet. And this section
   **supersedes** the earlier "byte-for-byte no-op" claim in
   `docs/research/docs-hygiene-consolidation-seven-cards-re-measured-at-head.md`
   (`:429-433`, measured 2026-12-02 at `f343d98a`): the tree has moved since,
   and a reader who trusts the older doc will run `--update` reflexively and
   bury their one real change.
5. **A known-stale row sits in the test ledger today.** Entry 16
   (`1151 src-tauri/src/storage/batching/tests/mod.rs`) sits below entry 15
   (`1109 src-tauri/tests/provider_oauth_flow.rs`); 18c's predicate prints
   `entry 16: 1151 > 1109` against that book — that is the predicate's literal
   output, with no prefix — while printing nothing against the production
   ledger, and no assertion checks the test book. **`sort -k1,1rn -k2,2` is not
   the cause**: measured in isolation on 2026-12-11, feeding that set's five
   figures through the authoritative sort emits them correctly descending
   (`1152, 1151, 1109, 1072, 1051`). **The attribution is established, and it is
   `4cce1441`** (2026-12-08, *feat(scratchpad): the session survives a
   restart*). Measured 2026-12-11; both commits are `main`-reachable
   (`git merge-base --is-ancestor <sha> main` exits 0 for each). At `94af00d1`
   the row sits in order — `1109 …/provider_oauth_flow.rs`, then `1086
   …/db/tests/sessions.rs`, then `1079 …/batching/tests/mod.rs`, so the book is
   correctly descending. (Named by path, not by entry number: 18c's 1-indexed
   counter reads that book at `94af00d1` as `1124 fulcrum_seams.rs`, `1109
   provider_oauth_flow.rs`, `1086 db/tests/sessions.rs`, `1079
   batching/tests/mod.rs` — `1086` is entry **16**, not 15 — and an index shifts
   with every row added above it, while a path cannot.) At `4cce1441`
   the same row's figure is edited **in place**, `1079 → 1151`, and 1151
   outruns its neighbours, so it is carried above `1109` and the inversion is
   born. That reading survives a direct check, because an in-place figure edit
   is exactly the one change no instrument can see: the guard has no ordering
   variable at all (item 1) and no assertion checks the test book's order (item
   1), so raising a figure past its neighbour is green everywhere. This
   **replaces** the earlier "unattributed — not established from history"
   disclaimer, which was written before the history was read.
   **The MECHANISM and the ATTRIBUTION are still different claims, and neither
   stands in for the other.** The attribution above is measured from history;
   the mechanism below is measured from the reproduction, and an interrupted
   `--update` is **not** thereby exonerated as a shape that would produce the
   same swap — item 4's second caution records it as a real hazard. What the
   history does settle is which of the two this row is, and it is not that one:
   a bare interrupted run re-sorts unconditionally (item 4) and so could not
   leave a single row out of order.
   **Recorded as a known state; this section does not repair it.** There are two
   honest repairs, with different costs: a hand-move
   of the single row — carry the `1151 …/batching/tests/mod.rs` row up so the
   book reads `… 1152, 1151, 1109, 1072 …`, which is exactly where
   `LC_ALL=C sort -k1,1rn` puts it, the rule item 2 states — is the surgical
   repair;
   `--update` is the sledgehammer that happens to fix it. Both repairs are
   recorded here with the trade-off, so no one reads a bare `--update` as
   *the* fix: it does re-sort unconditionally, and its post-run test ledger
   passes the predicate with empty output (item 4's measurement — same
   isolated-copy provenance, not re-run here), at the cost of re-measuring
   every row in both books: the five test figures above and two dropped
   production rows.
   **The durable accepted-defect record for this row is
   `docs/features/repo-harness-known-gaps.md`,** which the branch that added
   this section created alongside it — its gap **#2**,
   *"`scripts/file-size-baseline-test.txt` has an out-of-order row"*, is this
   row, and its gap **#3** records the numeric-comparator refutation behind item
   2 above. If you are repairing this row, that is the file to read and the
   file to update: it carries the re-check command and the expected output while
   the defect is live. **The two files now agree on the attribution:** the
   sibling's gap #2 carries the same `4cce1441` and the same reading — an
   in-place figure edit that outran its neighbour — and no longer calls the row
   unattributed. That propagation landed in `7855c914` (2026-12-11), *docs
   (features): point the sibling audit at the right file, fix an inverted
   witness, propagate the ledger attribution*, two minutes after this section's
   own attribution was written, and where this file once said the sibling was
   behind it now says the opposite; a reader who trusts that older sentence will
   distrust the one file that is now right about this row. What the two still
   differ on is **wording only**, and the difference is the same one this item
   already draws: each demotes the interrupted-`--update` hypothesis to *a real
   hazard, but not what produced THIS row*, and the two agree on the mechanism
   (item 4) as well as on the attribution above. Neither file is the tie-breaker
   any more — there is nothing left to break.

   The line numbers in this section moved with `8f46231e` (#274), which rewrote
   both size scripts after this file was written; the durable rule is to re-anchor
   a citation on the code's own text, not the line.

## The in-repo worked example of a good split

`src-tauri/src/storage/db/` — one file into a directory, shipped as **PR #215**.
This snapshot was written at `6ca62433` and **it is that commit's snapshot** — it
reproduces exactly there under the ratchet's own classifier, and it must **not** be
attributed to `94af00d1`, which is the *split* commit whose figures differ by up to
261 lines (`mod.rs` is 479 there). Two of the nine have since moved underneath it:
re-measured at `11109433` (2026-12-03) **`mod.rs` is 730** — the ledger row agrees
(`grep -n 'storage/db/mod.rs' scripts/file-size-baseline.txt` → `19:730`), so that
lag is closed — and **`board.rs` is 231**, having drifted 226 → 231 in `2f69f4d2`.
The other seven (`stages.rs` 336, `rows.rs` 297, `tasks.rs` 221, `sessions.rs` 201,
`messages.rs` 155, `artifacts.rs` 117, `seams.rs` 92) are still exact. Both numbers
are named rather than silently rewritten, because a governance figure that changes
without a trace is the failure mode this file keeps documenting:

```
mod.rs 740   stages.rs 336   rows.rs 297   board.rs 226   tasks.rs 221
sessions.rs 201   messages.rs 155   artifacts.rs 117   seams.rs 92  …
```

`seams.rs` is the pattern the AGENTS.md rule points at: it holds the
`impl FulcrumPersistence for Db` **seam** body, so the trait wiring is readable
in one screen and the per-subject SQL lives in the sibling named after the
subject. Note what made this possible: **there were real subjects** (board,
tasks, stages, artifacts, messages…). Size was the occasion, not the reason.

**Why `seams.rs` reads 92 and not the 221 this file used to quote:** its second
seam, `impl TaskStore for Db` (ADR 0092, issue #180 D2), was **deleted** by
ADR 0102 / issue #183 F3 — the crate no longer knows Tasks exist. Its 110 code
lines did not vanish, they moved, and `seams.rs`'s own module header names all
five destinations: **the verbs' bodies** and **the DTO mapping** both went to
`agent/host_tools/exec/board.rs`, **the DTOs themselves** went to
`storage::db::rows` as `BoardRow` / `TaskDetail` / `MoveToolOutcome`, **the
error family** went to `super::HostToolError`, and **`desktop_row_to_crate_row`
was deleted outright rather than moved** — it existed to cross a type boundary
that no longer exists. Naming two of those five is how a file gets misdiagnosed
as having lost work.

Test children follow ADR 0113's mirror rule: one `tests/` child per production
child, `docs/decisions/0113-a-split-production-unit-gets-a-mirror-test-tree-one-tests-child-per-production-child.md`.
ADR 0112 owns the test-class gate boundary,
`docs/decisions/0112-the-size-ratchet-governs-test-sources-as-their-own-class-gated-at-the-same-1000-code-lines.md`.

## The gate moved to 800 — and what that cost

`AGENTS.md` states a **600–800 code line** bar. `HARD_GATE` was **1,000**, which
made the band a number nothing was gated on — the exact objection ADR 0112 raises
against report-only ("a number nobody is gated on is not acted on"). So
`HARD_GATE` is now **800**.

**The measured blast radius, which is why it was free:** **zero** un-ledgered
production files sit at or above 800. The tightening reddens nothing that exists;
it only stops what has not been written yet. `provider_auth/refresh.rs` at 866 is
the one real-tree file that now crosses the gate, and it is carried by its
**ledger entry** (grandfathered, may not grow), not by an exemption — which is
what distinguishes a ratchet from a hard limit.

**`TEST_HARD_GATE` stays 1,000, deliberately.** That number was chosen by the
dodge it closes, not by a size opinion: at 2,000, moving a 1,680-line inline
`#[cfg(test)]` region into `agent/session/tests/` would drop the file under one
gate and put the region under a gate it could never reach — a free pass on both
sides. The file that region lives in is **`agent/session/naming.rs`**, not
`agent/session/mod.rs`, which an earlier version of this sentence implied:
measured at `11109433` (2026-12-03) and again at `94af00d1`, `mod.rs` carries only
a **2-code-line** `mod tests;` shell — its `#[cfg(test)]` sits at line **3328 of
3329** at `11109433` (3242 of 3243 at `94af00d1`) — because its test children
were already split out per ADR 0113. Walking every `#[cfg(test)]` in the governed
pathspec, the **unique** inline region of 1,680 code lines is
`agent/session/naming.rs:560` (2,007 code lines total = 327 production + 1,680
inline, matching ADR 0112 `:36`); the next largest is `config.rs` at 1,024.
`scripts/check-file-size.sh:237-241` already names `naming.rs` and its 327
correctly. **The argument is sound and only the file name was wrong; why the
sentence named `mod.rs` is unresolved and no cause is invented for it.** At 1,000
relocation is a wash, so the only way down is to split by
subject. The two classes having **different** gates is now itself load-bearing,
and the harness's test-class fixtures are what pin it: they still plant 1,001-line
test files and assert the refusal names `gate 1000`.

**Three traps this move sprang, each fixed, all recorded here because they are
the kind that come back:**

1. **The exemptions got smaller, not just the numbers.** An exempt file's only
   ceiling *is* the gate — exemptions skip the ledger, not the gate. So an exempt
   file went from "may reach 1,000 unchecked" to "may reach 800". The harness case
   that planted 950 to prove "grows freely" was planting an illegal file; it is
   750 now, and its over-gate half is 801.
2. **Case 13 lost its teeth silently.** The inline-`#[cfg(test)]` fixture is the
   only case in either harness that tells the whole-file instrument apart from a
   cut-at-`#[cfg(test)]` one. It discriminates *only while the cut figure is at or
   below the gate and the whole-file figure is above it*. At 1,000 + 11 under an
   800 gate, a cut-at-`cfg` instrument reading 1,000 is **refused anyway** — so the
   case prints `ok` while the ratchet is dodgeable again. N is now pinned to the
   gate value (800 + 11 = 811) in **both** harnesses. **If `HARD_GATE` moves
   again, this fixture moves with it.**
3. **The generated ledger header lies until it is rewritten.** `--update` emits the
   gate into `file-size-baseline.txt`'s header but only rewrites the file when the
   *entries* change, so a gate-only change leaves a header naming the old gate.
   The tracked header now reads 800; a `--update` that changes only the header is
   a no-op on disk, so this is a manual step. A reader who came here because a
   generated file "lies" should also read
   `## The ledger is ordered — and only one harness ever sees it`: `--update`
   rewrites whole ledgers, not entries, and the ordering rules for editing a
   ledger by hand live there.

**Teeth were proven, not assumed** (AGENTS.md: a pin that passes on the broken
thing is worse than no pin). Re-measured 2026-12-03 at `11109433` in a throwaway
tree (`git archive HEAD`, `git init`, then `sed 's/^HARD_GATE=800 /HARD_GATE=1000 /'
scripts/check-file-size.sh` with `TEST_HARD_GATE=1000` left untouched), the revert
fails **exactly 7** assertions, not the 6 this file used to claim:

1. `a file over 800 code lines with no baseline entry exits 1` — the over-gate case;
2. `and the gate it crossed` — the gate-number hint;
3. `and the command to re-measure the file` — the re-measure hint;
4. `an inline #[cfg(test)] mod tests counts toward the file` — **case 13**, the
   discriminator described in trap 2 above, which is the assertion the old list
   omitted entirely;
5. `a production file with no inline #[cfg(test)] region is refused`;
6. `and its message is the original sentence, unchanged` — case 13d's half;
7. `an exempt file still cannot cross the hard 800 gate` — case 14's over-gate half.

**"Both exemption halves" was the other error in the old list**: with the gate back at
1,000, the exempt-file case's *other* assertions still pass — 750 is legal under either
gate, and "over 700 is not seeded" is a seed-threshold claim, not a gate claim — so
exactly **one** exemption assertion falls, not two. **With 800 in place the run is
green** (same throwaway tree, no `sed`: exit 0, `all checks passed`), so this clause,
unlike the count above it, is now true rather than merely intended.

## What reopens a declined file

**Four preconditions, each necessary, none sufficient** — every one of them gates
a *re-look*, none of them ever gates a split. `docs/decisions/0123-user-supplied-tool-code-is-declined-the-registered-tool-surface-is-mcp-and-data.md` *(the "What would reopen it" section)*
owns this shape, and it is the shape this section copies.

State the premise precisely, because a reader who checks it will otherwise
conclude it is wrong. The keyword grep is **not** empty: scoped to `docs/decisions/`,
`grep -rn -iE 'revisit|re-?open|exit condition|review trigger' docs/decisions` returns
**54 hits across 36 files** (measured 2026-12-03 at `11109433`, before this pass's own
append to ADR 0113), almost all unrelated prose. **The scope is load-bearing**: the
whole-tree form of the same grep over tracked files returned **342 hits across 135
files** at the same commit, and that figure moves with any prose edit anywhere in the
repo — which is exactly why an unstated scope makes a number like this unfalsifiable
and why only the `docs/decisions/` pair is stamped here. The narrow claim is the true one —
the *heading* `## What would reopen` occurs **exactly once** repo-wide, at
ADR 0123 (`git grep -n '^## What would reopen'` → `0123:89`; re-verified 2026-12-03) —
this section is the repo's second reopen heading and the first in a
size-governance doc.

**The claim that reopen language appears zero times in the size-governance set is
retired, not repaired** (2026-12-03). It used to read "the same grep exits **1**,
measured before this section was added", over the set
(`docs/agents/file-size.md`, `census.md`, `test-counts-and-splits.md`,
`repo-gotchas.md`, `AGENTS.md`, `scripts/check-file-size.sh` and both ledgers). Three
spellings of it were run at `11109433`, and every exit code below is one that was
observed, not inferred:

- **as printed, with no path operand** — exits **0**. Without paths the grep recurses
  `.git/`, `node_modules/` and `target/`, so it is a property of whatever happens to be
  on disk; no hit count is recorded for this spelling because none is reproducible.
- **with the prose list spliced in as bare names** — exits **2**, because three of the
  named paths (`census.md`, `test-counts-and-splits.md`, `repo-gotchas.md`) do not
  resolve as bare names from the repo root.
- **with every path corrected** — exits **0**, with **11** hits: **9** in
  `docs/agents/file-size.md` itself, **1** at `docs/agents/repo-gotchas.md:32`, **1** in
  `docs/research/production-godfile-census-and-the-size-metric.md`.

So correcting the paths makes the claim worse, not true, and it has therefore been
withdrawn rather than fixed. Two traps in the prose are worth naming: `census.md` there
means the **research** census, while `docs/agents/census.md` is a different file that
contributes **0** hits — a reader who "fixes" the path to the `docs/agents/` sibling
counts 10, not 11. And the clause was honestly true on the day it was written: at
`6ca62433^`, the commit before the section that added it, the corrected-paths grep
exits **1** with **zero** hits — but only under the `docs/agents/census.md` reading;
reading it as the research census gives exit 0 with one hit at that commit too, from a
file name containing the token. It is recorded here as dated history with its base, not
as a present-tense guarantee. What size governance has instead runs the other way:
a ledger entry is *"grandfathered, may not grow"* (`## The gate moved to 800 —
and what that cost`) and is never revisited. The repo already knows the section
shape it wants — `## What refutes this` occurs four times (once in each of
`0079`, `0080`, `0081` and `0082`) — it had simply never applied it to a decline.

1. **The trigger is the diff you already get, and the obligation is a review convention,
   not a check.** If `bash scripts/check-file-size.sh --update` shows
   a declined file's ledger number **rising** in a PR, that PR's body owes one
   line: name the decline entry, and say whether its recorded blocker still
   exists **at this HEAD** — measured, not re-quoted. ADR 0112 already stakes the
   mechanism on exactly this visibility: the relocated region "appears in the
   walk, in the ledger and in the `--update` diff, so the move is a decision a
   reviewer sees" (`docs/decisions/0112-the-size-ratchet-governs-test-sources-as-their-own-class-gated-at-the-same-1000-code-lines.md` — the "And the honest boundary of that claim, measured" paragraph),
   and adding one code line to a baselined file "requires a `--update` diff a
   reviewer sees" (`0112-the-size-ratchet-governs-test-sources-as-their-own-class-gated-at-the-same-1000-code-lines.md` — its **Consequences** section) — of the test class there; the production ledger's
   may-not-grow-by-one rule is the same instrument). Say the limit in the same
   breath: **no CI in this repo reads a PR body**, so this precondition is a
   human promise and nothing more. A diff is a place to stand, not a detector —
   this file is the proof. `git show bd3650dc -- scripts/file-size-baseline.txt`
   contains `+721⇥src-tauri/src/commands/tasks.rs`, a first ledger entry, and
   nobody acted on it. (Read that precisely, because the easy wrong lesson is "the tool did it behind my back":
   the ledger is written **only** under `--update` (`scripts/check-file-size.sh:695-714`) and a plain check
   leaves it byte-identical, so that `+721` line is a deliberate run's output that was committed unread — the
   visibility was there, the decision was not.) So the asymmetry to design around is real: a **rise** past
   an existing entry reddens CI and does bite; a **first** entry is only a diff
   line, and `bd3650dc` shows one being seen and going unactioned.

2. **A decline entry states its blocker in the unit it claims, and cites a symbol
   before a line number.** These are the two failures this repo has actually
   shipped, not hypothetical ones. `requestIdRef` was named as a decline reason
   and never existed as a symbol (ADR 0114, corrected in
   `docs/features/godfile-decomposition-closeout.md`'s
   `## Corrections made to this record's own numbers`); and `grep -c
   "pub(crate)"` on the **unsplit** file was used to refute a widenings
   **estimate** for a split that was never attempted — existing declarations and
   required widenings are different units, so the estimate stands as *unverified,
   not refuted* (ADR 0114's own amendment and the same Corrections section).
   Cite the symbol, grep the symbol, do not pin the line.

3. **Crossing the gate forces the decision; size alone never forces a split.** At
   800 code lines you split by subject or you ledger it with a justification in
   the PR body. Whether splitting is *worth* it stays a judgment on defects,
   churn and shape, and this repo's own data says size is not a defect predictor
   — see `## The defect data — do not re-litigate it`, whose figures are not
   restated here on purpose.

4. **A re-look re-measures, in the instrument the claim uses.** `wc -l` runs far
   larger than the ratchet's classifier: on `commands/tasks.rs` it is **1,973 raw
   against 721 code lines** — code is **37 %** of raw here, below the ~62–71 %
   band this file records in
   `## Two instruments, and they are not interchangeable`. **Stamped 2026-12-03:
   that triple is `6ca62433`'s** (721 code, ledger `18:721` — both reproduce there
   exactly). Re-read at `11109433` with the same two commands the file names —
   `grep -vcE '^[[:space:]]*(//|\*|/\*|$)' src-tauri/src/commands/tasks.rs` →
   **735** code, `wc -l < src-tauri/src/commands/tasks.rs` → **2048** raw, so code
   is **35.9 %** of raw — and its ledger row is now **`18:735`**
   (`grep -n 'commands/tasks.rs' scripts/file-size-baseline.txt`), the row number
   having moved only because rows were inserted above it. The point of the example
   is the instrument, not the number, and the number is now dated. A decline argued from
   a raw number ("the biggest raw number in the tree") is a claim made in an
   instrument the gate does not use, and it is refuted by switching instruments,
   which is not a finding about the file.

**The ceiling, which survives all four:** none of this makes the *benefit*
question mechanical, and **no trigger ever obliges a split**. "Under the bar and
not worth it" is a legitimate terminal state — that is what the tripwire's design
is for, and a rule that made every decline expiring would just be a split quota.
The instrument that would look stronger was considered and **rejected**: a guard
that greps each recorded blocker and fails when it has moved is the shape that
just failed at `commands/tasks/tests/stages.rs`'s
`the_relocation_does_not_call_move_task` — a source-text assertion over a region
that has moved goes **green**, silently (`docs/research/commands-tasks-rs-the-split-declined-on-a-dead-banner-arm-and-zero-headroom.md`,
Gaps item 1, which asks for a mutation proof rather than a re-point; that report
files the three defects as backlog cards but records no card ids, so it is cited
by section). A blocker-guard would go green for the same reason its sibling did.

The two worked examples, one per outcome:

- `commands/tasks.rs` — declined, and **re-founded**: the recorded blocker turned
  out to be a dead `.or_else` arm, so the decline was right and its stated reason
  was not (`docs/features/godfile-decomposition-closeout.md`; evidence
  `docs/research/commands-tasks-rs-the-split-declined-on-a-dead-banner-arm-and-zero-headroom.md`).
- `agent/errors.rs` — declined, and **its question reopened on a new argument**,
  which is the case this section exists to make room for: the re-look came from a
  per-family guarantee, not a line count, and it **reaffirmed the decline on
  corrected grounds** rather than overturning it — a re-look that ends "still no"
  is a re-look that worked
  (`docs/research/agent-errors-rs-per-family-guarantee-and-the-reopen-argument.md`).

**What this pass deliberately left stale.** Only the figures this card quoted were
corrected; the correction of the rest is a separate sweep, and a reader should not
mistake a partial fix for a finished one. Still wrong above, with the measured
value beside each as a head start:

**Stamped 2026-12-03: every figure in the three bullets below is `6ca62433`'s**, and
all of them reproduce exactly at that commit — the 698 files, the 375/323 split, all
eight band cells, and the 13/18 ledger counts. They are quoted as that commit's
measurement, not as this tree's, which is the same rule this section argues for.
Re-measured at `11109433` (2026-12-03) with the guard's **own** class rule — a file
is test only if its path matches `(^|/)tests/` (plural) or `\.test\.` — the tree is
**748 files = 407 production + 341 test**, and the bands read **≥600: 20/64**,
**≥700: 15/47**, **≥800: 9/41**, **≥1000: 8/18**; the ledger is **13** production /
**18** test, so that one pair has since become true again. Two measurement traps,
both measured: `src/test/` is **production** to the guard, so a `tests?/` regex
(with the `s` optional) misreads eight small `src/test/` files as test and reports
**399/349** instead; and `grep -c` prints `0` *and exits 1* on a no-match file, a
status the guard absorbs (`code_lines`) — a mirror that does not absorbs it loses one
production file and reports 406.

- `:34` — *"584 source files"*; measured **698** (375 production + 323 test).
- `:39-42` — the bands table; measured **≥600: 17 prod / 64 test**, **≥700:
  13 / 47**, **≥800: 9 / 40**, **≥1000: 8 / 18**.
- `:101` — *"10 production entries, 19 test entries"*; measured **13** production
  and **18** test ledger entries.

## Two questions this closes so they are not re-raised

Recorded 2026-12-03, each with the commit that closed it, so nobody spends a card on
either. Neither is a standing condition to watch; both are settled.

1. **The `--update` ledger-drift "human decision" no longer has a subject.** The
   question was whether a rise in a declined file's ledger number owed a reviewer's
   written decision. It does not, because the files it was about have left the ledger
   on their own: `commands/update.rs` is **633** code lines and `src/store/tasks.ts`
   is **654**, both **under** the 700 seed, and `git show 92822352 --
   scripts/file-size-baseline.txt` shows both rows being dropped in that commit's own
   diff (`-734  src-tauri/src/commands/update.rs`, `-710  src/store/tasks.ts`).
   Verified at `11109433`: neither path has a ledger row today
   (`grep -n 'commands/update.rs\|store/tasks.ts' scripts/file-size-baseline.txt`
   exits 1). **What would change this verdict:** either file crossing 700 code lines
   again, which would put it back in the ledger and revive the question with a real
   subject attached.
2. **The census correlation reproducibility question is closed: it reproduces.** The
   report that it did not compared the census's **absolute-churn** row (`0.820`)
   against a **commit-count** correlation (`0.486`) — different quantities, so the
   disagreement was the comparison, not the census. `0.486` is not absolute churn at
   all. Measured at the census's own base, `0.820` and `0.057` both reproduce to three
   decimal places; see
   `docs/research/docs-hygiene-consolidation-seven-cards-re-measured-at-head.md`,
   whose four-definition table is what `## The defect data — do not re-litigate it`
   now carries. **What would change this verdict:** a re-derivation that names those
   four definitions and lands elsewhere — which is why they are written out there
   rather than assumed.
