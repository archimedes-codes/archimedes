import { useMemo, useState } from "react";
import { ChevronsLeftRightIcon, PlusIcon } from "lucide-react";
import TaskCard, { type TaskCardProps } from "../TaskCard";
import { TaskCardContextMenu } from "./TaskCardContextMenu";
import { EmptyListLine } from "../EmptyListLine";
import { Button } from "../ui/button";
import { cn } from "../lib/utils";
import { useDragReorder } from "../../hooks/useDragReorder";
import {
  STAGE_COLUMN_ATTRIBUTE,
  type DragCardHandlers,
  type DropTargetHandlers,
} from "../../hooks/useDragCard";
import { ARCHIVE_STAGE_SLUG } from "../../lib/archiveStage";
import type { StageDto, StageWithTasks, TaskCardView, TaskRow, RemoteTaskSession } from "../../lib/tauri";

/**
 * One column: its header, and the card strip that carries the within-column surface.
 *
 * A SEPARATE COMPONENT because `useDragReorder` is a hook and a hook cannot be
 * called inside `.map()` — the per-column instance needs a per-column component.
 * That is also what keeps the reorder hook's `ids` slice honest: it is exactly THIS
 * column's card ids in THIS column's order, which is the slice `reorderTasks` writes
 * (`sort_order` is per-Space, so a slice spanning two columns would renumber a card
 * the user never dragged).
 *
 * ## THE CONDENSED ARM, and the one hazard it carries (ADR 0124)
 *
 * The **Archive** is a column a Space accumulates hundreds of cards in, and the owner
 * asked for it "made condensed by default and click-to-expand". So this component has
 * two arms and ONE set of hooks: `useDragReorder` and the `useState` sit above the
 * branch and run unconditionally, and `ids` keeps reading the FULL `column.tasks`
 * slice in BOTH arms. That is the hazard, and the rule that closes it: **the slice is
 * always the truth; the arm only changes what renders.** An arm that handed the hook
 * the rendered (collapsed, empty) slice would answer a reorder from a list that is not
 * the column, and `reorderTasks` writes the slice INDEX as each card's stored
 * `sort_order` — so a short list renumbers cards nobody dragged.
 * `tasks/TaskColumn.test.tsx` pins it behaviourally (expand, drag one archived card
 * onto its sibling, the whole slice comes back).
 *
 * THE OTHER THING THE STRIP MUST KEEP is the drop contract, and it is non-negotiable:
 * `{...{[STAGE_COLUMN_ATTRIBUTE]: column.stage.slug}}` and `{...columnDrop}` stay on
 * the collapsed root, because `useDragCard`'s hit test resolves a pointer over
 * `document.querySelectorAll("[data-stage-slug]")`. A strip that rendered a plain
 * button instead of the column would make the Archive invisible to a drag, and
 * un-archiving by drag would die with it — silently, because every other drag test has
 * no Archive on its board.
 *
 * DROP VERSUS EXPAND, and the choice is made rather than left open: **a drop into the
 * Archive lands the card and leaves the column CONDENSED; the control is the only
 * thing that opens it.** A card arriving is the archive doing its job, and a strip that
 * sprang open on every arrival would undo the shrink on precisely the board with the
 * most cards. The test that pins this is
 * `TasksBoard.test.tsx > a card dropped on the condensed strip moves it into the
 * Archive`, which asserts the write happened AND the strip is still condensed.
 *
 * The expand flag is `useState` in the component — the `ArchivedSection` shape — and it
 * is NOT persisted: nothing in `src/` persists store state (`persist(` has zero hits,
 * `zustand/middleware` zero), and a board layout the person cannot find a control for is
 * worse than a strip that re-collapses on the next visit. `null` means "untouched"; a
 * click is final for that Space's mount.
 *
 * ONE SPACE IS NOT ANOTHER. The flag is keyed on the Space the column belongs to, and
 * the reason is a prop the board has to hand down: `TasksBoard` keys its columns by
 * `stage.slug`, `App` mounts the board with no key and no Space prop, and the slug
 * `archive` is identical across Spaces — so a Space switch re-renders THIS instance
 * instead of mounting a new one, and an unkeyed flag opened every Space's Archive off
 * the back of the one a person actually clicked. `tasks/TaskColumn.test.tsx` pins it by
 * re-rendering one instance against two Spaces (a second `render()` gets a fresh
 * `useState` and would pass on the broken code).
 */
/** The count pill's recipe — ONE literal, because `slabFloatSeparation.test.ts`
 *  censuses this file for exactly one `bg-background rounded-full` fill and the count
 *  now renders in BOTH arms. The fill is the page step (`bg-background` measures
 *  1.10/1.34 in Dracula, 1.11/1.28 in default-dark, 1.06/1.06 in default-light) because
 *  it has to read against BOTH surfaces it can sit against — the column's `bg-panel` and
 *  a card's `bg-card` — and `bg-chat` is 1.00 against `bg-card` in default-dark by
 *  construction. The per-palette census is `src/lib/slabFloatSeparation.test.ts`; a
 *  second literal here would read as a drifted pill, not as a shared recipe. */
const COUNT_PILL =
  "shrink-0 rounded-full bg-background px-2.5 py-0.5 font-mono m3-label-medium-emph m3-tabular text-foreground-subtle";

export function TaskColumn({
  spacePath,
  column,
  over,
  draggingTaskId,
  cardDrag,
  columnDrop,
  onOpenSession,
  onOpenTask,
  sessionStatusFor,
  readyFor,
  launchStepFor,
  remoteFor,
  activeRemoteDeviceId,
  onOpenRemoteSession,
  onReorder,
  onAddTask,
}: {
  /** Which Space this column belongs to — the board's `activeSpacePath`.
   *
   *  NOT a store read, for the same reason every other fact on this list is handed in:
   *  this column subscribes to nothing. It is here because the Archive's expand choice
   *  is a fact ABOUT A SPACE and the component instance is not per-Space — see the
   *  header's "THE EXPAND CHOICE IS PER SPACE". */
  spacePath: string;
  column: StageWithTasks;
  /** The pointer is over THIS column with a card from another column in hand. */
  over: boolean;
  /** The card the board is currently carrying, or `null`. */
  draggingTaskId: string | null;
  /** The board-wide cross-column card surface (`dragProps(id)`). */
  cardDrag: (taskId: string) => DragCardHandlers;
  /** The board-wide cross-column column surface (the target half). */
  columnDrop: DropTargetHandlers;
  /** Opens a Session — the board's one read of `useSessions.getState().openSession`,
   *  forwarded to every card's chip (issue #174). It is threaded through here and
   *  not read again because the board owns the store reads and this column is
   *  already a pure function of what it was handed. */
  onOpenSession: (sessionId: string) => void;
  /** Opens this card's detail modal — the board's `detailTaskId` setter. */
  onOpenTask: (taskId: string) => void;
  /** This card's live session status (the mark), or `null` for "nothing to report".
   *
   *  A FACTORY taking the CARD rather than a pre-computed value, for the identical
   *  reason `launchStepFor` below spells itself that way: the column renders N cards
   *  and each card's answer comes from ITS OWN linked Sessions. The board makes the
   *  single `useSessionStatuses` call over the union of every visible card's ids and
   *  folds each card through the shared precedence; this column forwards, exactly as
   *  it forwards `onOpenSession`, so no store read and no derivation appears here. */
  sessionStatusFor: (card: TaskCardView) => TaskCardProps["sessionStatus"];
  /** This card's **ready** mark, or `false`.
   *
   *  A FACTORY taking the CARD, exactly as `sessionStatusFor` above does, for the
   *  same reason: the column renders N cards and each card's answer comes from ITS
   *  OWN linked Sessions. It is a SEPARATE prop and not a widening of
   *  `sessionStatusFor` because the two are different KINDS of fact — one derived
   *  from live stores, one authored by the model — even though the card folds both
   *  into ONE glyph via `cardMarkOf`. The column does not resolve that precedence
   *  and could not: it holds neither store. It forwards both facts and the card
   *  decides, so no store read and no derivation appears here, as with every other
   *  prop on this list. */
  readyFor: (card: TaskCardView) => boolean;
  /** Builds this card's primary-next-step pill (issue #179 §7.1), or `undefined` for
   *  "this Stage leads nowhere".
   *
   *  A FACTORY taking `(column, task)` rather than a pre-computed value, because the
   *  column renders N cards and each pill's `onLaunch` must close over ITS OWN card —
   *  a single pre-built prop would point every card's pill at one row. The board owns
   *  the derivation and the catalog gate; this column forwards, exactly as it forwards
   *  `onOpenSession`, so no store read appears here. */
  launchStepFor: (
    column: StageWithTasks,
    task: TaskRow,
  ) => TaskCardProps["launchStep"];
  /** Synced remote links for one card, kept outside `TaskCardView.sessions`. */
  remoteFor?: (taskId: string) => RemoteTaskSession[];
  activeRemoteDeviceId?: string | null;
  onOpenRemoteSession?: (session: RemoteTaskSession) => void;
  onReorder: (ids: string[]) => void;
  /** Opens the New Task dialog targeting this stage. */
  onAddTask?: (stage: StageDto) => void;
}) {
  const ids = useMemo(() => column.tasks.map((t) => t.task.id), [column.tasks]);
  // The within-column gesture, reused UNCHANGED with the default `axis: "y"` — a
  // vertical strip, so the pointer's half of the target row is read off Y. Nothing
  // here computes an index: the hook already answers before-or-after for the
  // sidebar's rows and the tab strip, and a second copy of that arithmetic in the
  // board is the drift it exists to prevent.
  const reorder = useDragReorder({ ids, onReorder });

  // ── THE CONDENSED ARM (ADR 0124). The flag is a `useState<boolean | null>` in the
  // `ArchivedSection` shape and it sits ABOVE the branch, so both hooks run on every
  // render whatever the arm decides; `null` is "untouched" and a click is final for
  // this Space. The discriminator is the SLUG and nothing else — `rename_stage` writes
  // `label` alone, so a column a person labelled "Archive" is user data and keeps its
  // full column (`tasks/TaskColumn.test.tsx` pins that negative).
  const isArchive = column.stage.slug === ARCHIVE_STAGE_SLUG;
  // THE EXPAND CHOICE IS PER SPACE, and it is keyed rather than reset by an effect
  // because the instance is NOT per-Space. `TasksBoard` keys its columns by
  // `stage.slug` and `App` mounts the board with no key and no Space prop (the board
  // reads `activeSpacePath` itself), and the slug `archive` is the SAME STRING in every
  // Space — so switching Spaces RE-RENDERS this same instance and a `useState` that
  // knows nothing about Spaces carried the previous Space's answer across. An effect
  // that reset the flag on a Space change would fix the leak and cost a render, and it
  // would make "back to the Space I expanded" collapse again; a map keyed on the Space
  // costs one render only when the Space's own choice changes and keeps that answer.
  //
  // STILL COMPONENT STATE, NOT STORAGE — ADR 0124's "not persisted" rule is unchanged.
  // Nothing here writes anywhere but this component, so a Space's choice dies with the
  // board mount exactly as the strip's did before.
  const [expandedBySpace, setExpandedBySpace] = useState<Record<string, boolean>>({});
  const userChoice = isArchive ? (expandedBySpace[spacePath] ?? null) : null;
  const setUserChoice = (next: boolean): void =>
    setExpandedBySpace((current) =>
      current[spacePath] === next ? current : { ...current, [spacePath]: next },
    );
  if (isArchive && userChoice !== true) {
    // A `w-14` strip in place of the `w-72` column and its cards: the label, the SAME
    // `{column.tasks.length}` the full column prints (a strip that hides its size is a
    // mystery box), and the control that opens it. It wears the column's own fill and
    // seam tokens so it reads as a narrow COLUMN on its neighbours' rung rather than as
    // a control painted on the island, and it keeps the drop contract — see the header.
    //
    // A DROP ON THIS STRIP LANDS THE CARD AND LEAVES THE STRIP CONDENSED. That is the
    // chosen behaviour, argued in the header and pinned by
    // `TasksBoard.test.tsx > a card dropped on the condensed strip moves it into the
    // Archive`; the control below is the only thing that opens the column.
    return (
      <div
        {...{ [STAGE_COLUMN_ATTRIBUTE]: column.stage.slug }}
        {...columnDrop}
        data-testid={`task-column-${column.stage.slug}`}
        data-over={over ? "true" : undefined}
        className={cn(
          "flex w-14 shrink-0 flex-col items-center gap-2.5 rounded-[28px] border border-card-border bg-panel px-1 py-3 transition-all duration-[var(--m3-dur-fast-spatial)] ease-[var(--m3-ease-fast-spatial)] hover:border-border-hover",
          over && "border-brand bg-selected",
        )}
      >
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          aria-label="Expand Archive column"
          aria-expanded={false}
          title={`Expand the Archive (${column.tasks.length} archived)`}
          className="m3-morph-pill size-9 shrink-0 rounded-xl bg-m3-surface-high text-foreground-subtle hover:bg-m3-secondary-container hover:text-m3-on-secondary-container"
          onClick={() => setUserChoice(true)}
        >
          <ChevronsLeftRightIcon className="size-4" />
        </Button>
        {/* TRUNCATED, and the label is the reason: Archive can be RENAMED through the
            workflow Label field, and `ArchivedImplementationExperiments` overflows a
            fixed `w-14` strip with no word break. `min-w-0` is what lets the flex item
            shrink at all — without it `truncate` on the child has nothing to clip
            against, which is the same pairing `WorkflowActionNode`'s sibling label uses.
            The `title` carries the full label for the pointer, since a truncated name
            in a 56px strip is otherwise unreadable. */}
        <span
          className="w-full min-w-0 truncate text-center text-[11px] font-semibold tracking-tight text-foreground-subtle"
          title={column.stage.label}
        >
          {column.stage.label}
        </span>
        <span className={COUNT_PILL}>{column.tasks.length}</span>
      </div>
    );
  }

  return (
    <div
      // The marker `useDragCard`'s hit test reads to resolve which column a pointer
      // is over. The shared constant is spread rather than re-spelled as a literal so
      // the string has ONE owner — a rename in the hook cannot leave it hunting for a
      // marker nothing emits. It sits on the COLUMN and not the strip because the
      // strip is what scrolls: a rect covering only the visible part would refuse a
      // drop near a column's edge.
      {...{ [STAGE_COLUMN_ATTRIBUTE]: column.stage.slug }}
      {...columnDrop}
      data-testid={`task-column-${column.stage.slug}`}
      data-over={over ? "true" : undefined}
      // `cn()` and NOT a ternary over two class lists: `classNameConvention.test.ts`
      // gates every ternary-shaped `className` through a pinned allowlist, and here
      // `cn()` is also simply the right tool — `bg-selected` must win the background
      // group against the resting `bg-panel`, which a merge does and a concatenation
      // leaves to CSS order.
      className={cn(
        "flex w-72 shrink-0 flex-col gap-3 rounded-[28px] border border-card-border bg-panel p-3 transition-colors",
        // The drop-target band. `border-brand` is the SAME ink the two existing drag
        // call sites use for "you will land here" (`SessionListRow`'s `border-brand`
        // edge, `SpaceTabs`' `border-brand`), so one gesture keeps one visual language.
        over && "border-brand bg-selected",
      )}
    >
      <div className="flex min-w-0 items-center gap-2 px-1.5 py-0.5">
        {/* `board.stage.label` — the NESTED read. A column built from the flat shape
            (`column.label`) renders an EMPTY header here with no type error, which is
            the failure mode `TasksBoard.test.tsx` pins by name. */}
        <span className="min-w-0 flex-1 truncate m3-title-medium-emph text-foreground">
          {column.stage.label}
        </span>
        {/* The count is a COUNT and not a caption, so it gets a fill — and the fill is
            the shared `COUNT_PILL` recipe, which carries the per-palette reasoning and
            is the ONE `bg-background rounded-full` literal this file owns (the count
            renders in both arms; `slabFloatSeparation.test.ts`'s census counts that
            literal, not the two render sites). */}
        <span className={COUNT_PILL}>{column.tasks.length}</span>
        {!isArchive && onAddTask && (
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label={`New task in ${column.stage.label}`}
            title={`New task in ${column.stage.label}`}
            className="m3-morph-pill size-7 shrink-0 rounded-xl bg-m3-surface-high text-foreground-subtle hover:bg-m3-primary-container hover:text-m3-on-primary-container"
            onClick={() => onAddTask(column.stage)}
          >
            <PlusIcon className="size-3.5" />
          </Button>
        )}
        {/* The Archive's collapse control — the SAME button as the strip's, in the
            other state (`aria-expanded` flips, the name flips). ONE control per arm so
            a test reading `queryByRole("button", { name: /Archive column/ })` gets one
            match and a reader cannot mistake the pair for two affordances. */}
        {isArchive && (
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label="Collapse Archive column"
            aria-expanded={true}
            title="Collapse the Archive"
            className="shrink-0 text-foreground-subtlest hover:bg-surface-hover hover:text-foreground"
            onClick={() => setUserChoice(false)}
          >
            <ChevronsLeftRightIcon className="size-4" />
          </Button>
        )}
        {/* The column's `on_enter` is what makes a kanban column more than a label, so
            it is visible rather than buried. */}
        {column.stage.onEnter !== "none" && (
          <span
            className="shrink-0 text-ui-sm text-foreground-subtlest"
            title={`Entering this stage runs: ${column.stage.onEnter}`}
          >
            {column.stage.onEnter}
          </span>
        )}
      </div>

      {column.tasks.length === 0 ? (
        // An EMPTY column still renders its header and this line, and it is still a
        // drop target (the column surface above). The seeded default board is five
        // columns and usually zero cards, so "empty column" is the common case.
        <EmptyListLine>No tasks.</EmptyListLine>
      ) : (
        // `flex flex-col gap-2` and NOTHING else. `flex-1` + `overflow-y-auto` are
        // deliberately GONE: they are what forced a column to fill its height and
        // scroll INTERNALLY, which is the behaviour this change removes — the column
        // now hugs its content and the BOARD scrolls (the scroller's
        // `overflow-y-auto`). `min-h-0` goes with them: it existed only to let that
        // inner scroller shrink. Pinned as classes in
        // `TasksBoard.test.tsx` ("the columns hug their content") because jsdom
        // performs no layout and a height cannot be asserted here.
        <div className="flex flex-col gap-2">
          {/* A board element is a `TaskCardView` (issue #174): the row the card
              renders sits under `.task`, so every id here reaches through it, and
              the wrapper's `sessions` / `costUsd` go to the card as the chip's two
              facts. This block used to be spelled as a `//` line comment, which is
              NOT a comment slot in JSX — jsdom printed the prose as the column's
              first child (it shows up in the DOM dump of any failing case in
              `TasksBoard.test.tsx`) and `tsc` could not see it. A brace-wrapped
              block comment is the only spelling that stays out of the render. */}
          {column.tasks.map((card) => {
            const edge =
              reorder.overId === card.task.id ? reorder.overEdge : null;
            const cardLaunchStep = launchStepFor(column, card.task);
            return (
              <TaskCardContextMenu
                key={card.task.id}
                task={card.task}
                spacePath={spacePath}
                launchStep={cardLaunchStep}
                onOpenTask={() => onOpenTask(card.task.id)}
              >
              {/* The SLOT carries the within-column surface and the drop-edge class;
                  the CARD inside it carries the cross-column surface and `draggable`.
                  Two spreads on one node would leave the second
                  `onDragOver`/`onDrop` winning in silence — see the header. */}
              <div
                data-testid="task-card-slot"
                data-edge={edge ?? undefined}
                {...reorder.dragProps(card.task.id)}
                className={cn(
                  // `border-2` is reserved for the drop edge (the
                  // `SessionListRow`/`SpaceTabs` idiom), so the slot carries no border
                  // at rest and the edge cannot be swallowed by a merge.
                  "rounded-2xl",
                  edge === "before" && "border-t-2 border-brand",
                  edge === "after" && "border-b-2 border-brand",
                )}
              >
                <TaskCard
                  task={card.task}
                  sessions={card.sessions}
                  costUsd={card.costUsd}
                  artifactKeys={card.artifactKeys}
                  onOpenSession={onOpenSession}
                  onOpenTask={onOpenTask}
                  // The board's ONE status read, read back for THIS card's links.
                  sessionStatus={sessionStatusFor(card)}
                  // The board's ONE `ready` read, read back the same way. A SEPARATE
                  // prop on purpose — see `TaskCardProps.ready` for why the two marks
                  // never share a slot.
                  ready={readyFor(card)}
                  launchStep={cardLaunchStep}
                  remoteSessions={remoteFor?.(card.task.id) ?? []}
                  activeRemoteDeviceId={activeRemoteDeviceId}
                  onOpenRemoteSession={onOpenRemoteSession}
                  drag={cardDrag(card.task.id)}
                  active={draggingTaskId === card.task.id}
                />
              </div>
              </TaskCardContextMenu>
            );
          })}
        </div>
      )}
    </div>
  );
}
