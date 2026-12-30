import type { ReactNode } from "react";
import { cn } from "./lib/utils";
import { RowButton, type RowButtonProps } from "./RowButton";
import { TaskNumberBadge } from "./TaskNumberBadge";
import type { DragReorderHandlers, DropEdge } from "../hooks/useDragReorder";
import type { TaskBadge } from "../lib/tauri";

/**
 * One **Session** row of the sidebar, ONCE (finding 3, Task C4).
 *
 * `SessionRow` (live + stored) and `ArchivedSessionRow` were this component
 * drawn twice. A line-by-line diff found the shell identical in every respect
 * and exactly TWO real differences, so exactly two slots are props (plus
 * `time`, which turned out not to be a difference at all — see below):
 *
 *  - **`leading`** — the leading slot. There is NO default: an absent `leading`
 *    emits NO node, so the title starts at the rail. A row that wants the 16px
 *    reservation passes `<span className="size-4 shrink-0" />` itself
 *    (`ArchivedSessionRow` does). The unconditional spacer this used to render
 *    reserved room for a glyph that was not there, and read as dead space left
 *    of every title.
 *  - **`state`** — the state glyph in the RIGHT slot, in place of `time`. The
 *    sidebar row uses it, and only for a state worth a glyph (`running` /
 *    `waiting`); its idle states fall through to the stamp.
 *  - **`actions`** — the hover-revealed buttons. Live: Stop then Archive.
 *    Stored: Archive alone. Archived: Unarchive then Delete. The ORDER is a
 *    decision at each site (ADR 0016: Archive is reversible so the live row
 *    does not copy the archived row's destructive-outermost rule), so this
 *    component renders what it is handed, in order, unwrapped.
 *
 * The time slot LOOKED like a third difference — `SessionRow` hoisted a
 * `rightSlot` variable, `ArchivedSessionRow` inlined the ternary — but the two
 * arms were the same two nodes, so it is a prop of its own (`time`) and the two
 * arms live here once.
 *
 * ---------------------------------------------------------------------------
 * THREE CONSTRAINTS THIS FILE EXISTS TO RESPECT
 * ---------------------------------------------------------------------------
 *
 * **`textContent` must be the TITLE ALONE** when there is no time — and when
 * there is no **Task badge**. That second half is new with `badge` below, and it
 * is conditional rather than absolute: `badge` renders a `TaskNumberBadge` as an
 * ELEMENT CHILD of the masked title span (D7), so a badged row's `textContent`
 * carries the badge's `T{n}` ahead of the title (`"T12alpha1h"`). What is
 * unchanged is what the queries actually read. `getByText` matches an element's
 * OWN text — `getNodeText` concatenates only its DIRECT text nodes and ignores
 * element children — so the title span still resolves for `getByText("alpha")`
 * with a badge inside it, and every `closest('[role="button"]')` / `rowOf()`
 * route still lands on the row through it.
 *
 * The consequence, stated plainly: the existing exact-`textContent` pins —
 * `SpacesList.test.tsx`'s `row!.textContent === "alpha"`, this file's
 * `toBe("alpha")` / `toBe("alpha1h")` sites — hold **for fixtures with no
 * badge**, which is every fixture that predates this prop and every row the
 * Archived section draws. A fixture that DOES pass a badge must expect the `T{n}`
 * prefix; `SessionListRow.test.tsx`'s badge describe is where that shape is
 * pinned, on its own fixture, so it cannot disturb the badge-less pins.
 *
 * Nothing else here may add a node or a character of text: no wrapper label, no
 * `· {spaceName}` suffix (the Archived section is Space-scoped, so that suffix
 * was deleted deliberately), no text inside the action buttons (they carry
 * `aria-label`s and an icon, and jsdom keeps them in the DOM even though CSS
 * hides them until hover).
 *
 * **NO DOM LEVEL.** Every child is a DIRECT child of the `role="button"`
 * element. `SpacesList.test.tsx`'s drag block compares row positions with
 * `compareDocumentPosition`, and the `.closest('[role="button"]')` sites plus `rowOf()` resolve through
 * ancestry. Same lesson C6 recorded for the picker shell: a React boundary is
 * free, an element is not. THIS is the rule the drop indicator obeys: it is a
 * CLASS on the row (`dropEdge` below), never a placeholder node — the same
 * contract `useDragReorder`'s header records for the same reason. The Task badge
 * is NOT an exception to it and NOT a fifth child: it nests INSIDE the title
 * span, so the row's own child count and order are exactly what they were.
 *
 * **ONE `role="button"`.** The row is the affordance (`RowButton`); its hover
 * actions are plain `<button>` elements with no `role`. `RowButton` is
 * therefore NOT used for an action — it would emit `role="button"` inside the
 * row and turn each of the `rowOf(…).getByRole("button", { name: "Archive …" })`
 * queries into a multiple-match throw.
 *
 * The `cn()` call below is the identity by measurement (the C8 note that used
 * to sit at the call site): the two ternary arms are mutually exclusive and both
 * land in tailwind-merge's background group, so exactly one of `bg-selected` /
 * `hover:bg-surface-hover` reaches the string, which is what the `bg-selected`
 * pin — "opens a session on row click (the store's activeSessionId + the
 * selection styling)" — reads.
 *
 * ---------------------------------------------------------------------------
 * THE TWO DRAG PROPS (ADR 0075, T06) — and why they are NAMED, not pass-through
 * ---------------------------------------------------------------------------
 *
 * A row is a drop target AND a draggable, and both facts arrive from
 * `useDragReorder` at the call site. They are two SEPARATE props because they
 * answer two separate questions:
 *
 *  - **`drag`** is the GESTURE: the hook's six keys (`draggable` + five
 *    handlers), spread onto `RowButton` so they reach the DOM through its
 *    existing `...rest` — the route `RowButton`'s header already allows for
 *    ("then whatever the caller spread"), which is why `RowButton.tsx` needed no
 *    change. It is typed as the hook's OWN return type, so a seventh key cannot
 *    ride in unnoticed: `useDragReorder.test.tsx` pins that surface at exactly
 *    six keys precisely because this element's serialisation is byte-compared.
 *    It is optional because NOT every row is draggable: the **Archived** section
 *    keeps following recency (spec §Archived section), so those rows pass
 *    nothing and emit no `draggable` attribute at all.
 *  - **`dropEdge`** is the INDICATOR: which half of THIS row the pointer is in,
 *    hence whether the dragged row will land above or below it. The spec forces
 *    it to be a class on the real row — `border-t-2` / `border-b-2` — because
 *    the NO-DOM-LEVEL rule above forbids the obvious alternative (a placeholder
 *    row or a portal ghost breaks all nine ancestry reads). `null`/`undefined`
 *    serialises EXACTLY the untouched row, which is what every non-target row
 *    and every non-dragging moment must look like.
 *
 * Neither prop may add a node, a character of text, or a `role`.
 */
export type SessionListRowProps = Omit<
  RowButtonProps,
  "onClick" | "className" | "title" | "children"
> & {
  /** The row's display title — already resolved by the caller (`titleFor`). */
  title: string;
  /** Whether this is the open Session (the row wears `bg-selected`). */
  active?: boolean;
  /** The right-slot value: the state glyph, or the relative time.
   *
   * ONE slot, two possible occupants, and `time` is the fallback — so a row
   * that passes a `state` has decided the state outranks the stamp, and a row
   * that passes neither gets the empty spacer that keeps the column aligned.
   *
   * **The default is the TIME.** A state-carrying row shows the glyph ONLY when
   * there is something to act on (a turn in flight, or a Session parked on you);
   * the idle states show no glyph and fall through to the stamp. That is
   * deliberate: a ring beside every row is a column of decoration that costs the
   * title its indent and the user his recency, while a spinner and a `?` are the
   * two facts that change what the user should do next.
   *
   * `time` is IGNORED while `state` is present, which is what lets the two
   * share one slot without either component having to know about the other. */
  time?: string | null;
  /** The 16px leading slot. Defaults to the empty archived-row slot. A row
   *  whose state it draws in the RIGHT slot passes NOTHING here, so its title
   *  starts at the rail — see `state`'s own note. */
  leading?: ReactNode;
  /** The state glyph in the RIGHT slot, in place of the time — or `null` (the
   *  default) to let the time through.
   *
   * The sidebar row's spinner / `?` used to sit in the LEADING slot and the
   * relative time in the trailing one, which spent two slots on one question —
   * "what is this Session doing?" — and pushed the title off the rail. Passing
   * `state` here collapses them: the glyph takes the time's slot and the leading
   * slot goes away.
   *
   * Pass it ONLY for a state worth a glyph. The idle states pass `null`, so
   * they keep the stamp — see `time`'s note for the rule.
   *
   * It also REPLACES the hover swap for the time node — the `group-hover:hidden`
   * wrapper is skipped entirely, because hiding a spinner behind the row's own
   * Stop/Archive buttons would blank the one glyph that says "this is still
   * working" at the exact moment the user reaches for it. The row is a
   * drag target with the buttons as its only hover affordance, so the spinner
   * staying put is not a misread.
   *
   * `null` (the default) leaves the row exactly as it was: time in the slot,
   * swapped for `actions` at hover. */
  state?: ReactNode | null;
  /** Hover-revealed action buttons, in the order the site wants them. */
  actions?: ReactNode;
  /** The **Task badge** for this Session — the per-Space `tasks.number` of the
   *  most recently LINKED Task, with the **Stage** it was linked from in the
   *  tooltip (spec D5/D6/D7/D12). `null` or absent renders NOTHING: no node, no
   *  gap, so a badge-less row serialises exactly as it did before this prop
   *  existed. Rendered as the first child INSIDE the masked title span (D7), not
   *  as a child of the row — see the header's NO DOM LEVEL note. */
  badge?: TaskBadge | null;
  /** Open the Session (click, or Enter). */
  onOpen: () => void;
  /** The `useDragReorder` spread for THIS row (`dragProps(id)`), or nothing for
   *  a row that is not draggable — see the note above. */
  drag?: DragReorderHandlers;
  /** Which half of this row the drag pointer is in, i.e. which edge to mark.
   *  `null` (every row that is not the current target) paints nothing. */
  dropEdge?: DropEdge | null;
};

export function SessionListRow({
  title,
  active = false,
  time = null,
  leading,
  state,
  actions,
  badge,
  onOpen,
  drag,
  dropEdge = null,
  ...rest
}: SessionListRowProps) {
  return (
    <RowButton
      onClick={onOpen}
      {...drag}
      {...rest}
      className={cn(
        // M3 Expressive Expanded Navigation Rail pill (`CornerFull` + `secondary
        // container` active indicator, matching `SettingsSidebarButton` and
        // `PANE_COMMAND_ROW`). `px-3` inside the scroller's `px-3` rail places
        // every sidebar row's leading glyph on one aligned 24px rail while
        // giving full-pill ends comfortable optical clearance.
        "m3-morph-pill group flex cursor-pointer items-center gap-2 rounded-full px-3 py-1.5",
        active
          ? "bg-m3-secondary-container font-semibold text-m3-on-secondary-container"
          : "text-foreground hover:bg-surface-hover",
        // THE DROP INDICATOR — one edge, one class, and the ONLY reason a
        // border appears on this row. `border-brand` is named rather than left
        // to the initial `currentColor`, which would inherit the row's text ink
        // and paint the line in whatever colour the title happens to be; the
        // brand token is the app's "this one, here" ink and exists in all five
        // palettes. The two edge utilities are mutually exclusive, so this rides
        // beside the background ternary without fighting it.
        dropEdge === "before" && "border-t-2 border-brand",
        dropEdge === "after" && "border-b-2 border-brand",
      )}
    >
      {/* NO NODE when the caller passes no `leading` — the spacer that used to
          be unconditional is GONE, because an absent leading slot now means
          "this row has no leading glyph and its title starts at the rail".
          `leading ?? <span class="size-4 shrink-0" />` reserved 16px for a
          glyph that was not there, which read as dead space left of every
          title. A row that still wants the reservation passes the spacer
          itself (`ArchivedSessionRow` does), so the two sections' alignment is
          a per-row decision rather than a shell default. */}
      {leading}
      {/* NOT `truncate`: the fade mask is the sole overflow cue (background-agnostic,
          so it works over `bg-frame` / `bg-m3-secondary-container` / `bg-surface-hover`
          alike), and the text overflows UNDER the fade rather than being ellipsized. */}
      <span
        title={title}
        className="min-w-0 flex-1 overflow-hidden whitespace-nowrap text-ui-base text-current"
        style={{
          maskImage:
            "linear-gradient(to right, black calc(100% - 1.5rem), transparent)",
          WebkitMaskImage:
            "linear-gradient(to right, black calc(100% - 1.5rem), transparent)",
        }}
      >
        {/* THE TASK BADGE (D7): the FIRST child inside the masked title span,
            immediately before the title's text — NOT a child of `RowButton`. A
            fifth row child would redden the `toHaveLength(4)` sites, the
            `children[2]` time-slot read and the `lastElementChild` action read
            on EVERY row; nested, none of them move. `badge ?? null` keeps the
            component's `TaskBadge | null` prop the single place absence is
            decided, so `undefined` and `null` answer identically. */}
        <TaskNumberBadge badge={badge ?? null} />
        {title}
      </span>
      {/* Every row — live, stored or archived — swaps the time for its actions at
          hover. The live row used to render the time with no swap at all: the Pause
          button was deleted and nothing replaced it, so a running Session had no way
          to be stopped or put away without opening it first.
          A row that passes `state` skips this wrapper ENTIRELY: the glyph takes the
          time's slot and is NOT hidden at hover, because the buttons that arrive on
          hover are the reason the user is looking here. The explicit
          `!== null && !== undefined` test is what makes "no state" mean exactly
          the untouched row, the same discipline `badge ?? null` follows. */}
      {state !== null && state !== undefined ? (
        state
      ) : (
        <span className="group-hover:hidden">
          {time !== null ? (
            <span
              className={cn(
                "text-ui-sm font-normal",
                active
                  ? "text-m3-on-secondary-container/80"
                  : "text-foreground-subtle",
              )}
            >
              {time}
            </span>
          ) : (
            // Empty slot — keeps alignment when there is no loaded transcript.
            <span className="size-4" />
          )}
        </span>
      )}
      {actions}
    </RowButton>
  );
}
