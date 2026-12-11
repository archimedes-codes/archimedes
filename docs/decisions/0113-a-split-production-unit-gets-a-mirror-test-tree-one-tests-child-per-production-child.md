---
status: accepted
date: 2026-11-17
superseded-by:
---

# A split production unit gets a MIRROR test tree: one `tests/` child per production child, by subject

`AGENTS.md` already prescribes the *shape* — `mod tests;` plus a `tests/` directory, never a
`tests.rs` sibling (`find src-tauri/src -name 'tests.rs'` reports **0** sites) — and
`docs/agents/test-counts-and-splits.md` prescribes splitting that region **by subject**. Neither says
what the children are *named*. Splitting `src-tauri/src/storage/db.rs` made that gap consequential:
its test region is a single flat 6,128-code-line module with zero inner `mod` declarations, and **ten**
production subjects land beside it. (The plan approved nine; implementation added a tenth,
`db/migrations.rs` — see the Consequences, which record why that is a consequence of this rule rather
than drift from the plan.)

We decided the test tree **mirrors the source tree**: when a production unit is split into
`foo/mod.rs` + `foo/<subject>.rs`, its `foo/tests/` holds one child per production child with the
**same name**, `foo/tests/mod.rs` stays a shell of `mod` declarations, and `foo/tests/support.rs` is
the only non-mirror child — the home for fixtures several subjects share. Where production is **one**
file, the test children are named by subject and there is nothing to mirror file-for-file; that is
already the shape of `commands/tasks.rs` (one 540-code-line file) with
`commands/tasks/tests/{board,stages,artifacts,seed}.rs`.

## The parent is `mod.rs`, and this reverses a recorded recommendation

`docs/research/production-godfile-census-and-the-size-metric.md` recommended that `db.rs` **keep its
name as a plain file**, and probed the reason: `include_str!("../m.rs")` fails to compile once `m.rs`
becomes `m/mod.rs`. That recommendation is **reversed here for the production parent**, for a
convention reason the report did not weigh — the report's own claim that *"`foo/` directories that use
`mod.rs` are test-only"* is **false**: `src-tauri/src/commands/files/mod.rs` is 92 code lines of real
production, and **both** multi-file production units in this repo (`commands/files/`,
`agent/session/`) use `mod.rs` as the parent. There is no in-repo precedent for `foo.rs` with
production siblings.

The reversal is priced, not assumed. Six tests read a source file's text by path and all six fail
**loudly** — `error: couldn't read src/m/tests/../../m.rs: No such file or directory`, reproduced with
a throwaway crate — so none can go silently green:

| Site | Reads | Re-points to |
|---|---|---|
| `db/tests/mod.rs` (gate-count, DDL-FK, board-projection, backfill) | `include_str!("../../db.rs")` ×4 | `../mod.rs`, `../board.rs` |
| `commands/tasks/tests/stages.rs` | `include_str!("../../../storage/db.rs")` | `../stages.rs` |
| `commands/tasks/tests/artifacts.rs` | `format!("{manifest}/src/storage/db.rs")` | `seams.rs` |

⚠ The last one is the only pin that does **not** fail at compile time: it builds its path from
`CARGO_MANIFEST_DIR` as a **string**, so a stale path panics at *runtime*. And the gate-count pin
asserts `source.matches("gate(&mut conn, ").count() == 12` with all 12 gates inside `pub fn open` —
which is what forces `open` (and `SCHEMA`, and the migration free functions) to stay **whole** in
`db/mod.rs`. Those pins are a constraint on the split, not collateral damage from it.

> The **12** above is the count at the split, and it has since moved: the pin asserts **13** as of
> ADR 0118, which added the `sessions.parent_session_id` gate. That is the pin working — an additive
> column is supposed to add exactly one gate, and a NEW TABLE is supposed to add none (the two
> `assert_eq!(…, 0)` arms above). What constrains the split is the pin's *shape* — a whole-file count
> of the gates inside `open`, which only holds while `open` stays in `db/mod.rs` — never the number.

## Why the mirror costs almost nothing, measured

The predecessor report named the test module's `use super::*` glob as the dominant hidden cost of any
split. Probed against this repo's edition and toolchain, that cost **does not exist for a test child**:

- A test **grandchild** doing `use crate::db::*;` reads the ancestor's **private** `SCHEMA` const and
  private `gate` fn — compiles, and `cargo clippy --all-targets -- -D warnings` exits 0. So each new
  test child opens with one glob and gets everything today's `use super::*;` supplies; the ~24
  ancestor-private names the region references (`gate` ×93, `SCHEMA` ×18, the `*_row_from` mappers,
  the `*_COLUMNS` consts) cost nothing to re-home.
- A **sibling** production file may read the parent's private `const`/`fn` by full path.
- A sibling may **not** read a sibling's private item — `error[E0603]: function is private` — so the
  shared row mappers and stage helpers need `pub(super)`. **28** `pub(super)` tokens — declarations,
  not mentions: `rows` 18, `stages` 5, `migrations` 3, `seams` 1, `auto_guards` 1 — and it fails loudly.
  Count them with
  the comment-anchored filter `grep -rn 'pub(super)' src-tauri/src/storage/db/*.rs | grep -vc '://'`,
  never the raw grep: that prints **34** because six comment lines (one in `stages.rs`, five in
  `db/mod.rs`) discuss the token itself — the trap `docs/agents/census.md` exists to catch. Both
  34 and 28 are LINE counts, which is what `grep -rn` emits and what the filter subtracts, and today
  they coincide with the TOKEN count: `grep -ro 'pub(super)' src-tauri/src/storage/db/*.rs | wc -l`
  also prints **34**, because no line in the tree quotes the token more than once. That was not always
  so — an earlier revision of this paragraph recorded 33 tokens against 32 lines, the surplus being a
  `db/mod.rs` comment line that quoted it twice, and that line has since been rewritten. Do not treat
  the coincidence as a law: re-run `grep -ron 'pub(super)' src-tauri/src/storage/db/*.rs | awk -F:
  '{print $1":"$2}' | sort | uniq -c` and look for a count above 1 before you reason from one figure
  to the other. 28 is also the figure
  `db/mod.rs` carries in its own split block, so doc and code agree.
- Relocating a `#[cfg(test)] mod tests` out of a file creates **no** dead-code lint. A private item
  whose only reader is the test module fails `-D warnings` **identically inline and relocated**
  (dead-code analysis runs per compilation target, so a `cfg(test)` reader never counts in the
  non-test build). Relocation additionally *removes* clippy's `items after a test module` lint.

## Considered Options

- **Keep `db.rs` as a plain file with production siblings.** Rejected: unique in the tree, and the
  only reason on record for it was the `include_str!` cost, which is six one-line edits that all fail
  loudly.
- **Mirror by subject only, not by filename.** Rejected: it leaves a reader mapping
  `db/tests/board.rs` to a production file by reading both, which is the navigation cost the mirror
  exists to remove. `commands/files/` already proves the file-for-file form is free.
- **Split the test region without splitting production.** Rejected as a repeat of a recorded failure:
  **PR #168** moved `mod session_tests` into the correct directory shape and the flat module survived
  the move — `docs/agents/test-counts-and-splits.md` calls it *"a completed move, not a completed
  split."*

## Scope: what the rule does NOT demand

The mirror binds **a `tests/` directory that exists**, and it requires extraction only where a region
already crosses a trigger — ADR 0112's 1,000-code-line test gate, or `AGENTS.md`'s subject-count rule.
It does **not** demand that every production child in the tree get an extracted test child. That
narrowing is deliberate: `src-tauri/src/commands/` holds **14** production children and only **11** of
them carry an inline `mod tests` at all (`key_focus.rs` and `skills.rs` hold no test region;
`tasks.rs` has its tests **extracted** into `commands/tasks/tests/`). The other multi-child units are
thinner still — `agent/` 2 inline of 3 children, `agent/harness/` 1 of 2, `attention/delivery/` **0 of
2**, neither carrying a test region of any kind — and a rule read as mandating ~14 new test directories
is a rule that gets ignored rather than followed.

## Consequences

- **Adopting the rule creates named violations, and this branch has fixed one of the two.** Measured
  against every unit with more than one production child, `commands/files/` satisfied the mirror at
  the time this ADR was written (production children `completion`, `image`, `space_walk`, `token`;
  test children the same four, plus `support.rs`). Two units did not: `storage/db/tests/` and
  `agent/session/tests/`.
  **`storage/db/tests/` is now compliant** — child-for-child, measured at this branch: production
  children `artifacts`, `auto_guards`, `board`, `messages`, `migrations`, `parent_link`, `retention`,
  `rows`, `seams`, `sessions`, `spaces`, `stages`, `tasks`, `workflow_runs` beside test children of the
  same names, plus `open.rs` mirroring the `mod.rs` parent that keeps `Db::open`, `gate` and `SCHEMA`,
  plus `support.rs` as the **only** non-mirror child, plus a `tests/mod.rs` that is nothing but `mod`
  declarations. Re-run `ls src-tauri/src/storage/db/*.rs src-tauri/src/storage/db/tests/*.rs` and
  compare the two name-sets rather than trusting this list; it has grown since this ADR was written —
  `parent_link` and `retention` came with the transcript-bound work, and `auto_guards` with
  `workflow_runs` came when the workflow subject was split **by subject** rather than left as one
  `db/workflows.rs` sibling. That second split is this rule doing its job a second time: the workflow
  work had added one production file and one test file holding two subjects, and the mirror is what
  forced the pair apart into same-named children on both sides. `seams.rs` was the last gap of that
first split and it is **closed, not exempted**: it now has
  `db/tests/seams.rs` holding the unit-level seam tests — trait-bound instantiations of both
  `FulcrumPersistence` and `TaskStore` on `Db`, plus direct `desktop_row_to_crate_row` field-mapping
  assertions. It was never an instance of the "pure data table" permission below, and this ADR used to
  cite it as one: that citation is **withdrawn**. `db/seams.rs` is 221 code lines, 25 functions of
  which 23 are trait methods, and **zero** SQL — a delegation surface is the opposite of a data table,
  and its shape is exactly what a test child exists to pin.
  **`agent/session/tests/` remains a violation**: one flat `mod.rs`, 3,178 code lines, zero inner
  `mod` declarations, against production children `naming.rs`, `router.rs` and `naming/prompt.rs`. It
  has its own card and is not this branch's to close.
- **The split landed TEN production subjects, not the nine this ADR was written against, and the
  tenth is a consequence of this rule.** (TEN is what that split landed, not what the tree holds: the
  directory is at **fourteen** siblings now — re-run `ls src-tauri/src/storage/db/*.rs`, which counts
  `mod.rs` too, and compare against the bullet above. The argument below is about the tenth, and it is
  unaffected by what came after.) The plan held that the migration free functions had to stay
  in `db/mod.rs`; that constraint was **false** — all 12 `gate(&mut conn, ` calls are inside `pub fn
  open`, which is what the gate-count pin reads, so the free functions were never pinned to the parent
  and were free to move. Without a `db/migrations.rs` sibling the mirror has nowhere to put the
  migration tests, and they would land in the parent-mirroring child: `db/tests/open.rs`'s 735 code
  lines plus `db/tests/migrations.rs`'s 490 is **1,225** code lines (1,645 raw) — over the very gate
  this PR introduces. The
  mirror is what forced the tenth subject: a test child needs a
  same-named production child, so the subject that could not be named in the test tree had to be named
  in the production tree.
- **`storage/batching.rs` is NOT a mirror violation** and must not be cited as one. It is one
  production file with one `tests/mod.rs`, so the mirror is trivially satisfied; its 1,079 test code
  lines are a *subject-count* problem under the existing rule and, above ADR 0112's gate, a governed
  size. Both are real and neither is about mirroring.
- **The mirror binds the *naming*, not the count.** A production child may legitimately have no test
  child — the case this is written for is a **pure data table**, a child whose only content is a table
  of values no test can meaningfully assert over — and a test child may exist for a subject the parent
  holds inline, so `support.rs` and a subject that lives in `mod.rs` are both expected. **This
  permission has no instance in `storage/db/` and must not be cited for one.** It used to be cited for
  `seams.rs`; that citation was wrong (see the Consequences bullet above) and is withdrawn. A child
  that delegates, maps or transforms is not a data table, and before this bullet is used to excuse a
  missing test child, read the child: `db/seams.rs` is the worked example of one that looks small and
  is 23 trait methods deep.
- **A mirror child is a governed file** under ADR 0112's test class, so the split is self-defending:
  a `db/tests/<subject>.rs` creeping back toward 1,000 code lines reddens the ratchet.
- **`docs/agents/test-counts-and-splits.md`'s "the shape that works" paragraph should be read with
  this ADR**, which supplies the naming rule it omits.

## Amendment (2026-12-01) — the `commands/tasks.rs` figure in the scope section has moved

**AMENDED 2026-12-01 — one number in the scope section above is stale, and it is the number this repo's task
titles have been copying.** `:23` states that `commands/tasks.rs` is *“one 540-code-line file”*. Measured at
this HEAD with the instrument's own classifier —
`grep -vcE '^[[:space:]]*(//|\*|/\*|$)' src-tauri/src/commands/tasks.rs` — the file is **721 code lines**, and
`scripts/file-size-baseline.txt` ledgeres it at **721** (`grep -n 'commands/tasks.rs' scripts/file-size-baseline.txt`
→ `18:721`), i.e. **zero headroom** under ADR 0112's ratchet: it may not grow by one line without a visible
`--update` diff. Raw `wc -l` reports **1973**, which is not a code-line figure and must not be quoted as one —
the classifier is the instrument. **The `540` was not wrong, it was a date**: it reproduces exactly at
`94af00d1`, the commit that landed this ADR, and the census's own base — the tree **PR #202**'s squash
`b19dfe2e` carries for this file, re-measured with the same command — measures `534`, so the figure
was accurate on the day it was written and the file has since grown **181** code lines. What is stale is the
number, not the reasoning; a figure quoted here without its command is what goes silently false, which is why
this amendment prints the command above rather than only the result. The prose around the number is untouched
and still correct: `commands/tasks.rs` is **one** file with subject-named test children, and that is still the
shape the mirror rule describes.

**The mirror rule that section states is reaffirmed, against a claim that its outcome is a cost.** The census
records as a *cost* of splitting this file that *“two new filenames collide with existing test filenames”*.
**A name collision is what this rule mandates, not a price.** The rule is that `foo/tests/` holds one child per
production child **with the same name** — so a split of `commands/tasks.rs` into subject siblings is *supposed*
to produce `tests/board.rs`, `tests/stages.rs`, `tests/artifacts.rs` and the rest, matching names on both sides
of the mirror. That is the shipped shape of `commands/files/` (4 siblings, names mirrored) and `storage/db/`
(19 siblings, **18** shared basenames), and “collision” here is the sound of the rule being obeyed. Counting it
as a cost inverts the rule this ADR exists to state.

**The one genuine conflict in this directory is named, and it is not a mirror collision.**
`commands/tasks/archive_cascade.rs` already exists as a production sibling — the closest working carve-out from
this very file (`pub(super)` children, `use archive_cascade::{…}` in the parent, doc-links back via
`super::move_task`) — so the basename `archive_cascade` is **taken** and a new production child may not claim it.
That is a real naming constraint. The two census figures are not: neither is a blocker, and neither is a
widening.

**What this touches, and what it does not.** Touched: the size figure at `:23` and nothing else in this ADR's
reasoning. Untouched: the mirror ruling itself, its `status:`, its date, its numbering, the `mod.rs` parent
reversal and its pricing, the “mirror binds the *naming*, not the count” permission and its withdrawal for
`seams.rs`, and the ADR 0112 self-defending consequence. **No new decision is made here** — the size figure is
corrected and the naming rule is reaffirmed against a mischaracterisation of it. The companion correction to the
*decline* of this same file is **ADR 0114**'s amendment of the same date, which strikes the
`include_str!`/banner blocker that file named and lets the decline stand on the benefit evidence instead.

## Amendment (2026-12-03) — the *correction* of 2026-12-01 has itself gone stale

**AMENDED 2026-12-03.** `## Amendment (2026-12-01)` above is the passage that needs
correcting now, and that is the finding worth recording: the text written to fix a stale
figure has aged out in two days, while the figure it was fixing (`540` at `:23`) still
reproduces exactly at `94af00d1` and is therefore left alone. That amendment asserts four
things about `commands/tasks.rs` — **721** code lines, ledgered `18:721`, raw **1973**, and
**zero headroom**. All four reproduce exactly at `6ca62433`, the commit that wrote it, and
all four are stale at `11109433` (2026-12-03), where the same commands give:

```
grep -vcE '^[[:space:]]*(//|\*|/\*|$)' src-tauri/src/commands/tasks.rs   # → 735
grep -n 'commands/tasks.rs' scripts/file-size-baseline.txt                # → 18:735
wc -l < src-tauri/src/commands/tasks.rs                                   # → 2048
```

so the file is **735** code lines with **65 lines of headroom** to ADR 0112's 800 gate, and
raw `wc -l` reads **2048**. The `18` row number is unchanged in shape — rows were inserted
above it and its own figure moved from 721 to 735.

**This is the third figure in this file to age out** (`540` → `721` → `735`), and that is
the argument for the stamping rule, not an embarrassment to hide: an unstamped
present-tense measurement in a governance doc is false within days, which is why every
number above carries the commit it was measured at and the command that produces it.

**“Zero headroom” survives, in one reading only.** It is true as the **ratchet** statement
— a baselined file may not grow by even one code line without a `--update` diff a reviewer
sees, and at 721 or at 735 that binds identically. It is misleading next to the **gate**,
which sits 65 lines above the current figure at `11109433`. Read “no headroom” as “may not
grow”, never as “cannot”.

Nothing else changes: `:23`'s `540` stands (it reproduces at `94af00d1`), the 2026-12-01
amendment above stands as the dated record of what was measured at `6ca62433`, and the
mirror ruling, its `status:`, its date, its numbering, the `mod.rs` parent reversal and its
pricing, the “mirror binds the *naming*, not the count” permission and its withdrawal for
`seams.rs`, and the ADR 0112 self-defending consequence are untouched. **No new decision is
made here.**

> **Exempt from the 2026-12-10 archive condensation (ADR 0140).** This file is its own counter-example: the
> three coexisting figures for `src-tauri/src/commands/tasks.rs` (`540` → `721` → `735`) are the evidence for
> its stamping rule, and a one-statement fold would pin a single unstamped figure — the exact artefact
> `:239-242` names as false within days. Also ruled do-not-touch by
> `docs/research/docs-hygiene-consolidation-seven-cards-re-measured-at-head.md`.
