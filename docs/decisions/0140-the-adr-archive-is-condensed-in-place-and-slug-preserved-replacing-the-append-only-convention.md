---
status: accepted
date: 2026-12-11
superseded-by:
---

# The ADR archive is condensed in place — body plus amendment stack folded into one current statement — and every number and filename stays byte-identical, because the citation blast radius is silent and total

This ADR **supersedes a convention**, not a clause. The convention is the append-only rule whose canonical
sentence sits in `0093-the-per-session-todo-surface-is-renamed-to-checklist-and-the-tool-keeps-its-name.md`
(Consequences, line 118 as verified at this HEAD): *"`docs/decisions/` is **append-only — never edit a merged
decision's body**"*. The owner ruled on card #103 (2026-12-10) that `docs/decisions/` **is** being rewritten
so every surviving ADR reads as one current statement; that decision is settled and this file records it in
the open, in the place the rule lives. The ruling is also recorded in `AGENTS.md` under
*ADR archive: condense in place, slug-preserved* — deliberately in both places, because the rule lives
exclusively inside `docs/decisions/`: `AGENTS.md` and `CONTEXT.md` never stated it (measured: zero matches
for `append-only` in either), which is exactly why the override has to be recorded here *and* where a
reader looks. `AGENTS.md`'s "(ADR format)" pointer (line 205) is a dangling reference to a bundle that does
not exist (`find . -name "adr-format*"` returns nothing), so nothing outside the directory rests on the
convention either.

## 1. The convention being replaced, and where it actually lives

Measured at this HEAD, not copied from any draft:

- **24 files inside `docs/decisions/`** carry the literal token `append-only`
  (`grep -l 'append-only' docs/decisions/*.md | wc -l` → 24). The wider instrument
  `grep -lE 'append-only|never edit a merged' docs/decisions/*.md` also gives **24** — the difference set
  is empty, so 24 is the honest population and no figure like "34 files, 9 without the token" is defensible.
  Three figures circulate for this population — **24** measured here, **22** in `AGENTS.md`'s merged
  section, and `0125`'s **ten**-file enumeration (`0125-…`, "Ten files, one convention") — and they
  are different instruments over different populations. This ADR quotes the measured 24 with its command
  and does not average the three.
- **Outside the directory**, the token survives in research prose that already treats the convention as
  amendable rather than absolute: `docs/research/task-title-rule-is-enforced-on-one-door-only.md:293` and
  `docs/research/drop-seeded-discuss-stage.md:118` are the two durable statements this fold cites; the
  other research hits are this fold's own working documents. Do not state that gitignored
  `docs/roadmap/` files "do not ship" as a category — `.gitignore:36` does ignore the directory but **two
  of its files are tracked** (`compaction-recovery-hardening-follow-ups.md`,
  `frontend-component-extraction-follow-ups.md`); the true statement is that those two specific files are
  untracked, and the tracked two are not a carrier of this convention at all.

## 2. What the fold is

Every surviving ADR is rewritten as **one current statement**: the body plus its full amendment stack
absorbed, so a reader no longer assembles the decision out of dated layers. Three things are invariant:

1. **Nothing is deleted.** No ADR file leaves the directory in this pass.
2. **Nothing is renumbered.** Every `NNNN` stays as issued.
3. **Nothing is renamed.** Every filename stays byte-identical.

## 3. Why slug-preservation is the shape

The citation blast radius, all re-measured at this HEAD:

- **3,988 lines outside `docs/decisions/`** cite an `ADR NNNN` (`git grep -lE "ADR [0-9]{4}" -- . | grep -v
  '^docs/decisions/' | xargs grep -chE "ADR [0-9]{4}" | paste -sd+ | bc`). The research report
  (`docs/research/adr-archive-condensation-what-binds-today.md`) measured **3,976** at `4d9191a7`; the +12
  is drift introduced by the two documents that card added. The researcher's `grep -rn` instrument gave
  **3,805**. Record all three; do not average them. The order of magnitude is the point, and the order of
  magnitude is identical in all three.
- **136 full-filename citations** outside the directory (`git grep -ohE
  'docs/decisions/[0-9]{4}[A-Za-z0-9._-]*\.md' -- . ':!docs/decisions/' | wc -l` → 136 occurrences over 77
  distinct filenames). The **93** carried by the research report and by `AGENTS.md`'s merged section does
  not reproduce and is treated as refuted.
- **16** `docs/decisions/NNNN-….md:LINE` anchors from outside the directory. These are the only citations
  any fold can break — line numbers move — and they are the ones to repair.

And the reason breakage would be silent: **no test, script or CI step reads the directory.** The one
`scripts/` hit is a prose string inside `check-commands.sh`'s allowlist reason column (line 76); the size
gate `scripts/check-file-size.sh` walks only `src-tauri/src src-tauri/tests src` over `*.rs|*.ts|*.tsx`, so
`.md` is out of scope on both axes; nothing under `.github/` names the path. An orphaned citation is
therefore silent forever.

Consequence: keeping every number and every filename byte-identical makes all **4,124** of those citations
(3,988 + 136) valid **by construction**. Earlier drafts carried 3,976 + 93 = 4,069; that figure used the
refuted 93 and the pre-drift 3,976 and is superseded by the arithmetic above.

## 4. The precedent, named honestly including the part that does not support it

ADR 0022's commit `056e9742` deleted 7 files from `docs/decisions/` and left the numbering gaps standing —
the archive still carries exactly nine: `0001`–`0005`, `0009`, `0012`, `0058`, `0059`. That is precedent
for retiring a **generation** of decisions wholesale. It is **not** precedent for folding a **body**, and
this ADR does not claim it is: **no commit in this repo's history has ever rewritten a surviving ADR
body.** The fold is a first, and it is being declared here rather than performed quietly.

Nor can it ride `0125`'s carve-out. `0125`'s 2026-12-03 amendment
(`0125`'s 2026-12-03 amendment, below its "Ten files, one convention" bullet) permits exactly one in-place edit — a pure path-token swap — and lists what it excludes:
*"It licenses **that substitution alone**. It does **not** license a changed figure, a changed count, a
changed percentage, a changed conclusion, a changed decision, a changed test name, a changed symbol, a
reworded clause, or a deleted sentence."* A fold does all of those. So the fold gets its own,
separately-named carve-out — this file — and the same `0125` bullet already forecloses appending it there: *"**This
amendment does not amend any of them and edits none of them.**"* The shape follows `0034`'s:
a numbered, exact list of what changes, then the exact-survival declaration in the 0034 idiom.

## 5. The five classes that must survive the fold

This is the fold's checklist and the Consequences of this ADR at once. Each class is named with the file
that carries it, and the load-bearing quote was re-verified in the file itself.

1. **Present-tense falsification claims.** ADR 0052 (*"That is false on Windows
   and Linux, and it has been false since this ADR was written."* — in the paragraph under
   *Completeness is asked of the RELEASE, never of the manifest this ADR's writer produced*). That is stronger than "later
   corrected" — it indicts the ADR's own verification at authoring time. ADR 0016 carries a near-twin, under its
   **Consequences** heading:
   *"… no longer holds, and has been false since `874a7b7` (2026-10-03)"*. A fold that softens these into
   historical notes launders a self-indictment into a non-event.
2. **`## Honest limits` enumerations whose count is the claim.** ADR 0082's `## Honest limits` section states
   *"six, stated as
   shipped"*; its three 2026-10-27 amendments (the sections headed *"The ledger arithmetic WAS reconciled by the
   operator: limit 4 is discharged, and the other five are not"*, *"Limit 1 is closed by #105; the accumulator moved
   seam, and the decision stands"* and *"Limit 2 is closed by #106: the summariser's own call is costed, and F2 and
   F3 are closed"*) closed limits 4, 1 and 2
   **and opened a seventh** ("treat this as limit 7"), so the heading's count is false at three separate
   points and the file says so three times. A fold keeping "six" is false; a fold keeping only the latest
   count destroys which-limit-was-which. The numbering has to survive with the corrections attached.
3. **Partially-superseded `## Considered Options` whose rejected bullet is a live input.** ADR 0092's
   `## Considered options`
   rejects the E.6 executor-trait inversion (*"Land the E.6 executor-trait inversion first"*); its 2026-11-25
   amendment — the section headed *Partially superseded by ADR 0102 — three rulings die, three survive verbatim*,
   whose ruling **(2)** is headed *"Superseded — the E.6 rejection in Considered options"* — says
   *"**Read
   the rejected-option bullet with that amendment attached rather than as a live refusal**"*. The rejection is an
   input to a re-opened decision, not a dead end; folding
   the bullet away as history would erase the refusal a live decision is priced against.
4. **Deletion-record comments in source.** ADR 0102, in the section headed *The deleted Task-subsystem addresses
   are **as-deleted**, and one of them was never a full path*: *"These addresses do not exist because
   this ADR deleted them, and that is the claim working, not rotting."* This class is touched without
   appearing to, because it lives in source comments that cite the ADR — a fold that changes what the ADR
   says can invalidate a source comment that was accurate when written.
5. **Withdrawn citations.** `0113` withdraws its own twice (*"that citation is
   **withdrawn**"*, and *"that citation was wrong … and is withdrawn"*); ADR 0092, under the section headed *The
   forward-looking citation the seams-module sentence granted is WITHDRAWN: the destination was real at `0.1.0` and
   is not the pin*, withdraws a
   forward-looking one (*"The forward-looking citation this sentence granted is withdrawn"*). Dropping the
   withdrawal **re-arms the misuse it was written to stop** — a withdrawn citation reads as live unless
   the withdrawal survives the fold.

## 6. The exemptions, named by number

- **`0113` is exempt from the fold.** Its dated-figure apparatus is the file's contribution — the stamps
  and the commands they print are the reason its figures are trustworthy — and it is separately ruled
  do-not-touch at
  `docs/research/docs-hygiene-consolidation-seven-cards-re-measured-at-head.md:475-479` (*"…is already
  properly handled by a dated amendment at `:178-190` that prints its own command — **do not touch it**"*).
  A file with a live sibling edit in flight is exempt for that reason too; do not fold it in this pass.
- **`superseded-by:` is prose, not a path.** ADR 0098's front-matter `superseded-by:` field carries a glued annotation —
  `superseded-by: 0107-….md (PARTIAL — …)` — and the parenthetical is load-bearing: it says the pointer is
  partial and the file's core decision STANDS. No generator may split that field at the parenthesis; the
  field is free text, and splitting it is a separate card's fix, not this fold's.

## 7. The path-spelling convention is unchanged and still belongs to `0125`

The fold introduces **no third spelling**. Path spelling for engine-side files remains `0125`'s: the two
permitted engine-side spellings are a crate-relative path (like `harness/loop.rs`) or an
engine-repo-prefixed path (like `fulcrum:src/harness/loop.rs`). And the defect class stays exactly as
`0125` defines it: *"A token spelled as a **desktop** path (`src-tauri/…`, `agent/…`, `crates/…`) whose
file is absent here is a **defect, with no exemption**"* (`0125-…:751-752`). Rewriting 130+ files is not a
licence to normalize, shorten or "fix" path tokens while a file is open; where a fold finds a bad spelling
it reproduces `0125`'s carve-out or leaves it and records it.

## Consequences

- ADR 0093's append-only Consequences clause is superseded **for the files this fold touches**, and only
  for the fold. The append-only habit still governs every other edit: outside this pass, the rule stands,
  `0125`'s carve-out is unchanged, and amendments remain the only sanctioned instrument for changing a
  merged body.
- The five classes in §5 are the fold's acceptance checklist. A folded file that drops a present-tense
  falsification claim, re-counts an `## Honest limits` heading, orphans a rejected bullet, desyncs a
  deletion-record comment in source, or loses a withdrawal is defective no matter how fluent the prose.
- The 16 line-number anchors outside the directory must be re-checked after the fold, because they are
  the only citations the fold can break and nothing in the tree will notice if it does.
- Numbers and filenames are byte-identical after the fold, which makes the 4,124 measured citations
  (§3) valid by construction and costs nothing to verify: the invariants are `git diff --stat` showing no
  added, deleted or renamed file under `docs/decisions/`.
