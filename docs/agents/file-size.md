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
disagree by a third or more:

```
src-tauri/src/agent/session/router.rs     raw 2384   code 1471   (62 %)
src-tauri/src/agent/session/naming.rs     raw 2836   code 2007   (71 %)
src/store/sessions.test.ts                raw 7451   code 5543   (74 %)
```

So **"800 lines" is ambiguous by ~350 lines.** Every threshold in this repo is
**code lines**. When a human states a size in raw LOC, convert before acting.

## The bands, measured at this commit

584 source files (`src`, `src-tauri/src`, `src-tauri/tests`; `.rs`, `.ts`,
`.tsx`), split by whether the path is a test source:

| code lines | production | test |
|---|---|---|
| ≥ 600 | 14 | 48 |
| ≥ 700 | 12 | 36 |
| ≥ 800 | 9 | 26 |
| ≥ 1000 | 8 | 19 |

In **raw** LOC the same tree reads ≥ 600: 117 files, ≥ 800: 75 files,
≥ 1000: 54 files. The production/test skew is the point: **the long tail is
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

This is why the split trigger is still a **subject boundary**, never a line
count, and why `errors.rs` (1,135 code lines whole-file, of which **497 are
production** and the rest its inline test module) was deliberately **not** split:
a coordinated move bought nothing measurable. Splitting for size alone, with no
subject to separate, trades a real cost for a hypothetical one.

## The ratchet, as it is wired today

`scripts/check-file-size.sh` walks **two classes**, each with its own gate, seed
threshold and ledger:

| Class | Hard gate | Seed threshold | Ledger |
|---|---|---|---|
| production | 800 | 700 | `scripts/file-size-baseline.txt` |
| test | 1,000 | 1,000 | `scripts/file-size-baseline-test.txt` |

Ledger contents at this commit: **10** production entries, **19** test entries. A
baselined file may not grow by even **one** code line — a rise is a `--update`
diff a reviewer sees, never a threshold someone edits. Run it and it prints one
positive line **per class**; check both.

Two deliberate asymmetries, both recorded in the script's own comments:

- The test class is seeded at **1,000, not 700**, so 19 test files are ledgered
  at once instead of 36. The test-class *gate* is what closes the relocation
  dodge — a file cannot shed lines into its own inline test module to shrink.
- Four production files sit in the 700–1,000 band (`provider_auth/refresh.rs`
  866, `commands/update.rs` 734, `scene.ts` 729, `palettes/everforest.ts` 707)
  and are **not exempt** — ordinary logic is what a ratchet is for. Under the
  800 gate, `refresh.rs` is the one of those four that crosses, and it stands on
  its ledger entry rather than an exemption.

## The in-repo worked example of a good split

`src-tauri/src/storage/db/` — one file into a directory, shipped as **PR #215**.
Re-measured at this HEAD with the ratchet's own classifier (these figures were
stale here — see `## What reopens a declined file` for why a stale figure in a
governance doc is the failure mode, not just a typo):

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
sides. At 1,000 relocation is a wash, so the only way down is to split by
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
   a no-op on disk, so this is a manual step.

**Teeth were proven, not assumed** (AGENTS.md: a pin that passes on the broken
thing is worse than no pin). With `HARD_GATE` reverted to 1,000, the harness
fails **6** assertions — the over-gate case, its gate-number and re-measure
hints, the no-inline-region message, and both exemption halves. With 800 in
place: all pass, and the real-tree run is green.

## What reopens a declined file

**Four preconditions, each necessary, none sufficient** — every one of them gates
a *re-look*, none of them ever gates a split. `docs/decisions/0123-user-supplied-tool-code-is-declined-the-registered-tool-surface-is-mcp-and-data.md:89`
owns this shape, and it is the shape this section copies.

State the premise precisely, because a reader who checks it will otherwise
conclude it is wrong. The keyword grep is **not** empty: over `docs/decisions/`
`grep -rn -iE 'revisit|re-?open|exit condition|review trigger'` returns **51 hits
across 35 files**, almost all unrelated prose. The narrow claim is the true one —
the *heading* `## What would reopen` occurs **exactly once** repo-wide, at
ADR 0123 — this section is the repo's second reopen heading and the first in a
size-governance doc — and reopen language appears **zero** times in the
size-governance set this file belongs to
(`docs/agents/file-size.md`, `census.md`, `test-counts-and-splits.md`,
`repo-gotchas.md`, `AGENTS.md`, `scripts/check-file-size.sh` and both ledgers:
the same grep exits **1**, measured before this section was added). What size governance has instead runs the other way:
a ledger entry is *"grandfathered, may not grow"* (`## The gate moved to 800 —
and what that cost`) and is never revisited. The repo already knows the section
shape it wants — `## What refutes this` occurs four times (`0079:72`, `0080:188`,
`0081:207`, `0082:166`) — it had simply never applied it to a decline.

1. **The trigger is the diff you already get, and the obligation is a review convention,
   not a check.** If `bash scripts/check-file-size.sh --update` shows
   a declined file's ledger number **rising** in a PR, that PR's body owes one
   line: name the decline entry, and say whether its recorded blocker still
   exists **at this HEAD** — measured, not re-quoted. ADR 0112 already stakes the
   mechanism on exactly this visibility: the relocated region "appears in the
   walk, in the ledger and in the `--update` diff, so the move is a decision a
   reviewer sees" (`docs/decisions/0112-the-size-ratchet-governs-test-sources-as-their-own-class-gated-at-the-same-1000-code-lines.md:56-57`),
   and adding one code line to a baselined file "requires a `--update` diff a
   reviewer sees" (`:83` — of the test class there; the production ledger's
   may-not-grow-by-one rule is the same instrument). Say the limit in the same
   breath: **no CI in this repo reads a PR body**, so this precondition is a
   human promise and nothing more. A diff is a place to stand, not a detector —
   this file is the proof. `git show bd3650dc -- scripts/file-size-baseline.txt`
   contains `+721⇥src-tauri/src/commands/tasks.rs`, a first ledger entry, and
   nobody acted on it. (Read that precisely, because the easy wrong lesson is "the tool did it behind my back":
   the ledger is written **only** under `--update` (`scripts/check-file-size.sh:1010-1020`) and a plain check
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
   `## Two instruments, and they are not interchangeable`. A decline argued from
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

- `:34` — *"584 source files"*; measured **698** (375 production + 323 test).
- `:39-42` — the bands table; measured **≥600: 17 prod / 64 test**, **≥700:
  13 / 47**, **≥800: 9 / 40**, **≥1000: 8 / 18**.
- `:101` — *"10 production entries, 19 test entries"*; measured **13** production
  and **18** test ledger entries.
