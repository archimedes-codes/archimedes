import type { StageDto, StageWithTasks } from "./tauri";
import { ARCHIVE_STAGE_SLUG } from "./archiveStage";
import type { TaskLaunchDestination } from "./taskPrompt";

/**
 * The ONE derivation of "where does a card in this column go next".
 *
 * ## Why this exists as a module and not as two components' local functions
 *
 * `TasksBoard.tsx` (`nextStepOf`, the card's launch pill) and `TaskDetailDialog.tsx`
 * (`edges`, the modal's buttons) each spelled this derivation themselves, and
 * `TasksBoard.tsx` said so in its own comment rather than hiding it: "Deliberately
 * the same derivation `TaskDetailDialog` runs, spelled twice rather than hoisted into
 * `lib/` … **If a third surface grows the same need, that helper is the extraction to
 * make.**"
 *
 * The auto-advance runtime (`store/workflowChain.ts`) is that third surface: a column
 * with `auto: true` moves its card to *the column this one points at*, which is the
 * same question the pill and the modal buttons already answer. So the extraction
 * happened, both components now import it, and their local copies are deleted. This
 * file is what pins the semantics; the two components' own suites are what prove the
 * extraction did not change what they render.
 *
 * ## The shape of the signature, and why the columns are an argument
 *
 * Both call sites already held the columns locally — the board reads
 * `useTasks((s) => s.boardsBySpace[spacePath])` and so does the modal — so the helper
 * takes them. That is also forced, not merely convenient: `src/lib/layerBoundary.test.ts`
 * forbids a module under `lib/` runtime-importing a module under `store/`, so a helper
 * that reached for the slice itself would be an inverted layer edge, and the "pure"
 * module would own store state. `readonly StageWithTasks[] | undefined` is exactly
 * what both already had in hand.
 *
 * ## The three answers `next_slugs` holds, and the collapse to avoid (ADR 0099)
 *
 *  - `["a", "b"]` — configured. The row's OWN order decides, and the FIRST entry is
 *    the primary (spec §7.1). Not re-sorted: the author of the row made that choice.
 *  - `null` — UNCONFIGURED, i.e. unconstrained. Falls back to the column at
 *    `sortOrder + 1`, which is what keeps a launch control alive on every board that
 *    predates the graph (the migration backfills, but a Space never read has no rows
 *    to backfill from).
 *  - `[]` — configured, and it **leads nowhere**. A person's decision, and it yields
 *    NOTHING.
 *
 * `null` and `[]` are therefore different facts, and the operator that keeps them
 * apart is `??` and not `||`: an empty array is truthy, so `nextSlugs ?? fallback`
 * leaves it alone while `nextSlugs || fallback` reads "stop here" as "no opinion" and
 * manufactures the edge that was deleted. On a launch pill that is a button that
 * should not exist; under the auto-advance runtime it is a card that moves on its own
 * with no path to the column it moved into. Pinned case-by-case in
 * `workflowGraph.test.ts`.
 *
 * ## The two functions, because the two surfaces disagree on an UNRESOLVABLE edge
 *
 * An edge naming a slug the columns do not hold (a column deleted in another window,
 * or a slice that has not refreshed) is not one answer:
 *
 *  - [`nextStepSlugs`] reports the slug. The detail modal KEEPS such an edge and
 *    labels it with the slug — "we could not name it" is a different claim from "it
 *    has no column" — and the click that follows lands on `store/taskLaunch`'s
 *    skipped-column NOTE, which is the surface that explains the stale read. Dropping
 *    the edge would delete a working button on a stale read and leave that note with
 *    no path to a user at all.
 *  - [`nextStepOf`] yields nothing. A pill has no note to fall back on, so it would be
 *    a control whose click moves nothing while the sentence explaining why sits on a
 *    different surface entirely.
 *
 * That disagreement is the two components' own, and it predates this file. Hoisting
 * the derivation is not the same as unifying the verdicts, so both are kept and each
 * is documented here rather than being silently merged into whichever is easier to
 * spell.
 */

/** Every column the graph says a card in `from` may move to, in the row's order.
 *
 *  Slugs and nothing else — resolution is the caller's business, and the two
 *  callers resolve differently (see the header). An empty array means the SAME thing
 *  here as on the wire: either this column is configured to lead nowhere, or it is
 *  unconfigured and there is no column at `sortOrder + 1`. Both are "no next step";
 *  what this function will NOT do is invent one.
 *
 *  `columns` is `undefined` for "the board was never loaded", which is not "no
 *  columns" and does not make the fallback safe — it yields nothing. */
export function nextStepSlugs(
  columns: readonly StageWithTasks[] | undefined,
  from: StageDto,
): string[] {
  // `??` and not `||` — see the header. `[]` is a value, not a gap.
  return (
    from.nextSlugs ??
    (columns ?? [])
      .filter((c) => c.stage.sortOrder === from.sortOrder + 1)
      .map((c) => c.stage.slug)
  );
}

/** Does arriving in this column start nothing? `true` for exactly one slug.
 *
 *  The ONE predicate behind the `launches: false` both hand-clicked doors carry —
 *  [`nextStepOf`]'s pill and `TaskDetailDialog`'s step buttons (which build their
 *  destinations from [`nextStepSlugs`] and so cannot reach `nextStepOf`'s answer). Two
 *  call sites spelling `slug === ARCHIVE_STAGE_SLUG` themselves is two chances to
 *  disagree about the same column, which is the shape this repo documents; one owner
 *  means the pill and the modal always agree.
 *
 *  Slug-keyed on purpose, and on the ONE slug ADR 0124 sanctions — see
 *  `src/lib/archiveStage.ts`. Labels are never consulted: `rename_stage` writes `label`
 *  alone, so a column a person calls "Archive" is user data like any other. */
export function destinationStartsNothing(slug: string): boolean {
  return slug === ARCHIVE_STAGE_SLUG;
}

/** The column at the head of [`nextStepSlugs`], as the destination a launch takes.
 *
 *  `undefined` is "no next step": no edge, an edge configured away by `[]`, or an
 *  edge whose row the loaded columns cannot resolve. Every field of the result comes
 *  from the SAME row, which is what ADR 0098 is for — the Skill the Session loads,
 *  the label the instruction sentence names, and the column's extra prompt cannot
 *  disagree about which column was meant.
 *
 *  `launches` is absent for every column the graph points at **except one**. It used
 *  to be absent outright, on the argument that it is `SAVE_ONLY`'s field and no column
 *  a board can lead you to is that button. That sentence is now false for exactly one
 *  destination, and the reason is arithmetic rather than intent: the Archive is seeded
 *  at `MAX(sort_order) + 1` (`storage/db/archive.rs`), which on the five-default board
 *  is `done`'s `sort_order + 1` — i.e. the Archive IS the `sortOrder + 1` fallback
 *  neighbour of the last seeded column, on every board whose `next_slugs` is NULL
 *  (which is every board the app itself writes: neither seed inserts that column and
 *  the `gate()` does no backfill). So the hand-clicked pill and the detail modal's step
 *  button both point at the Archive on an untouched board, and neither door has a Rust
 *  advice call in its path, so the Auto-chain's `startsNothing` never reaches them.
 *
 *  THE FIX IS ON THE LAUNCH, NOT ON THE GRAPH, and that choice is load-bearing. The
 *  fallback is not a bug: `NULL` means UNCONFIGURED, adjacency is what that means, and
 *  Rust's `edges.rs::forward_reachable` implements the same rule — both files say so
 *  and both warn that a divergent rule diverges "silently". Suppressing the Archive
 *  from the fallback in TypeScript would create exactly that divergence, and would show
 *  a control whose move Rust then refuses under `board_strict`. The hazard also
 *  predates the Archive: any column a person adds lands at `MAX + 1` and becomes
 *  `done`'s fallback neighbour by design. So the slug list stands and this one
 *  destination says what arriving there means: `launches: false`, the SAME field
 *  `SAVE_ONLY` carries and the Auto-chain's advice already sets — one mechanism, three
 *  users, all obeyed by the one arm in `store/taskLaunch`. A click then moves the card
 *  (which is what the Rust `move_task` Archive cascade hangs off: flag and close its
 *  linked Sessions) and starts nothing.
 *
 *  Keyed on the SLUG through `ARCHIVE_STAGE_SLUG`, never on the label — `rename_stage`
 *  writes `label` alone, so a column a person calls "Archive" is user data and still
 *  launches. ADR 0124 sanctions exactly one slug-keyed fixture on this side, and this
 *  is it. */
export function nextStepOf(
  columns: readonly StageWithTasks[] | undefined,
  from: StageDto,
): TaskLaunchDestination | undefined {
  const slug = nextStepSlugs(columns, from)[0];
  if (slug === undefined) return undefined;
  const stage = columns?.find((c) => c.stage.slug === slug)?.stage;
  return stage === undefined
    ? undefined
    : {
        slug: stage.slug,
        label: stage.label,
        onEnterSkill: stage.onEnterSkill,
        promptPrefix: stage.promptPrefix,
        // Spread rather than a plain `launches: false`, so the key stays ABSENT for
        // every other destination — the shape every existing caller has always had, and
        // what `workflowGraph.test.ts` pins with `"launches" in destination`.
        ...(destinationStartsNothing(stage.slug) ? { launches: false } : {}),
      };
}
