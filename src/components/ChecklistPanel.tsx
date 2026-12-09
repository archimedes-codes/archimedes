import { useEffect, useState } from "react";
import {
  Check,
  ChevronDown,
  ChevronRight,
  ExternalLink,
} from "lucide-react";
import { Progress } from "./ui/progress";
import { MutedCaption } from "./MutedCaption";
import { Button } from "./ui/button";
import { useInteractive, type ChecklistItem } from "../store/interactive";
import { useSubagentSelection } from "../store/subagentSelection";
import { useChecklists, type Checklist } from "../hooks/useChecklists";

const EMPTY_TODOS: ChecklistItem[] = [];

/**
 * The main column's checklist derivation, shared by the panel's own list and by
 * `useBoardOpenCount` above it, so the rows and the visibility gate read the
 * SAME items and can never disagree. (Its third consumer was the collapsed-rail
 * overview that ADR 0094 deleted, which needed the FULL list — completed items
 * included — where the gate needs only the open ones.)
 *
 * Reads session state only (`useInteractive.todos[sessionId]`).
 */
export function useMainChecklistItems(sessionId: string | null): ChecklistItem[] {
  return (
    useInteractive((state) =>
      sessionId ? state.todos[sessionId] : undefined,
    ) ?? EMPTY_TODOS
  );
}

/**
 * Whether the pointer released on a LIVE text selection — the discriminator
 * between an ACTIVATION and the end of a SELECT-DRAG.
 *
 * A drag that ENDS inside a board releases its pointer on whatever text sat
 * under it, and the mouse target is the whole block, so treating that as an
 * activation threw the child's sheet over the text the user had just selected.
 * A live range (`type === "Range"`) is therefore not an activation; a click
 * that leaves no range — none at all, or the caret a mousedown collapsed — is.
 *
 * ONE predicate, read by BOTH handlers — the container's and the header's. The
 * first version guarded only the container on the theory that the header is
 * "an explicit target, not a surface a drag happens to end on"; that held only
 * while the header was inert chrome. It renders `{board.label}` and
 * `{completed}/{total}`, which are selectable, so a drag ending on that line
 * was the same accident on the same surface. Two copies of the rule would have
 * drifted exactly that way.
 */
function endsSelection(): boolean {
  return window.getSelection()?.type === "Range";
}

/**
 * A board's live item: its `in_progress` entry, else its first OPEN one — the
 * first item that is not `completed` (never a completed one). `undefined` ONLY
 * when the list has no open item.
 *
 * The ONE reading of **Current todo** (`CONTEXT.md`) — the parent's reduced row
 * and a child's reduced row are the SAME function, so the two halves of the pane
 * can never pick a different row for the same list shape. The scan takes
 * `in_progress` wherever it sits (a list can be mid-flight at its third item)
 * and remembers the first open item as the fallback, so "else" is a preference,
 * not a prefix rule.
 *
 * The fallback is "not `completed`", NOT "`pending`", because the status it
 * reads is not trustworthy: `useMainChecklistItems` casts ANY model-authored string
 * into the union, while the visibility rule (`useBoardOpenCount`, and rule 4 of
 * `checklistsOf`) is `status !== "completed"`. Keying the fallback on `pending`
 * made the two rules disagree — a list whose live item read `"in-progress"`
 * counted toward the visibility gate while this returned `undefined`, so the
 * section rendered its header and drew zero rows at either level. Matching the
 * negation makes them one rule: an item counts toward the count exactly when it
 * can be the row.
 */
function currentTodo(items: ChecklistItem[]): ChecklistItem | undefined {
  let firstOpen: ChecklistItem | undefined;
  for (const item of items) {
    if (item.status === "in_progress") return item;
    if (firstOpen === undefined && item.status !== "completed") {
      firstOpen = item;
    }
  }
  return firstOpen;
}

/**
 * OPEN items across the whole board — the parent's list PLUS every running
 * child's. The ONE open-count this section's own visibility gate reads.
 *
 * Extracted (rather than hand-written at each call site) for the standing rule
 * behind `useSessionStatus`: a summary that disagrees with the thing it
 * summarises is worse than no summary. It used to have a SECOND consumer — the
 * `SidePane` frame's auto-open, which read this same count so the frame could
 * never open on a section that rendered `null` (or hide one that had something
 * to show). The frame is permanent now and reads no count at all, so this hook
 * has one consumer left; it stays extracted because the panel's header count and
 * its visibility must stay the SAME fact, and because a second gate that ever
 * appears must not hand-write the rule again.
 *
 * A fully-completed list counts as ZERO at either level: no board, and it is not
 * an open item. The child half comes from `useChecklists`, which already drops a
 * child with no open item, so `b.open` is ≥ 1 for every board it returns.
 */
export function useBoardOpenCount(sessionId: string | null): number {
  const mainItems = useMainChecklistItems(sessionId);
  const boards = useChecklists(sessionId);
  const mainOpen = mainItems.filter((t) => t.status !== "completed").length;
  return mainOpen + boards.reduce((n, b) => n + b.open, 0);
}

/**
 * The three-state indicator: done = check circle, in-progress = `◉`, pending =
 * `○` — PLUS the state in words for assistive tech.
 *
 * The mark is decoration (`aria-hidden` on all three), so on its own it says
 * nothing to a screen reader: every row would announce its text and none of its
 * state (the board's `sr-only` "n of m complete" says how far along the list is,
 * not which row is which). Hence the `sr-only` word — `done` / `in progress` /
 * `pending`, the words the glyphs stand for. `sr-only` is absolutely positioned,
 * so the row's flex layout is untouched and every visible glyph is unchanged.
 * The word is derived from the SAME branch that picks the glyph, so a status
 * outside the union (`useMainChecklistItems` casts any model-authored string) reads
 * exactly as it looks — the `○` and the word `pending` cannot disagree.
 */
function TodoIndicator({ status }: { status: ChecklistItem["status"] }) {
  if (status === "completed") {
    return (
      <>
        <span className="mt-0.5 flex size-4 shrink-0 items-center justify-center rounded-full border border-success text-success">
          <Check className="size-3" aria-hidden />
        </span>
        <span className="sr-only">done</span>
      </>
    );
  }
  if (status === "in_progress") {
    return (
      <>
        <span
          aria-hidden
          className="mt-0.5 flex size-4 shrink-0 items-center justify-center text-ui-base text-warning leading-none"
        >
          ◉
        </span>
        <span className="sr-only">in progress</span>
      </>
    );
  }
  return (
    <>
      <span
        aria-hidden
        className="mt-0.5 flex size-4 shrink-0 items-center justify-center text-ui-base text-foreground-subtlest leading-none"
      >
        ○
      </span>
      <span className="sr-only">pending</span>
    </>
  );
}

/**
 * A checklist. `label` is the list's ACCESSIBLE NAME, and it is not optional
 * in effect: a bare `<ol>` is an ANONYMOUS `list` region, and the pane presents
 * up to three of them at once (the parent's list plus two child blocks), so
 * without a name an AT user navigating by region hears three identical "list"s
 * and cannot tell which board the rows belong to. The parent's keeps the
 * section's own word; a child's carries its disambiguated `label`.
 */
function TodoItems({
  items,
  label = "Todos",
}: {
  items: ChecklistItem[];
  label?: string;
}) {
  return (
    <ol aria-label={label} className="space-y-0.5">
      {items.map((item, i) => (
        <li
          key={i}
          className="-mx-1.5 flex min-h-8 items-start gap-2 rounded-md px-1.5 py-1.5 hover:bg-surface-hover"
        >
          <TodoIndicator status={item.status} />
          <span
            className={
              item.status === "completed"
                ? "min-w-0 flex-1 text-ui-base leading-snug break-words text-foreground-subtle"
                : "min-w-0 flex-1 text-ui-base leading-snug break-words text-foreground"
            }
          >
            {item.content}
          </span>
        </li>
      ))}
    </ol>
  );
}

/**
 * One running child's board, as a labelled block (`CONTEXT.md`: **Todo board**).
 *
 * `full` is the density decision and nothing more — the pane passes `true` for
 * the only board at its level and `false` from the second board onward ("a board
 * yields to the boards beside it"). The store always holds the full list; this
 * is a render choice, which is why the `n/m` header counts `board.items.length`
 * and never the rows on screen.
 *
 * THE POINTER TARGET IS THE BLOCK; THE CONTROL IS THE HEADER LINE. Two
 * different audiences, kept apart on purpose.
 *
 * THE CONTROL — what assistive tech and the keyboard use — is the HEADER. A
 * `role="button"` — exactly like a real `<button>` — is **Children Presentational:
 * True**, and an `aria-label` wins the name computation outright: a control that
 * WRAPPED the rows would leave a screen reader with one label (`reviewer 2/3,
 * button`) and not one word of the child's checklist, while the parent's rows (a
 * plain `<ol>` outside any control) stayed exposed — two checklists for a
 * sighted user, one for an AT user. So the block is a plain `div`, the rows are
 * its SIBLINGS, and the single role/keyboard target is the header
 * (`tabIndex={0}` + the `Enter`/`Space` handler, which a real `<button>` would
 * have given free).
 *
 * THE POINTER TARGET — what a mouse uses — is the WHOLE BLOCK, because that is
 * what the eye lands on and it is by far the bigger target; a user who clicks a
 * row body expects the sheet to open. The container therefore carries `onClick`
 * (+ `cursor-pointer`/`hover`) and deliberately NO `role` and NO `tabIndex`: a
 * bare `div` with a click handler is not exposed as a control, so its children
 * stay in the a11y tree and the shape above survives. That overlap is why the
 * header's own handler calls `stopPropagation` FIRST — otherwise activating the
 * header bubbles into the container and writes the selection twice.
 *
 * The container handler is GUARDED on the selection: a select-drag that ENDS
 * inside the block releases its pointer on a row, and treating that as an
 * activation threw the child's sheet over the text the user had just selected.
 * A live range (`window.getSelection().type === "Range"`) is therefore not an
 * activation; anything else is — no selection at all, or the CARET a mousedown
 * leaves when it collapses one (a double-click's word-select lands here, which
 * is right: that first click is indistinguishable from pointing AT the board).
 * The SAME predicate (`endsSelection`) guards the HEADER too, because the
 * header's own label and
 * count are selectable text, so a drag can end on the control exactly as it
 * ends on a row.
 *
 * That header is a `div[role=button]` rather than a `<button>` because a
 * `<button>`'s content model is phrasing content and so forbids the block-level
 * `<p>` the header is. Its `aria-label` follows the naming convention the roster
 * already uses (`SubagentDelegatingCard`: `Open ${agentName} transcript`) and
 * carries the DISAMBIGUATED `label`, so two same-named children announce
 * differently. The visible `n/m` lives inside that labelled control and is
 * presentational there; the same numbers ride on an `sr-only` sibling OUTSIDE it,
 * because the counts are the progress cue for the board as a whole (each ROW
 * carries its own state word — see `TodoIndicator`).
 */
function ChildBoard({
  board,
  full,
  onToggle,
}: {
  board: Checklist;
  full: boolean;
  onToggle: () => void;
}) {
  const current = currentTodo(board.items);
  // REDUCED means exactly one row; the `undefined` guard is the same
  // load-bearing one the parent's rows carry (a board the derivation kept always
  // has an open item, so it is belt-and-braces — but rendering `undefined` here
  // would throw inside `TodoItems`, and take the whole pane with it).
  const rows = full ? board.items : current === undefined ? [] : [current];
  return (
    <div
      data-testid="todo-board-child"
      data-child={board.childSessionId}
      onClick={() => {
        if (endsSelection()) return;
        useSubagentSelection.getState().select(board.childSessionId);
      }}
      className="min-w-0 cursor-pointer rounded-md border-l border-foreground-subtlest pr-1 pl-2.5 hover:bg-surface-hover"
    >
      <div className="flex w-full items-center gap-1">
        <div
          role="button"
          tabIndex={0}
          data-testid="todo-board-child-toggle"
          aria-expanded={full}
          onClick={(e) => {
            e.stopPropagation();
            if (endsSelection()) return;
            onToggle();
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" || e.key === " ") {
              e.preventDefault();
              e.stopPropagation();
              onToggle();
            }
          }}
          className="flex min-w-0 flex-1 items-center gap-1 rounded-md py-0.5 text-left focus-visible:outline-1"
        >
          {full ? (
            <ChevronDown
              className="size-3.5 shrink-0 text-foreground-subtlest"
              aria-hidden="true"
            />
          ) : (
            <ChevronRight
              className="size-3.5 shrink-0 text-foreground-subtlest"
              aria-hidden="true"
            />
          )}
          <MutedCaption as="p" className="flex min-w-0 items-center gap-1.5">
            <span className="truncate">{board.label}</span>
            <span className="shrink-0">
              {board.completed}/{board.items.length}
            </span>
          </MutedCaption>
        </div>
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-label={`Open ${board.label} transcript`}
          title={`Open ${board.label} transcript`}
          className="shrink-0 text-foreground-subtlest hover:bg-surface-hover hover:text-foreground"
          onClick={(e) => {
            e.stopPropagation();
            if (endsSelection()) return;
            useSubagentSelection.getState().select(board.childSessionId);
          }}
        >
          <ExternalLink className="size-3" />
        </Button>
      </div>
      {/* The counts, for assistive tech: inside the control they are swallowed
          by its `aria-label`, so they need this sibling to be readable at all.
          (Each ROW's own state is carried by `TodoIndicator`'s `sr-only` word.) */}
      <span className="sr-only">
        {board.completed} of {board.items.length} complete
      </span>
      <TodoItems items={rows} label={`${board.label} checklist`} />
    </div>
  );
}

/**
 * The Session's todo boards (the `SidePane`'s TODOS SECTION — the ZCode
 * `Goal`/`Progress` treatment: the header carries the label + the count, the
 * body the progress bar + checklist), the parent's first and then ONE BLOCK PER
 * RUNNING CHILD:
 *
 * - **Visible while any board has an open item** (the user's rule, now
 *   board-wide): `mainOpen === 0 && boards.length === 0` renders `null` — no
 *   todos at all, or every list fully completed (the old "No todos yet"
 *   placeholder is gone). The zero-set is `useBoardOpenCount`'s own, so the
 *   header's count and the section's visibility are one fact — and a delegation
 *   whose parent never wrote a list still gets its board shown.
 * - **The parent yields to its children** (`CONTEXT.md`: **Reduced board** / Full
 *   board): with no child board the parent shows its FULL list; once any child
 *   board shows it shows its one **Current todo** (`currentTodo`) — which can be
 *   `undefined`, and then it renders NO row at all. That guard is load-bearing:
 *   a fully-completed parent list beside a live child is exactly that case, and
 *   there is no `Todos` header either (the header's gate is the parent's own
 *   open count).
 * - Header (parent only, only while it has an open item): the `Todos` label +
 *   `N/M` + the `progress` bar (primary fill). Checklist rows carry the
 *   three-state indicators (done = a `size-4` check circle `text-success` +
 *   label `text-foreground-subtle`; in-progress = `◉` `text-warning`; pending =
 *   `○` `text-foreground-subtlest`) — decoration only, so each row also carries
 *   its state as an `sr-only` word (`TodoIndicator`).
 * - **Child boards** come from `useChecklists` — keyed to the CHILD's id
 *   (ADR 0041) and joined to this session by `parentSessionId`, so the panel
 *   needs no `source` label (and renders none). A block's HEADER is its
 *   CONTROL — what assistive tech and the keyboard use — and it opens that
 *   child's transcript sheet (`SubagentDetailHost`); the rows sit BESIDE it, so
 *   a screen reader still hears the checklist, while the block's own `div` stays
 *   the MOUSE target for the pointer (see `ChildBoard`). A child's list is FULL
 *   when it is the only board, one row once a second appears.
 * - The `SidePane` frame is PERMANENT: it never appears or disappears, so this
 *   section is the only thing that comes and goes. A board FINISHING therefore
 *   leaves the frame standing with this section gone (the session title and the
 *   config lines stay) — which is exactly what the old auto-open/collapse
 *   arrangement was changed to do, and it is now structural rather than a rule
 *   the pane had to honour.
 */
export default function ChecklistPanel({
  sessionId,
}: {
  sessionId: string | null;
}) {
  const mainItems = useMainChecklistItems(sessionId);
  // The running children of THIS session that have a board (arrival order,
  // labelled — `useChecklists`).
  const boards = useChecklists(sessionId);
  // Accordion override: `undefined` follows the automatic rule (main expanded
  // when alone; single child expanded when 1 child runs; all reduced when 2+
  // children run). Clicking any header sets an explicit target (`"main"`, a
  // `childSessionId`, or `null` to collapse all to their current todo).
  const [expandedOverride, setExpandedOverride] = useState<
    "main" | string | null | undefined
  >(undefined);

  // Reset user override when switching sessions.
  useEffect(() => {
    setExpandedOverride(undefined);
  }, [sessionId]);

  // The visibility filter (the SAME open-item rule `useBoardOpenCount` applies):
  // the section renders only while SOME list has an OPEN item — a fully-completed
  // list is hidden, at either level.
  const mainOpen = mainItems.filter((t) => t.status !== "completed").length;

  // No board anywhere (no todos at all, or every list completed) → hidden. Every
  // board `useChecklists` returns has ≥ 1 open item, so this is `boardOpen === 0`
  // restated over the two values the render already needs — not a second rule.
  if (mainOpen === 0 && boards.length === 0) {
    return null;
  }

  const completed = mainItems.filter((t) => t.status === "completed").length;
  const current = currentTodo(mainItems);

  const defaultExpanded: "main" | string | null =
    boards.length === 0
      ? "main"
      : boards.length === 1
        ? boards[0].childSessionId
        : null;

  const effectiveExpanded: "main" | string | null =
    expandedOverride === undefined
      ? defaultExpanded
      : expandedOverride === "main" || expandedOverride === null
        ? expandedOverride
        : boards.some((b) => b.childSessionId === expandedOverride)
          ? expandedOverride
          : defaultExpanded;

  const mainExpanded = effectiveExpanded === "main";

  const toggleMain = () => {
    setExpandedOverride(mainExpanded ? null : "main");
  };

  const toggleChild = (childId: string) => {
    setExpandedOverride(effectiveExpanded === childId ? null : childId);
  };

  return (
    <div className="flex flex-col gap-3">
      {mainOpen > 0 && (
        <div>
          <button
            type="button"
            data-testid="todo-board-main-toggle"
            aria-expanded={mainExpanded}
            onClick={toggleMain}
            className="flex w-full cursor-pointer items-center gap-1.5 rounded-md text-left hover:text-foreground focus-visible:outline-1"
          >
            {mainExpanded ? (
              <ChevronDown
                className="size-3.5 shrink-0 text-foreground-subtlest"
                aria-hidden="true"
              />
            ) : (
              <ChevronRight
                className="size-3.5 shrink-0 text-foreground-subtlest"
                aria-hidden="true"
              />
            )}
            <p className="text-ui-base font-medium">Todos</p>
            <MutedCaption>
              {completed}/{mainItems.length}
            </MutedCaption>
          </button>
          <Progress
            value={(completed / mainItems.length) * 100}
            className="mt-2"
          />
        </div>
      )}
      {mainExpanded ? (
        <TodoItems items={mainItems} />
      ) : (
        current !== undefined && <TodoItems items={[current]} />
      )}
      {boards.length > 0 && (
        <div className="flex flex-col gap-2">
          {boards.map((board) => (
            <ChildBoard
              key={board.childSessionId}
              board={board}
              full={effectiveExpanded === board.childSessionId}
              onToggle={() => toggleChild(board.childSessionId)}
            />
          ))}
        </div>
      )}
    </div>
  );
}
