---
status: live
last-verified: 2026-12-01
verified-by: >-
  every number below re-measured on `main` at `22f61dd1` (the squash of PR #206, the tree
  this doc ships in) — code-line counts with the ratchet's own classifier, test counts with
  `cargo test --lib -- --list` and `npx vitest list`, and the deferred-set constraints re-checked
  against the source (the four `include_str!("../../db.rs")` sites, the vacuous `REFERENCES spaces`
  assertion, the 17 poison-recovery sites in `session/mod.rs`, `errors.rs`'s own header). The
  before/after pair was taken against `1355cd2a`, the commit PR #206 branched from. Nothing here is
  copied from the plan family this doc replaces, and the plan's own figures were measured at an
  older HEAD — where the two disagree, the numbers below are the current ones.
re-verified: >-
  2026-11-20 — only the `agent/errors.rs` bullet in "What was deliberately NOT split" was
  touched: its stated reason was false (ADR 0063 is not a one-file rule — see the 2026-11-20 amendment),
  it quoted a `//!` header sentence that has since been re-worded, and the one cost the shape does enable
  now has a closure at `src-tauri/tests/error_wire_gate.rs`. The 1135 code-line figure was re-measured with
  the ratchet's own classifier and still reproduces. No other number in this record was re-run that day.
  Re-verified again 2026-11-21, during PR #213: the `TaskDetailDialog.tsx` entry under "What was
  deliberately NOT split" was **refuted** and its split has since shipped, so that entry now records the
  refutation (ADR 0114), and a `## Corrections made to this record's own numbers` section records it with
  the four figures re-measured that day — `commands/tasks.rs` `pub(crate)` **6** not 14 (**and that
  correction was itself wrong: 6 counts the declarations the unsplit file already has, not the widenings a
  split would need — see the Corrections bullet, which withdraws it**), `db.rs` poison
  expects **52** not ~51, `batching.rs` non-code **61.6%** not 57%, `session/mod.rs` **17** `into_inner()`
  (the raw count; `docs/agents/census.md:25` counts **16** production recovery sites once the comment that
  quotes the pattern is filtered) and **1583** code lines from the ratchet's own run — **1563** was never
  the census's figure either, it is the `whole-file` column of `scripts/check-file-size.sh:49`'s header
  table, re-measured at that script's own base `1355cd2a`, while the census says **1,560** on its own
  `cfg-cut` instrument at its own base (the tree of **PR (#202)**'s squash, which is that rev's only `main`-reachable form). Nothing else in this record was re-run that day. Re-verified
  again 2026-12-01, on the split re-ask: only the `commands/tasks.rs` entry — **721** code lines at a **721**
  ledger line, zero headroom (from **540** at `1355cd2a`), `pub(crate)` **8**, private `fn` **15**, both
  blockers struck, so the decline rests on that entry's research doc §2 rather than on either one.
---

# godfile-decomposition — close-out record

Surviving home for what the `docs/roadmap/godfile-decomposition.md` plan recorded. That file is
deleted on ship and `docs/roadmap/` is gitignored, so this doc and the census beside it are the only
copies. Per `AGENTS.md`, this doc cites the **squash commit `22f61dd1` and PR #206**, not the
sixteen commits that preceded them — squash-merge orphans those hashes.

The task asked which files are genuinely too long. The full census, the churn/fix-density data, and
the literature are in **`docs/research/production-godfile-census-and-the-size-metric.md`** (card
artifact key `research`). This doc records only what shipped and what was deliberately left undone.

## The rule that came out of it

Two instruments, non-overlapping, and neither is a defect claim:

- **Subject count is the SPLIT trigger** — it decides where to cut and whether a split is done.
  Judgement, never automated.
- **Raw code-line size is a LOOK-AT tripwire** at 1,000 production code lines, enforced as a
  **ratchet** by `scripts/check-file-size.sh`: a file crossing 1,000 needs an entry in
  `scripts/file-size-baseline.txt`, and a baselined file may not grow by even one code line.
  `--update` regenerates the ledger so an intentional rise is a reviewable diff, never an edited
  threshold.

Both are stated in `AGENTS.md` (`## Conventions`) **with the "size is not a defect predictor" clause
and its figures** — fix density by size band is non-monotonic here (600–1000 worst at 2.61/kLOC,
1000+ at 1.79), size~relative-churn is r=0.057, and 0 of 64 known-gaps defects and 0 of 87 audit
findings attribute a defect to file length. Read without that clause the rule becomes "big files are
buggy", which is false and would send someone to split `errors.rs`.

**The instrument is code lines, and it counts inline `#[cfg(test)] mod tests`.** That is deliberate:
a cut-at-`#[cfg(test)]` instrument can be satisfied by moving code into the test module, which shrinks
the number and changes nothing real. `naming.rs` beating `db.rs` on this ruler is the tell that the
dodge-proof variant is the one running.

## What shipped (PR #206, `22f61dd1`)

Seven splits, every one at a seam the code had already drawn, plus the ratchet. Rust bodies travelled
verbatim; load-bearing comments travelled with the code they explain.

| Moved from | To | Code lines before → after |
|---|---|---|
| `agent/session/router.rs` | `agent/crashlog.rs` (the crash-log attribution matcher) | 1388 → 1343 / crashlog 599 → 646 |
| `agent/session/naming.rs` | `agent/session/naming/prompt.rs` (the titling primitives) | 2259 → 2002 / prompt **267** |
| `attention/delivery.rs` | `attention/delivery/{mod,bus,plugin}.rs` (the two cfg-gated transports) | 450 → 137 / 248 / 57 |
| `lib.rs` | `commands/key_focus.rs` (key-focus cluster + worker factory) | 533 → 467 / key_focus **73** |
| `AgentsDialog.tsx` | `components/agents/` (5 files) | 550 → **158** / siblings 417 |
| `TasksBoard.tsx` | `components/tasks/TaskColumn.tsx` | 398 → **279** / 124 |
| `SpacesList.tsx` | `components/spaces/` (4 files) | 622 → **381** / siblings 268 |

**No test of the split code moved, changed, or disappeared.** Compiler-derived counts on `main`:
`agent::session::router::tests` 22, `agent::crashlog::tests` 14, `agent::session::naming::tests` 77,
`attention::delivery*` 6, `lib.rs` `tests::` 16, `--lib` total 732. Vitest: `AgentsDialog` 37,
`TasksBoard` 42, `SpacesList` 76, `SpacesList.agents` 18. **Exactly one test file changed in the whole
merge** — `src/lib/slabFloatSeparation.test.ts`, whose column-count-pill entry had to be re-pointed at
`tasks/TaskColumn.tsx` in the same commit as the move, because the only `rounded-full` literal in
`TasksBoard.tsx` lived inside the component that moved.

Two honest numbers that are not wins. **Files over 1,000 code lines: 12 before, 12 after** — the two
Rust files that shed lines (`naming.rs`, `router.rs`) stayed above the bar, so the split count did not
move the tripwire count. And **total production code lines went 64,688 → 64,757 (+69)**: a move-only
refactor *adds* lines (module declarations, import headers, doc glue) and buys navigability, not
volume. Anyone citing this work as "we deleted N lines" is citing the wrong column.

The component splits are DOM-identical by measurement, not assertion: `SpacesList`'s commit records
that the pane's full `outerHTML` was hashed per sidebar state before and after and came out
byte-identical, which settles all three constraints at once (one `role="button"` per row,
`textContent` is the title alone, no added DOM level).

## What was deliberately NOT split

This is the half that stops the next audit from re-litigating it. Each entry is a decision with a
mechanical reason, not a deferral for lack of time.

- **`storage/db.rs` (2154 code lines, the largest file in the tree) — deferred to its own plan.** The
  census found the cleanest seam a file that size can present (one `impl Db`, seven contiguous subject
  blocks, zero cross-group method calls, zero test churn **if the file keeps its name**). Three costs
  make it its own project, not a task:
  1. **It must keep its name.** `git grep -n 'include_str!("\.\./\.\./db\.rs")'` → four sites in
     `storage/db/tests/mod.rs` (`:5012`, `:5041`, `:5746`, `:6200`) plus a path read in
     `commands/tasks/tests/artifacts.rs:427`. Renaming it to `db/mod.rs` breaks them with
     `couldn't read … No such file or directory`. The `foo.rs` + `foo/bar.rs` shape is what to use.
  2. **One lint goes vacuously green.** `no_board_table_has_a_foreign_key_to_spaces`
     (`db/tests/mod.rs:5041`) asserts `!source.contains("REFERENCES spaces")` over `include_str!` of
     `db.rs`, and that string is absent **today** — so the assertion already passes for a reason it
     cannot see. Move `SCHEMA` out and it reads a file with no DDL at all and stays green forever.
     Re-point it at the `SCHEMA` symbol, not at a path.
  3. **~51 poison sites** carry `expect("db mutex poisoned")`, and `AGENTS.md` requires a one-line
     rationale at every *new* panic-on-poison site.
  Also unmovable: `Db::open` is ~355 lines of sequential migration gates whose *ordering* is the
  design. A split buys navigability; `open` is the actual complexity.
- **`agent/session/mod.rs` (1583 code lines by the ratchet's classifier — `grep -vcE '^[[:space:]]*(//|\*|/\*|$)' src-tauri/src/agent/session/mod.rs`; the census's own `cfg-cut` instrument says 1,560 at its base, the tree of **PR (#202)**'s squash) — deferred, and it is a design change not a file move.** Its
  poisoned-mutex **recovery** semantics (`unwrap_or_else(|p| p.into_inner())`, **16** production sites in `mod.rs`
  alone — `docs/agents/census.md:25`, counted with its comment-anchored filter; the raw `grep -c "into_inner()"`
  prints 17 because a prose comment quotes the pattern) are correct *because* one lock guards a map of independent per-session rows. Partitioning
  that map across files forces a per-partition decision on the exact discriminator `AGENTS.md`'s
  poison rule turns on. It belongs with the `db.rs` plan, where the same question is already asked.
- **`src/store/sessions.ts` (1370) — blocked by arithmetic.** 431 hand-written
  `useSessions.setState({...})` object-literal key lists get TypeScript's excess-property check
  (TS2353), so a slice split fails `pnpm build` on ~102 of them. The cheap version nobody has pulled
  is extracting the pure selectors and the `SessionsState` interface, leaving the write-set alone.
- **`agent/errors.rs` (1135 code lines) — declined again, on coherence and measured payoff.** It is
  mechanically the cleanest split available, and the case that proves "long" and "bad" are different
  claims. The reason is **not** "ADR 0063 wants one file to own the IPC error English" — that reading is
  false, and the 2026-11-20 amendment says so: every sentence in 0063 that places a variant's English is
  per-variant or per-enum (`:39` "next to the variant", `:78`'s colon enumerating **one** variant's four
  edits), and the ADR states the opposite of a file rule twice (`:94` "chosen by the wire, not by the
  file"; `:105` "never the module it is declared in"). The `//!` header's own "out of it" clause, which
  read as a per-family prohibition, has been re-worded to what its reason clause supports — do not move
  an IPC family to a **non-IPC layer**. What the decline rests on is coherence (twelve families share
  `InvokeErrorExt`, and twelve files means twelve `impl From` blocks that can each diverge) plus a cost
  case that measured empty on all four axes: 0 of 87 audit findings and 0 of 61–76 known-gaps entries
  blame length; fix density 2.01/kLOC against a repo line-weighted 1.98; median diff 58.5 LOC against a
  repo median commit of 358; 18.5k tokens against the 40k/51k/72k/83k files the census names. See the
  amendment and `docs/research/agent-errors-rs-per-family-guarantee-and-the-reopen-argument.md`. The one
  real cost the shape does enable is a **gating** gap — `SettingsError` had 4 of 12 `kind` spellings
  asserted anywhere, `McpError` 2 of 4 and `AgentsError` 2 of 3 (a clear majority unpinned in each;
  `SpacesError` sat at exactly half), and no test enumerated the families at all. A split makes that
  strictly worse — twelve independent omissions, still no enumerator — and it is closed by
  `src-tauri/tests/error_wire_gate.rs`.
- **`commands/tasks.rs`** (**DO NOT SPLIT**, and re-measured 2026-12-01 the decline rests on the **benefit** side: **0** defects in `docs/features/` or `docs/decisions/` attribute to its length, **1** strict `fix:` commit in its **13**, all **52** of its top-level declarations fit under **48** code lines (`move_task_inner` is the largest, so `grep`-to-read works), and it co-changes with its own `commands/tasks/tests/` in **13 of 13** commits — the cheap direction to split in, not the expensive one. What a split would buy is the nine-split return distribution of `docs/research/commands-tasks-rs-the-split-declined-on-a-dead-banner-arm-and-zero-headroom.md` §2, whose figures this entry cites rather than re-measures, and which returns code lines *added* in 4 of 5 Rust/TSX cases —
  **both** of this entry's recorded blockers are **struck**, and are kept here as struck because the useful fact is that they were believed. The `include_str!` region is delimited by its PRIMARY `#[tauri::command]` arm, so the `// ── A4` banner is the unreachable `.or_else` fallback of `commands/tasks/tests/stages.rs`'s `the_relocation_does_not_call_move_task` (the `.or_else` sits at `:347`; from `delete_stage` at `:1206` the next `#[tauri::command]` is at `:1284` and the banner is at `:1844` — 560 lines behind a winner that never yields), so a moved banner moves nothing. And the widening count is **0**, not 14: a child module reads its parent's private `fn` with no widening (in-repo proof — `commands/tasks/tests/board.rs` imports the private `patch_field`), **5** only if the helpers are pushed down into a sibling, **9** as an upper bound, never 14. The cost that does hold is a different one and it is loud, not silent: none of the three `include_str!("../../tasks.rs")` sites can go vacuously green on a move, because each anchors on a `pub async fn <name>(` string and panics on absence — two with `.expect(…)`, `tests/workflows.rs` with `.unwrap_or_else(|| panic!(…))` — the same cost class `storage/db.rs` paid and ADR 0113 priced, caught at compile time rather than by a reviewer;
  its size position is not what this entry implied either: **721** code lines on the ratchet's own classifier, ledgered at **721** — **zero headroom**, up from the **540** every blocker here was priced against at PR #206's base `1355cd2a` (+33.5 % in 12 days) — and it entered the ledger with nobody acting on it, which is NOT because a tool did it silently: the script writes that ledger only under `--update` (`scripts/check-file-size.sh:1010-1020`) and a plain run leaves it byte-identical, so `bd3650dc` **is** the `--update` diff, and no gate reddened because at 721 against `HARD_GATE=800` the no-entry arm (`:708-716`) stays silent. The action was taken and the diff was committed; only the judgement was missing. "Under the tripwire" is therefore false in the operative sense: the ratchet already binds on this file, so further growth is a red gate, not a quiet drift;
  the answer for the day it crosses 800 — or a rise forces the question — is recorded here so that PR does not re-litigate it. The boundary is the file's two big subjects: board/Task verbs `:501`–`:898` (**187** code lines, 8 commands) and the Stage verbs `:899`–`:1321` (**196**, 11 commands), with the parent KEEPING the **119**-code-line helper prelude `:152`–`:500`, which is exactly what makes the widening cost 0; the 23- and 41-code-line guard and run blocks are the two smallest regions in the file and are not worth their own mirror test children (ADR 0113); and `archive_cascade.rs` is this file's own precedent for a carve-out (`pub(super)` children, `use archive_cascade::{…}` back in the parent.
  The one shape with **no** in-repo production precedent is the tempting lazy one — keep `tasks.rs` a file and add `tasks/<subject>.rs` siblings beside it — because the shipped precedent is that **the parent becomes `mod.rs`**, and that rename breaks the three `include_str!("../../tasks.rs")` sites loudly at compile time, which is the point. Evidence: the research doc above — §2 benefit, §3 cost, §4 the dead arm, §5 the boundary — and a future re-litigation must cite that file, not this record's superseded text),
  **`StageEditor.tsx`** (**SPLIT** — this entry used to read *"needs a 3-deep split to be honest — a
  redesign"*; the **depth** was right and the **redesign** was not. The census's other half — that
  extracting the single return into one `StageRow` *relocates* rather than solves the problem —
  also held, and it is the reason a second cut was needed: `StageDestinations` had to come out of the row
  as its own subject. What shipped is **three levels deep** (`StageEditor → StageRow →
  StageDestinations`) with **four subject components + one styles module**, not the census's predicted
  *"six row components"*: `src/components/stages/StageRow.tsx` (279 code lines),
  `stages/StageDestinations.tsx` (111), `stages/AddStageField.tsx` (49),
  `stages/StrictWorkflowToggle.tsx` (49), `stages/stageStyles.ts` (4) — the parent **504 → 83** code
  lines (718 → 187 raw) on the ratchet's classifier. The rename that made the row's natural name
  available touched the TS wire type only (`StageDto`); the Rust `pub struct StageRow` is deliberately
  unchanged. Test contract: `StageEditor.test.tsx`'s 43 pre-existing test bodies are unmodified and the
  file imports nothing new — 46 `it(` blocks now, the 3 additions being pins. One declared behaviour
  change: a half-typed label draft is now **discarded when its row unmounts** (previously it survived a
  filter-away and reappeared), and it is pinned by a test. Deciding record: **ADR 0115**
  (`docs/decisions/0115-the-stage-wire-type-is-renamed-to-stagedto-so-the-component-can-own-stagerow.md`);
  evidence: `docs/research/production-godfile-census-and-the-size-metric.md`. The entry is KEPT, not
  deleted — the useful fact is that PR #206's decline was right about the **depth** and wrong about the
  **redesign**: the honest shape was three levels of subject extraction, not a redesign.
  **Status note, added 2026-11-25:** this decomposition is the shape that shipped and stayed the shape
  until **ADR 0120** deleted the dialog. The three levels were re-homed, not reversed —
  `NodeSettingsBody` is `stages/StageRow.tsx` re-homed field for field and `NodeDestinations` is
  `stages/StageDestinations.tsx` re-homed, both now mounted by the **workflow settings panel** beside the
  **Workflows canvas** rather than by a dialog; `AddStageField`, `AutoChainGuards` and
  `StrictWorkflowToggle` moved from `components/stages/` to `components/workflows/`. The one declared
  behaviour change above — a half-typed draft discarded when its row unmounts — **survives with a new
  trigger**: the panel holds no panel-level draft record at all, and its equivalent of "the row went
  away" is a different node being selected, which unmounts the body that owned the draft. Read every
  `StageEditor` above as a dated name for a surface that no longer exists), **`TaskDetailDialog.tsx`**
  (**REFUTED, and since SPLIT** — this entry used to read *"the artifact reader's `requestIdRef` is a
  request-ordering guard; lifting it changes when the fetch fires"*, and every clause of that is false:
  no such symbol exists, it shared no state with the launch path, and the file has zero `useEffect`s, so
  nothing moved when the fetch fired. It shipped as `src/hooks/useArtifactReader.ts` +
  `src/components/tasks/TaskArtifactSection.tsx` — 500 → **385** code lines on the ratchet's classifier,
  `TaskDetailDialog.test.tsx` byte-identical. Deciding record: **ADR 0114**
  (`docs/decisions/0114-a-request-ordering-guard-lives-with-the-await-and-the-region-it-guards-is-one-child.md`);
  evidence: `docs/research/taskdetaildialog-artifact-guard-ownership.md`. The entry is KEPT, not deleted —
  the useful fact is that this decline reason was wrong), **`storage/batching.rs`** (57% of it is the
  prose arguing a lock ordering — the comment-only share, re-measured 57.3%; see below).
  `ChatStream.tsx` was already DONE by issue #135 — see
  `docs/features/chatstream-decomposition-closeout.md`, the precedent this work copied
  (`git show dd7ed4fb --numstat` prints `198  1041` for `ChatStream.tsx`, plus two new
  test children at 709 and 1,845 lines). **`SpaceTabs.tsx` was not, and an earlier
  version of this sentence claimed it was.** Measured in that same commit,
  `dd7ed4fb` prints `2  2` for `src/components/SpaceTabs.tsx` and `1  1` for its test —
  a two-line touch, not a split — and
  `docs/features/chatstream-decomposition-closeout.md` mentions `SpaceTabs` **zero
  times** (`grep -c SpaceTabs` → 0). `SpaceTabs.tsx` is **700 raw / 209 code lines** at
  `73b0bdd4` (680 raw / 189 code at `dd7ed4fb`), so there is **no governance
  consequence**: 209 is far under the 700 seed and the file was never a candidate. The
  claim is deleted so nobody re-claims it.
- **Exempt from the ratchet, by allowlist:** `archimedes-film/scene.ts` and `palettes/everforest.ts`
  only. The recorded reason for `scene.ts` matters — its inherited excuse ("it is a data table") is
  **false**, it is 729 lines of graphics engine; the true reason is that the only check that would
  report a broken split is a manual rendered-frame comparison against a reference image **that is not
  in the repo**, so no automated test guards it. `provider_auth/refresh.rs` (866) and
  `commands/update.rs` (734) stay **under** the ratchet on purpose: they are ordinary logic, and
  guarding them is the point.

## Corrections made to this record's own numbers

Recorded because each was a confident, well-formed wrong answer. Re-measured on this branch during
PR #213's review; the code-line figures come from `scripts/check-file-size.sh` (its own classifier, `TMPDIR`
on real disk), the rest from the `grep -c` printed beside each one.

- **`requestIdRef` never existed.** This record's declined-set entry for `TaskDetailDialog.tsx` named the
  artifact reader's guard `requestIdRef`. There is no such symbol anywhere in `src/` — the guard was
  `const requestKey = useRef<string | null>(null)` (`TaskDetailDialog.tsx:167` before the split — that
  name is the history of that file and is quoted here as it was; the guard itself now lives on as
  `requestEpochRef` at `src/hooks/useArtifactReader.ts` — path only, deliberately unnumbered: this
  branch keeps editing that file, and the line number this bullet carried (`:87`, correct when it was
  written during PR #213) was pushed to `:100` by a later commit that inserted a paragraph above it),
  touched at four sites, all inside `selectArtifact`. A decline reason that cites a symbol by name must
  be checked with a grep against the tree, never from prose — and the same rule covers the line number
  beside it: cite the symbol, grep for the symbol, do not pin the line.
- **The guard shared no state with the launch path, so the coupling this decline rested on did not
  exist.** The reader owned `selectedKey`/`selectedArtifact`/`artifactError`/`requestKey`; the launch
  owned `busy`/`error`/`note`; the intersection was empty, and the file had **0 `useEffect`s**, so the
  only thing that fired the read was the rail button's `onClick`. The decline had mistaken
  **"shares the pane"** for **"shares state"** — the rail and the pane did read the same selection, which
  is a reason to extract them as ONE child, not a reason to leave the file alone. The split shipped
  accordingly (ADR 0114, `docs/research/taskdetaildialog-artifact-guard-ownership.md`): 500 → **385**
  code lines (`grep -vcE '^[[:space:]]*(//|\*|/\*|$)' src/components/TaskDetailDialog.tsx`), with
  `TaskDetailDialog.test.tsx` byte-identical to the pre-split base and all 63 of its tests passing.
- **`commands/tasks.rs` is recorded here with 14 `pub(crate)` widenings; an earlier correction here said "measured 6"
  and was WRONG — the numbers are different units, so its "2.3× too high" claim stays withdrawn.** Neither was ever a
  widening count: `grep -c "pub(crate)" src-tauri/src/commands/tasks.rs` → 6 counted the declarations the **unsplit**
  file already carries, `grep -cE '^(async )?fn ' …` → 14 its private top-level `fn`s, and the 14 in the headline
  estimated the widenings a **proposed five-file split would require**. Re-measured 2026-12-01 those greps read **8**
  and **15**, and a split needs **0** widenings in the `storage/db/` shape (proof: the entry above). A `grep -c` answers
  the question its pattern asks, and a pattern over the wrong population prints a confident wrong answer. Neither
  blocker holds either: the `include_str!("../../tasks.rs")` region is delimited by its PRIMARY `#[tauri::command]` arm,
  so the `// ── A4` banner is the unreachable `.or_else` fallback in `commands/tasks/tests/stages.rs`'s
  `the_relocation_does_not_call_move_task` — cite the symbol, grep for it, do not pin the line, and this bullet's own
  `stages.rs:294` is stale (the `.or_else` is at `:347`). The decline therefore **stands** on neither blocker, but on §2
  of `docs/research/commands-tasks-rs-the-split-declined-on-a-dead-banner-arm-and-zero-headroom.md`.
- **Every other declined file's blocker held on re-measurement**, with two figures corrected in the
  process. `storage/batching.rs`: 539 code / 1403 raw → **61.6%** non-code, not the 57% this record
  quotes — and 57% was never the same quantity anyway, since comment-only lines alone are **57.3%**
  (`grep -cE '^[[:space:]]*(//|\*|/\*)'` → 804 of 1403); the prose blocker is stronger than recorded, not
  weaker. `storage/db.rs`: **52** poison expects, not ~51
  (`grep -c 'expect("db mutex poisoned")' src-tauri/src/storage/db.rs`). `agent/session/mod.rs`: **17**
  `into_inner()` (`grep -c "into_inner()" src-tauri/src/agent/session/mod.rs`) — which is that file's
  number, and is routinely conflated with `db.rs`'s 52. **Read it as the RAW count, not the production
  count:** `docs/agents/census.md:25` gives **16** production recovery sites for this file, counted with
  `grep -rn "unwrap_or_else(|p| p.into_inner())" src-tauri/src/agent/session/mod.rs | grep -vE ':\s*//' | wc -l`,
  and the extra line is `:853`, a prose comment quoting the pattern itself (`sed -n '853p' src-tauri/src/agent/session/mod.rs`).
  Its size is **1583** code lines per the ratchet's
  own run (`grep -vcE '^[[:space:]]*(//|\*|/\*|$)' src-tauri/src/agent/session/mod.rs`); the 1563 this record
  has been quoting since `5756b87c` is not the census's figure — it is the `whole-file` column of
  `scripts/check-file-size.sh:49`'s
  header table, measured at that table's own base `1355cd2a` — and the census's number is **1,560**, its own
  `cfg-cut` instrument at its own base (the tree of **PR (#202)**'s squash). Three instruments, three quantities; `bash scripts/check-file-size.sh --update` printed
  `baseline unchanged: 11 file(s) over 700 code lines`, so the ledger's `1583` line is this tree's
  measurement and **1583 is the figure to quote** — a hand-run classifier is not the ratchet's classifier
  and must not be quoted as a ratchet figure (the research report records the three-way
  and settles it the same way). The `session/mod.rs` decline holds.

## One durable lesson from review

The greptile review on PR #206 found a real defect in the guard itself, fixed in the same PR:
`code_lines` had `|| true` on its `grep`, which conflated exit 1 (*read the file, nothing matched* — a
legitimate zero) with exit 2 (*could not read the file* — not a measurement at all). An unreadable
file therefore measured 0, passed the gate, and `--update` then dropped it from the ledger silently.
**A metric that cannot open a file must refuse, not record zero** — the same principle as the guard's
blind-walk floor, one level down. Its sibling case in `check-file-size.sh --self-test` plants a file
the walk cannot read and requires a refusal in both modes.
