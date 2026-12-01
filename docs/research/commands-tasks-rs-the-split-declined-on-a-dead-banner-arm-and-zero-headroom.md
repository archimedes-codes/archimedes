---
status: current
last-verified: 2026-12-01
verified-by: local code research — 3 parallel researcher angles re-measuring the tree at HEAD `4fa1a9f3`,
  plus four claims re-verified by the parent session by hand (the `.or_else` delimiter arms read in full,
  the private-fn visibility rule proven with a `rustc` compile probe, the ledger/headroom figures recomputed
  with the ratchet's own classifier, the unbannered-region code-line count recomputed per range). No web
  sources. Every figure below is measured at this HEAD; where a prior record disagrees, both are printed.
  The two prior records this one audits (`docs/features/godfile-decomposition-closeout.md`,
  `docs/research/production-godfile-census-and-the-size-metric.md`) are known to carry stale numbers and
  say so in their own front-matter.
task: tsk_d78ced24-7733-46f2-8176-8ad535153833
re-verified: 2026-12-01, on arrival on the record branch — TWO data points touched, nothing else. The
  shape figures (**22** code lines / **47** top-level items → measured **48** and **52**; the largest item is
  `move_task_inner`, `:721`–`:800`, counted by the ratchet's own classifier over the declaration →
  closing-brace span with `awk 'NR>=721 && NR<=800' src-tauri/src/commands/tasks.rs | grep -vcE
  '^[[:space:]]*(//|\*|/\*|$)'`, and the declaration count with `grep -cE '^(pub(\(crate\))? )?(async
  )?(fn|struct|const|impl|enum|static|type|trait) ' src-tauri/src/commands/tasks.rs`), and §1's *"no reviewer
  ever saw a `+721` line"* — refuted, because `git show bd3650dc -- scripts/file-size-baseline.txt |
  grep '^+721'` prints the entry; the narrower claim is that the auto-seed cost no `--update` action and
  raised no red flag, and nobody acted on the committed line. The no-go verdict, the dead `.or_else` arm,
  the zero-widening finding and the §2 benefit axes are unchanged and still stand.
---

# `commands/tasks.rs` — is it worth splitting, and where is the boundary?

**The settled question:** *Is splitting `src-tauri/src/commands/tasks.rs` worth doing now — judged on the
benefit side — and if yes, where is the subject boundary?*

Card: `tsk_d78ced24-7733-46f2-8176-8ad535153833`, filed because the parent audit's Out-of-scope list named
this file on its **raw** size while it sat under the tripwire. Card id `tsk_d78ced24…`.

## Executive Summary

**No-go on splitting it now.** Judged on the benefit side this is the weakest split case in the repo: zero
recorded defects blame its length or any region of it, one `fix:` commit exists in its entire 13-commit
history, its **largest single top-level item is 48 code lines** (`move_task_inner`, `:721`–`:800`, counted
by the ratchet's own classifier over the declaration → closing-brace span), and every shipped Rust/TSX split
in this repo *added* code lines (+69, +82, +52, +71) while closing **zero** defect classes.

Three things underneath the card's premise are false, and one of them cuts against the no-go:

1. **The card's premise is wrong, and the file's real position is worse than the card says.** It is not
   540 code lines and it is not outside the ledger. It is **721 code lines** and it **is** in
   `scripts/file-size-baseline.txt:18` at exactly **721** — **zero headroom**. Its next code line reddens
   CI. 540 was true at PR #206's base `1355cd2a`; it has grown **+181 code lines (+33.5 %) in 12 days**.
2. **The blocker the decline explicitly rests on does not exist as recorded.** The `// ── A4` banner is the
   *fallback* arm of an `.or_else()` that is **unreachable** — at HEAD and at the census's own base. The
   decline is standing on dead code.
3. **The cost side is 0, not 14.** The recorded "14 `pub(crate)` widenings" is not reproducible under any
   shape a split could take. In the shape the repo already chose (`storage/db/`), a split needs **zero**
   widenings — proven with a compile probe, not argued.

The honest verdict is therefore *no-go, but not for the recorded reason*. And the same forensics turned up
a live defect that has nothing to do with any split (§ Findings 4): a source-text guard that can go
**silently green**, which is the exact failure mode PR #215 shipped a fix for.

---

## Findings

### 1. Size and ledger state — the card's premise is stale in the pessimistic direction

| Instrument | Value | Command / source |
|---|---|---|
| raw | **1,973** | `wc -l src-tauri/src/commands/tasks.rs` |
| whole-file code lines (the ratchet's classifier) | **721** | `grep -vcE '^[[:space:]]*(//\|\*\|/\*\|$)'` |
| production-only (the census's `cfg-cut`) | **719** | the tests are an external `mod tests;` (`repo:src-tauri/src/commands/tasks.rs:1972-1973`), so the cut drops exactly 2 lines |
| non-code share | **63.5 %** | 1,252 of 1,973 — the file is majority prose |
| ledger entry | `721	src-tauri/src/commands/tasks.rs` | `repo:scripts/file-size-baseline.txt:18` |
| headroom to the 800 gate | **0 growth, 79 to the gate** | `HARD_GATE=800` at `repo:scripts/check-file-size.sh:252` |

The ratchet's deliberate "count inline `#[cfg(test)]`" divergence **buys nothing on this file** — there is
no inline region, so whole-file and production-only differ by the two lines of the `#[cfg(test)] mod tests;`
declaration itself.

**Growth trajectory** (`git show <c>:…tasks.rs | grep -vcE …`, i.e. the ratchet classifier at each commit):

| Commit | Date | Code lines | What landed |
|---|---|---|---|
| `1355cd2a` | 2026-11-17 | **540** | PR #206's base — the figure every blocker was priced against |
| `12854f94` | 11-24 | 618 | the board's columns become a workflow graph |
| `5d3bba91` | 11-25 | 645 | the canvas is an editor |
| `adec7dbe` | 11-26 | 645 | the Client owns the 7 board verbs |
| `ec5f4f37` | 11-27 | 662 | `mark_done` is the node-completion signal |
| `bd3650dc` | 11-29 | **721** | the Archive column — and the commit that entered the ledger |
| `4fa1a9f3` | 11-30 | **721** | HEAD, unchanged since |

It entered the ledger **without an action**: the seed records files *above* 700 automatically, so `bd3650dc`
produced no `--update` diff and raised no red flag — but the `+721` entry for
`src-tauri/src/commands/tasks.rs` **is** in that commit's diff
(`git show bd3650dc -- scripts/file-size-baseline.txt | grep '^+721'`); it sat in a committed diff and nobody
acted on it. That is the seed's documented hole
(`repo:scripts/check-file-size.sh:262-265`: *"a file at or below 700 is not recorded, so it can grow
unwatched until it crosses the gate"*), not a mistake — and the distinction matters: what failed here was
the *action*, not the *visibility*.

**Comparing the four declined files** settles what "under the tripwire" means here:

| File | Measured | Ledger | State |
|---|---|---|---|
| `commands/tasks.rs` | 721 | 721 | **zero headroom and rising** |
| `agent/errors.rs` | 1086 | 1135 | ledgered, **falling** (the record still quotes 1135) |
| `storage/batching.rs` | 539 | — | below the seed, unledgered |
| `agent/session/mod.rs` | 1586 | 1586 | zero headroom, but a lock-topology decision, not a file move |

So of the declined set, this is the only file that is **ledgered, at zero headroom, and growing**. "Under
the tripwire" is false in the operative sense: the ratchet is already binding on it.

### 2. The benefit side is empty — every axis at or below baseline

| Axis | This file | Baseline, measured at this HEAD |
|---|---|---|
| Defects attributing to length | **0** in `docs/features/` + `docs/decisions/` (22 lines mention the file, none causally) | repo-wide 0/87 audit findings, 0/64 known-gaps — re-grepped, not inherited |
| Strict `fix:` commits | **1** in 13 commits → **1.39/kLOC** | rank 34 of 93 files ≥200 code lines; **57 of those 93 have zero** fixes; repo median density 0.00 |
| Median per-commit diff | 103 lines (n=13, max 548) | repo per-file-commit median 80 → **1.29×**, 13th of 44 files with ≥3 commits |
| Relative churn (commit share ÷ line share) | 10.9× | **top of its own 600–1000 band** (7 files, band median 2.9×) but rank **57 of 93** whole-history — dead middle |
| Largest single top-level item | **48 code lines** (`move_task_inner`, `:721`–`:800`) | **52** top-level declarations, **all ≤48** |
| Co-change with its own `tasks/tests/` | **13/13 = 100 %** | with `src/store/tasks.ts` only 5/13 = 38.5 % |
| Read cost | ~25.5k tokens (bytes/4, not a tokenizer count) | the census's "cannot be read whole" set starts at `sessions.test.ts` 5,543 code lines |

The last two rows are the shape argument. **The file is long because it holds 52 short things, not because
anything in it is long** — the largest item is 48 code lines (`move_task_inner`, `:721`–`:800`, the ratchet's
classifier over the declaration → closing-brace span), so `grep`-to-read works: every item is short
and named. And it changes with its own mirror test tree 100 % of the time, which is the cheap direction to
split in, not the expensive one.

**The return distribution of the nine decompositions this repo has shipped** (7 in PR #206, plus #135, #213,
#214, #215, plus one extraction inside a feature commit):

| What a split could buy | Delivered across nine splits |
|---|---|
| A file moved across a threshold | **1** — `storage/db.rs` leaving the ledger head, and it returned as `db/mod.rs` at 740 within nine days |
| A defect class closed | **0** |
| Code lines removed | **negative in 4 of 5** Rust/TSX cases: +69 (#206), +82 (db), +52 (TaskDetailDialog), +71 (StageEditor); ChatStream is the only net reduction and only because it split its test file too |
| Declared behaviour changes caused by the move | **2** (one each in TaskDetailDialog and StageEditor), both pinned, both incidental to a "move-only" refactor |
| Guards silently lost | **2 teeth + 1 arm half** (#215), neither caught by any gate — see Findings 4 |
| Recorded benefit | navigability / read cost / a naming argument, in every case, and explicitly unquantified: *"do not cite it as measured"* (`repo:docs/agents/file-size.md:62`) |

PR #206's two honest numbers reproduce exactly (`12 over 1,000 → 12`; `+69` total) — **but only on a
denominator the script no longer walks**: the 12 is 9 production files + 3 `foo/tests/` directories, and the
script's own header at that commit said *"the honest figure is 9 under THIS ratchet"*. Both are true of the
same tree. At HEAD the production class has **9 files over 800**, **13 over 700**, 375 files walked.

### 3. The cost side is 0, not 14 — compile-proven

The recorded blocker is *"`pub(crate)` widenings"*, entered as 14, "corrected" to 6, and then that
correction withdrawn as counting the wrong population. Re-derived item by item:

**The Rust rule that decides it, proven by a compile probe rather than argued:** a child module may read its
**parent's private** `fn` with **no widening**. A two-sibling probe using `use super::shared_flattener;` on
a plain `fn` in the parent compiled and ran (`rustc --edition 2021`, exit 0). `storage/db/` ships on exactly
this rule — `gate`, `SCHEMA`, `LAST_ACTIVITY` are private at `repo:src-tauri/src/storage/db/mod.rs:661`,
`:1507`, `:1510`, and its header states the rule: *"A sibling reads the parent's private `SCHEMA` / `gate` /
`LAST_ACTIVITY` by full path (a child module may, with no widening)."* In-repo proof that the descendant rule
is load-bearing here already: `repo:src-tauri/src/commands/tasks/tests/board.rs:368` is
`use crate::commands::tasks::patch_field;` on a **private** `fn` declared at `tasks.rs:236`.

Only **three** helpers are used by more than one subject block:

| Helper | Code call sites | Blocks that call it |
|---|---|---|
| `board_call` | **19** | board verbs, stages, workflow_runs, artifacts — 4 blocks |
| `db_call` | 6 | stages, guards, workflow_runs — 3 blocks |
| `wire_call` | 2 | board verbs, artifacts — 2 blocks |

Everything else is single-subject. There are **zero cross-block function calls** in production code and
**zero cross-subject shared types** (`MoveTaskOutcome` is used only inside the board-verb block).

| Shape | Required widenings |
|---|---|
| Parent keeps what every subject shares (`storage/db/`'s shape) | **0** |
| Helpers pushed into a `tasks/wire.rs` sibling | 5 |
| …plus the edit-wire family (`patch_field`/`patch_title`/`task_id_from`/`json_type_name`) separated from its callers | 9 (upper bound) |

**Never 14.** Not reproducible under any shape. The withdrawn "6" counted `pub(crate)` *declarations* the
unsplit file carries — which is **8** today, not 6. The parenthetical the records lean on (14 private
top-level `fn`s, "the population a split would widen from") is **15** today. Both recorded numbers are
stale; the census's own `534 code` and `board_call` at 14 sites and `grep -cE '^(async )?fn '` at 14 all
reproduce exactly at its base `4c06b1de` and all three have since moved.

**Filename collisions are the mandated outcome, not a blocker.** ADR 0113 *rules* that when a unit is split,
`foo/tests/` holds one child per production child **with the same name** — already shipped in
`commands/files/` (4 siblings, names mirrored) and `storage/db/` (19 siblings, 18 shared basenames). The
only real name conflict in `commands/tasks/` is `archive_cascade.rs`, already taken.

**Registration costs nothing mechanically.** `commands/mod.rs` is a flat `pub mod` list;
`tauri::generate_handler!` entries are parsed as `syn::Path` with only the last segment rewritten, so
`commands::tasks::stages::create_stage` resolves exactly as `commands::tasks::create_stage` does (read from
`tauri-macros-2.7.2`; **verified by reading, not compiled**). `scripts/check-commands.sh` is depth-agnostic —
its extractor takes `awk -F'::' '{print $NF}'`, and a simulated three-segment entry stays green. What does
move is prose and pins: **27** `commands::tasks::<fn>,` entries in `lib.rs` and **19** literal
`"commands::tasks::<name>"` strings in the test tree, all of which fail **loudly**.

### 4. The blocker the decline rests on is a dead code path — and the real hazard is unrecorded

`docs/features/godfile-decomposition-closeout.md` says the decline stands on *"an `include_str!` region
delimited by a banner the split would move, **which is the blocker that actually holds**"*, citing
`commands/tasks/tests/stages.rs:294`. Read the code at HEAD:

```rust
// repo:src-tauri/src/commands/tasks/tests/stages.rs:337-349
let source = include_str!("../../tasks.rs");
let body = {
    let start = source.find("pub async fn delete_stage(").expect("delete_stage is defined in this file");
    let rest = &source[start..];
    let end = rest
        .find("#[tauri::command]")
        .or_else(|| rest.find("// ── A4"))
        .expect("the command block is delimited");
    &rest[..end]
};
```

`delete_stage` is declared at `tasks.rs:1206`; the **next** `#[tauri::command]` is at `:1284`; the A4 banner
is at `:1844`. The primary arm wins by 560 lines, so **the `.or_else` arm never executes** — at HEAD and at
the census's own base. The cited site `stages.rs:294` is a comment line inside a *different* test. **The
banner is not the object of any pin.**

All three `include_str!("../../tasks.rs")` sites (`tests/workflows.rs:115`, `tests/stages.rs:337`,
`tests/stages.rs:658`) anchor on a `pub async fn <name>(` string and every one `.expect(...)`s on it, so a
move **panics loudly**. None can go vacuously green on absence. That is the same cost class `storage/db.rs`
paid — six one-line edits that "all fail loudly", which ADR 0113 priced and shipped.

**The hazard nobody recorded, and it is a live defect independent of any split.** Because the delimiter is
*the next* `#[tauri::command]`, the window this test scans currently spans `:1206 → :1284` and therefore
includes `delete_stage_inner` (`:1236`) whole. Two consequences:

- Move the Strict pair (`set_board_strict`/`get_board_strict`, which write the `spaces` table and so
  arguably belong to another subject) and the window **shrinks with no test reddening** — the guard silently
  scans less.
- Its arm `!body.contains("compact_linked_session")` (`repo:src-tauri/src/commands/tasks/tests/stages.rs:357`)
  goes **silently green** if `compact_linked_session` (`tasks.rs:806`) moves to a sibling while
  `delete_stage` stays: the forbidden string is no longer reachable text in the file the test reads, so the
  assertion can no longer fail **for the reason it exists**. A later contributor who "deduplicates" the
  relocation into `move_task` inside that sibling would not redden it.

This is precisely PR #215's shipped failure mode. Its commit body records two source-text guards lost by the
`db.rs` relocation where *"a green `cargo test --lib` did not reveal either one"* — one delimiter occurred
zero times so the slice graded 81 % of the wrong file, and one arm read a file that no longer held the DDL,
so *"Renaming `todos_json` → `checklist_json` inside `SCHEMA` passed the whole 740-test lib suite at HEAD."*
Both were found only by post-hoc mutation testing, and the *fix's* first attempt was itself structurally
unfailable. **A pin that passes on the broken thing is worse than no pin** — and `stages.rs:357` is that
shape, in this file's own test tree, today.

### 5. The real subject boundary — the banners hide 44 % of the file

| Block | Lines | Code lines | Commands | Subject | Banner |
|---|---|---|---|---|---|
| Header prose | 1–81 | 0 | — | dispatch taxonomy, the three flatteners, why this sits above `storage` | — |
| Imports + `mod archive_cascade;` | 82–96 | 12 | — | — | — |
| 13 private helpers | 152–500 | 119 | — | the shared machinery (3 flatteners + 2 boost helpers + the edit-wire family) | **NO** |
| **Board / Task verbs** | 501–898 | **187** | 8 | `get_board`, `create_task`, `get_task`, `edit_task`, `move_task`, `reorder_tasks`, `link_session`, `task_numbers` | **NO** |
| Configurable Stage | 899–1321 | 196 | 11 | the 11 stage/strict verbs | `:899` |
| Auto-chain guards | 1322–1403 | 23 | 2 | per-Space guards | `:1322` |
| `workflow_runs` + advice | 1404–1618 | 41 | 3 | the run record, `workflow_advance_advice` | `:1404` |
| Task artifacts | 1619–1843 | 70 | 2 | key grammar, byte cap, read/write | `:1619` |
| A4 — start a Task's Session | 1844–1971 | 63 | 1 | session launch + `task_sessions` write | `:1844` |

Three facts the banners conceal:

- **Lines 96–898 — 315 code lines, 44 % of the file — carry no banner at all.** All five banners describe
  only the later half. A reader navigating by banners sees five subjects and misses the two biggest (the
  prelude, and the board verbs). The largest unbannered region is 1.6× the largest bannered one.
- **Banner E's prose is stale against its own region**: it says *"Six verbs edit a Stage row"* and *"SEVEN of
  the eight"* where the region holds **eleven** commands — and `tests/stages.rs:401` carries the correct
  eleven. The file's **header** is stale too: it says `TWENTY-SIX commands` and the tree holds **27**
  (`workflow_advance_advice`, added by `ec5f4f37`). The header's own text is *"every prose total in a header
  rots, and this one had"* — and it has rotted again, one commit after being fixed for exactly that.
- **The A4 banner is a spec-milestone marker, not a subject.** It names `spec §3`, holds one command, and the
  `task_sessions` subject it touches is the same table `link_session` (in the board-verb block) writes. The
  two share a table, not a function.

**If it were ever split, the boundary is the two big subjects** — board/Task verbs (187) and the Stage verbs
(196) — with the parent keeping the 119-line helper prelude (which is what makes the widening cost zero).
The 23- and 41-line blocks are smaller than the file's own 81-line header comment and are not worth their
own mirror test children.

**One precedent problem no prior record names.** The repo's *production* precedent is "the parent becomes
`mod.rs`" (`commands/files/`, `agent/session/`, `attention/delivery/` — and `attention/delivery.rs` was
**deleted** to do it). Renaming `tasks.rs` → `tasks/mod.rs` breaks the three `include_str!("../../tasks.rs")`
sites plus six `include_str!("../…")` pins in `db/tests/` — loudly, at compile time. The shape this card
hypothesises (`tasks.rs` keeps its name + `tasks/<subject>.rs` siblings) has **no in-repo production
precedent**, though `tasks.rs` + `tasks/` already exists as a directory via `archive_cascade.rs`, and
`archive_cascade.rs` is itself the closest working example of a carve-out from this very file (`pub(super)`
children, `use archive_cascade::{…}` in the parent, doc-links back via `super::move_task`).

### 6. The exit condition the card's done-when asks for does not exist

The card asks whether "under the tripwire but high risk" is a reason to act. Searching for the rule that
would answer it:

```
grep -rn -iE 'revisit|re-?open|exit condition|review trigger|must be re-?visited' \
  docs/agents/file-size.md docs/agents/census.md docs/agents/test-counts-and-splits.md \
  docs/agents/repo-gotchas.md AGENTS.md scripts/check-file-size.sh scripts/file-size-baseline.txt
→ exit 1, zero matches
```

**Nothing.** And the repo demonstrably knows how to write one — ADR 0123 has a section headed
`## What would reopen it` with *"Four prerequisites, each necessary, none sufficient"*; ADRs 0082 and 0108
carry reopen conditionals. **No size-governance doc has one.** What exists instead is an off-ramp running
the other way: a ledger entry is *"grandfathered, may not grow"* — and never revisited. ADR 0112 concedes
its own number cannot close the last dodge and names the substitute: visibility to a human in the `--update`
diff.

So the answer to the card's open question is: **the tripwire's design does treat "under the bar" as a
legitimate reason not to act, and there is no mechanism that will ever ask again.** The only thing that has
ever forced a re-look at a declined file is a human re-grepping the prose — PR #213 and #214 did exactly
that and found **2 false and 1 half-false blocker out of ~7 (~29 % false-blocker rate)**. This card found
its own premise false the same way.

### 7. Verdict

**Do not split it.** The benefit case is measurably empty (0 defects, 1 fix, largest item 48 code lines
(`move_task_inner`, `:721`–`:800`), 1.29× median churn, top of its band but rank 57/93 overall), every
comparable split in this repo added lines and closed no defect class, and the file is 52 short named items
rather than one long undifferentiated mass.

Two caveats on that verdict, stated so it can be reversed honestly:

- **The decline in the record is not valid as written.** It rests on a dead `.or_else` arm and an
  unreproducible 14. The conclusion happens to survive — on the benefit evidence in §2, not on the recorded
  blockers. A future re-litigation should cite §2, not `docs/features/godfile-decomposition-closeout.md`.
- **Zero headroom makes this decision expire on its own.** The next feature wave that adds a code line
  forces a `--update` diff in a PR body, and that diff *is* the review trigger this repo otherwise lacks.
  If it crosses 800 it must be split or ledgered with justification. The two subjects are already identified
  (§5) and the cost is already known (0 widenings in the `db` shape).

---

## Evidence

Local-only research. Instrument for every code-line figure: `grep -vcE '^[[:space:]]*(//|\*|/\*|$)'` — the
ratchet's own classifier, named because `wc -l` runs 63.5 % larger on this file.

| Claim | Source | Credibility |
|---|---|---|
| 721 code lines, 1,973 raw, ledgered at 721 | `repo:scripts/file-size-baseline.txt:18`; classifier re-run | verified — the guard's own run agrees (`375 production file(s) walked`) |
| Growth 540 → 721 over 12 days | `git show <c>:…tasks.rs` at `1355cd2a`, `12854f94`, `5d3bba91`, `adec7dbe`, `ec5f4f37`, `bd3650dc`, HEAD | verified |
| `.or_else` arm unreachable | read `repo:src-tauri/src/commands/tasks/tests/stages.rs:337-349` against `tasks.rs:1206/1284/1844` | verified by reading, re-checked by the parent session |
| Sibling reads parent's private `fn`, 0 widenings | `rustc --edition 2021` probe (two children, `use super::shared_flattener;` on a private `fn`), exit 0 | **proven by compilation** |
| Same rule already shipping | `repo:src-tauri/src/storage/db/mod.rs:27-29` + private `gate`/`SCHEMA`/`LAST_ACTIVITY` at `:661/:1507/:1510`; `tests/board.rs:368` imports private `patch_field` | verified |
| 19 `board_call` code sites, 4 blocks; 3 multi-block helpers total | per-site grep with comment lines excluded | verified |
| 0 cross-block calls, 0 cross-subject types | walked every call site; `grep -nE '^(pub(\(crate\))?\s+)?(struct\|enum\|const\|static\|type\|trait\|impl) '` → 3 declarations | verified |
| 315 code lines unbannered (96–898) | `sed -n '96,898p' … \| grep -vcE …` | verified |
| 27 commands, header says 26 | `grep -c '#\[tauri::command\]'` = 27 vs `repo:src-tauri/src/commands/tasks.rs:3` | verified (note the header *spells* the grep, so an unbracketed grep prints 28) |
| 19 `lib.rs` string pins, 27 handler entries | `grep -rn '"commands::tasks::' tests/*.rs \| wc -l`; `lib.rs:547-646` | verified |
| Macro is path-depth-agnostic | `tauri-macros-2.7.2` `handler.rs:19,48-56`, `wrapper.rs:152-167` | **read, not compiled** |
| 9 splits, +69/+82/+52/+71, 0 defect classes closed | `docs/features/godfile-decomposition-closeout.md`; `docs/agents/file-size.md`; `git show --numstat` | verified against git where re-derivable |
| Two guards silently lost in #215 | `git show 94af00d1` / `0c930a51` commit body, quoted verbatim | verified (primary source: the commit message) |
| No exit condition anywhere | the grep above, exit 1 | verified absence over the searched set |
| 0 defects blame length | grep over `docs/features/` (34 files) + `docs/decisions/` (117 files), 7 causal needles | verified |

Prior records audited: `repo:docs/features/godfile-decomposition-closeout.md` (its `pub(crate)` = 6, private
`fn` = 14, `stages.rs:294`, `SpaceTabs.tsx` "already DONE by issue #135", and `errors.rs` 1135 are all stale
or false at HEAD — the first two are correct *at their own base*), and
`repo:docs/research/production-godfile-census-and-the-size-metric.md` (its `commands/tasks.rs` row reproduces
exactly at `4c06b1de`; its `534 code`, `board_call` 14 sites and 14 private `fn`s have all since moved).

## Unresolved Contradictions

1. **The census's two correlations do not reproduce.** `r=0.057` (size~relative churn) and `r=0.820`
   (size~absolute commits) were re-derived on the census's own 111-file set at its own base `4c06b1de` with
   its own instrument: **−0.087** and **0.486**. Its *per-file* row for this file reproduces exactly
   (1303 / 7 / 1 / 0.77 / 1.17), so the file-level instrument works and the aggregate correlations do not.
   The denominators are unrecoverable. **Do not cite either figure until someone can reproduce it.**
2. **"12 files over 1,000" vs "9".** Both are true of PR #206's tree under different denominators (9
   production + 3 `foo/tests/` dirs). Neither document says which the other is not.
3. **Fix density is 2.7× whichever instrument you pick.** On code lines the 600–1000 band is the *least*
   dense (0.63/kLOC) with a repo average of 2.76; on the census's raw-ish instrument it is the *worst* (2.61)
   against 1.98. The repo's headline claim — "size is not a defect predictor" — survives on both, but the
   band's direction inverts. `AGENTS.md` quotes only the second.
4. **`docs/agents/file-size.md` is stale throughout**: 10/19 ledger entries (actual 13/18), 584 source files
   (actual 698), `seams.rs` 221 (actual 92), bands `≥600: 14 / ≥700: 12` (actual 17 / 13). Four production
   and two test ledger rows now *overstate* their file — downward drift the ratchet ignores — and
   `commands/update.rs` (633) and `src/store/tasks.ts` (649) have fallen below the 700 seed with nobody
   having decided to drop them.
5. **`SpaceTabs.tsx` was never split.** The closeout says it *"was already DONE by issue #135"*; the
   referenced closeout does not mention it, and `git show dd7ed4fb --numstat` on the file is `2 2` (an import
   touch). A decomposition is claimed that never happened.

## Gaps / next step

**Nothing here is a reason to split `commands/tasks.rs`.** The next step is not a plan for this file — it is
three split-independent defects, filed as backlog cards from this report:

1. **`tests/stages.rs:357` can go silently green** — `!body.contains("compact_linked_session")` is satisfied
   by geography the moment that helper moves anywhere, and the test's window already depends on where an
   unrelated `#[tauri::command]` happens to sit. Same class as #215's two lost guards. Needs a mutation proof,
   not a re-point.
2. **Two durable records rest a decline on a dead code path** — `docs/features/godfile-decomposition-closeout.md`
   and the census both say the `// ── A4` banner is *"the blocker that actually holds"*, and it is the
   unreachable `.or_else` arm; both carry the 14/6 pair, now 8 and 15. A future reader will re-decline this
   file for a reason that does not exist.
3. **`commands/tasks.rs:3` says `TWENTY-SIX commands`; the tree holds 27** — the header documents the
   rot-itself problem in its own text and rotted one commit after being corrected for it.

Not measured, and worth knowing if this is ever revisited: the mirror test tree's split cost (`tasks/tests/`
is 2,810 code lines across 7 subject files, and ADR 0113's one-for-one rule prices each new production child
against a new test child); a real tokenizer count (25.5k is bytes/4); and the census's five proposed
filenames, which were never written down anywhere recoverable, so its "two filename collisions" claim can be
reconstructed but not checked against its own name list.
