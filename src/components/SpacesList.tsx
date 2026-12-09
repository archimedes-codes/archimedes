import { useCallback, useEffect, useMemo, useState } from "react";
import {
  ListTodoIcon,
  NotebookPenIcon,
  PlusIcon,
  WorkflowIcon,
} from "lucide-react";
import { type SessionInfo } from "../lib/tauri";
import { sessionFieldOf } from "../lib/sessionLookup";
import { groupSessionsByStage } from "../lib/sessionStageGroups";
import { titleFor } from "../lib/sessionTitle";
import type { AppView } from "../lib/appView";
import { useSessions, spaceViewFor } from "../store/sessions";
import { useAppBoot } from "../store/appBoot";
import { useSubagents, type SubagentEntry } from "../store/subagents";
import { useSubagentSelection } from "../store/subagentSelection";
import { useTasks } from "../store/tasks";
import { useDragReorder } from "../hooks/useDragReorder";
import DeleteSessionDialog from "./DeleteSessionDialog";
import { EmptyListLine } from "./EmptyListLine";
import { MutedCaption } from "./MutedCaption";
import { cn } from "./lib/utils";
import { Button } from "./ui/button";
// The two row components and the **Archived** section are their own files now.
// The class consts and `spaceNameFor` they share with THIS pane live in
// `sessionRowStyles` — see the note there on why those three values have more
// than one owner and therefore need one.
import { SessionRow } from "./spaces/SessionRow";
import { SubagentSessionRow } from "./spaces/SubagentSessionRow";
import { ArchivedSection } from "./spaces/ArchivedSection";
import { spaceNameFor } from "./spaces/sessionRowStyles";

/**
 * THE SIDEBAR'S WIDTH — the pane owns it, because the pane is what wears it.
 *
 * The ONE reader outside this file is `App`: the chrome bar's logo segment (the
 * drag region) is the sidebar's width, so the tabs start 1px right of the
 * sidebar's right edge, where the center column begins. That is why this is a
 * shared exported constant and not a local `w-[260px]`: the segment and the
 * pane must be the SAME number, and two literals spelling 260 would drift the
 * moment one of them changed. (`App.test.tsx`'s
 * `the tabs start 1px right of the sidebar's right edge` pins the geometry that
 * depends on it — no left padding on the bar itself, so the segment's width IS
 * the tabs' offset.)
 */
export const LEFT_PANE_WIDTH = 260;

/**
 * THE SIDEBAR'S FIVE LABELLED COMMAND BUTTONS (Workflows, Tasks, Skills, Agents, Settings) — one ghost
 * `<Button>` recipe, spelled ONCE because all five draw the identical box. (The two
 * that used to ride this recipe — `Open Space` and `New Session` — are gone: the
 * first left the sidebar for the chrome bar, the second is now the `+` in the
 * `Sessions` header, which is an icon button and does NOT use this recipe.)
 *
 * The five now live in TWO boxes, not one strip: **Workflows** and **Tasks** above
 * the list (D2) and **Skills / Agents / Settings** in the band below it (D1). That
 * is a POSITION change only — every one of them still takes this recipe verbatim,
 * which is exactly the point of spelling it once: a move like that touches two
 * `className` call sites and no button's own shape.
 *
 * The FIRST argument is what `Button`'s base and the `default` size would add
 * that these two never had, and each entry only names a group the row below
 * does NOT spell (so the row always wins a group it owns — see C7's recipe):
 *  - `border-0` — the base's `border` is a 1px ring; with `h-8` it would make
 *    the row 34px and inset the label by 1px. `border-0` removes the width
 *    outright (the base's `border-transparent` alone keeps 28px→30px).
 *  - `justify-start` — the size centres content; these rows are labelled and
 *    read left-to-right (the label carries the `flex-1` that pushes any trailing
 *    element to the end — the chord `Kbd` chips that used to sit there are gone).
 *  - `transition-none` — the base fades hover colour over 150 ms; this band
 *    has never had a fade, and it stays as drawn.
 *  - `select-auto` — the base makes the label unselectable.
 *  - `whitespace-normal` — the base's `whitespace-nowrap` is a REAL repaint
 *    here, not a cosmetic one: the original row inherited `white-space: normal`
 *    from its container, so a label long enough for a narrow pane wrapped. The
 *    base would force it onto one line and overflow the 244px column.
 *  - `shrink` — the base's `shrink-0` is `flex-shrink: 0`. The parent is a
 *    `flex flex-col` box, so shrink applies to HEIGHT here, and a short pane
 *    would otherwise stop these two from compressing as they always have.
 *    `shrink` is `flex-shrink: 1`, i.e. the value they had before.
 *  - `[user-select:auto]` — the base's `select-none` makes the label
 *    unselectable. The two spellings are NOT interchangeable and the difference
 *    is which mechanism resolves it (measured against the built sheet and the
 *    real `cn()`): `select-auto` is the SAME tailwind-merge group as
 *    `select-none`, so naming it makes the merge DROP `select-none` — the merge
 *    decides. `[user-select:auto]` is an arbitrary property, a different group,
 *    so BOTH survive the merge and the CASCADE decides; `.select-none` sits at
 *    offset ~45.8k in the built sheet and `[user-select:auto]` is emitted after
 *    it (~45.9k), so this wins. Note `.select-auto` is emitted BEFORE
 *    `.select-none` (~45.7k) — so if the merge ever stopped dropping
 *    `select-none`, the plain `select-auto` spelling would lose the cascade and
 *    the label would go unselectable with nothing failing in jsdom.
 *
 * NO line-height negation is needed, and adding one would be dead code: the
 * base's `text-ui-base/relaxed` carries BOTH the size and `line-height: 1.625`,
 * and the row spells `text-ui-base` — measured, `cn("text-ui-base/relaxed",
 * "text-ui-base")` keeps only `text-ui-base`, i.e. the row's utility deletes
 * the base's whole compound, line-height included. So the row ends up with no
 * `line-height` declared at all and inherits preflight's
 * `html{line-height:1.5}` — exactly what it inherited before. (A
 * `leading-[1.5]` placed before the row is itself deleted by that same
 * `text-ui-base`, which is why it is absent rather than redundant.)
 *
 * NOT in the wall, because the row string spells it and comes LAST, so the row
 * already wins it: `hover:bg-surface-hover` (the ghost arm's `hover:bg-hover`
 * is a DIFFERENT colour in three palettes — default-dark and Dracula read 5%
 * against surface-hover's 10% — so this is exactly the conflict the recipe
 * exists for, and the row resolves it).
 *
 * The rest of the base is inert HERE, and the reason per token:
 *  - `bg-clip-padding` — no background is painted at rest;
 *  - `outline-none` — `base.css:53-57` already forces
 *    `outline: none !important` on every `:focus`/`:focus-visible`, in every
 *    browser and again under `forced-colors`;
 *  - `disabled:*` / `aria-invalid:*` / `aria-expanded:*` — none of these two
 *    is ever disabled, nothing sets `aria-invalid` on them, and none carries
 *    `aria-expanded`, so the arm's `aria-expanded:bg-hover` has no element to
 *    fire on;
 *  - `[&_svg]:pointer-events-none` — the handler is on the button, so the click
 *    is handled either way;
 *  - `[&_svg]:shrink-0` — the icons are fixed `size-4`;
 *  - `[&_svg:not([class*='size-'])]:size-3.5` — every icon here is created with
 *    an explicit `size-4`, so the `:not([class*=size-])` guard excludes all of
 *    them (this is the C2 chrome-bar trap, and it does not bite here);
 *  - `has-data-[icon=inline-*]:pr/pl` — no child carries `data-icon`
 *    (lucide-react v1.47's `createLucideIcon` sets no such attribute, and the two
 *    rows' only children are a lucide icon and a plain `<span>` label).
 */
const SIDEBAR_COMMAND_BUTTON =
  "border-0 justify-start transition-none whitespace-normal shrink [user-select:auto]";

/**
 * The box the sidebar command buttons drew, VERBATIM, before C7 routed
 * them through `<Button>`. It is the SECOND argument to `cn()` at every one of
 * the four sites, so it wins every tailwind-merge group it spells against
 * `Button`'s base and the `default` size — that ordering is what makes the swap
 * paint-neutral, and it is why this string is kept whole rather than folded
 * into the constant above. `hover:bg-surface-hover` is one of them: the ghost
 * arm's `hover:bg-hover` is a DIFFERENT colour in three palettes (default-dark and
 * Dracula read 5% where `--color-surface-hover` reads 10%), so letting the arm
 * win that group would repaint the hover fill.
 *
 * `h-8 w-full` is ALSO why the view doors can wear this and not the chrome
 * grammar: `chromeButton.test.ts`'s source gate reserves
 * `h-7 w-7 items-center justify-center` for `chromeButton.ts` alone.
 */
const PANE_COMMAND_ROW =
  "flex h-8 w-full items-center gap-2 rounded-lg px-2 text-ui-base hover:bg-surface-hover";


/** The row ids while NO **Space** is selected. A module-level constant rather
 *  than an inline `?? []`, so the array's IDENTITY is stable across renders in
 *  that case — see `rowIds`. */
const NO_SESSION_IDS: string[] = [];


export default function SpacesList({
  onOpenScratchpad,
  onOpenBoard,
  onOpenWorkflows,
  onReturnToWorkspace,
  currentView = "workspace",
  embedded = false,
}: {
  /** Open the per-Space **Scratchpad** (`App`'s `"scratchpad"` view). */
  onOpenScratchpad?: () => void;
  /** Open the **Task board** (`App`'s `"board"` view). OPTIONAL, and the optionality
   *  is load-bearing rather than convenient: the overwhelming majority of this pane's
   *  render sites in its two test files call bare `<SpacesList />` (`grep -rn
   *  'render(<SpacesList' src | grep -c 'SpacesList />'`, re-countable — it is a
   *  property of the test list, not a constant), and a required prop would break every
   *  one of them for a prop only `App` can answer. Absent means the button is a NO-OP
   *  rather than a crash.
   *
   *  The `= {}` default is what keeps those bare call sites legal.
   *
   *  THE PROPS BELOW SHARE THAT RULE, for the same reason: this pane's command
   *  surfaces are part of the app's view switcher, and only `App` knows which view is up. */
  onOpenBoard?: () => void;
  /** Open the **Workflows** canvas (`App`'s `"workflows"` view) — the graph view of
   *  the SAME per-Space column set the board paints.
   *
   *  OPTIONAL on the same rule as `onOpenBoard` above (the bare-`<SpacesList />`
   *  render sites), and absent means the door is a NO-OP rather than a crash.
   *
   *  IT IS A THIRD VIEW DOOR and not a variant of the Tasks one. Both name the
   *  board's columns; what differs is the SHAPE they show — a kanban of cards
   *  versus the chain those columns form (`auto`, each column's Skill, where the
   *  edges go, where a chain dead-ends). The GRAPH itself is read-only: every field
   *  it shows is edited by the settings panel beside it, which a node click opens.
   *  That panel is the one editor for the stage fields — the board's `Configure` door
   *  used to open a dialog of its own, and it now navigates here instead, so a second
   *  owner of the same eight fields does not exist. */
  onOpenWorkflows?: () => void;
  /** Leave the current view for the workspace. THE TOGGLE-OFF HALF of the view
   *  doors: clicking the door that is already pressed is how you exit
   *  the **Task board** or **Workflows**, and a **Session** row click calls it too. */
  onReturnToWorkspace?: () => void;
  /** Which view `App` is showing, so the view doors can render pressed and
   *  toggle off. Defaults to `"workspace"` — the state a bare render is in, and the
   *  one where no door is pressed. */
  currentView?: AppView;
  /** When `true` (inside `LeftSidebarShell`), renders the inner flex column
   *  without its own outer `<aside>` frame. Defaults to `false` so standalone
   *  renders keep the permanent `bg-frame` `<aside>`. */
  embedded?: boolean;
} = {}) {
  // THE COMMAND SURFACES ARE THE VIEW SWITCHER. The Settings door moved here from
  // the chrome bar's control cluster (`ChromeControls`, deleted): the pane is
  // permanent across every view since ADR 0094, so the door that opens a view
  // can also be the door that closes it, and the top-right of the window is left to
  // the window controls alone.
  const spaces = useSessions((s) => s.spaces);
  const sessions = useSessions((s) => s.sessions);
  const historySessions = useSessions((s) => s.historySessions);
  const archivedSessions = useSessions((s) => s.archivedSessions);
  const closeReasons = useSessions((s) => s.closeReasons);
  const sessionRecency = useSessions((s) => s.sessionRecency);
  // THE Task BADGE map (spec D3/D12): boot-fetched wholesale and replaced wholesale,
  // so the pane reads it ONCE and hands it DOWN to both row kinds — exactly the way
  // `sessionRecency` above is read once and handed down as `recencyMap`. A per-row
  // `useSessions((s) => s.taskNumbers[sessionId])` would be a SECOND way to reach a
  // pane-level map from a row, and the row's existing shape says which one stays.
  const taskNumbers = useSessions((s) => s.taskNumbers);
  // The boot order map (ADR 0075): the ONLY thing that lets a LIVE row keep its
  // slot. Read here because `spaceViewFor` needs it as an argument — the pane
  // does not otherwise care about position, and T04 renders `sessionIds`
  // straight through.
  const sessionOrder = useSessions((s) => s.sessionOrder);
  const activeSessionId = useSessions((s) => s.activeSessionId);
  const activeSpacePath = useSessions((s) => s.activeSpacePath);
  // WHY THE BOOT FAILURE IS A STORE FIELD AND NOT A PROP. This pane's prop type is
  // an inline object literal of six optional view-door callbacks, and adding a
  // seventh would mean every bare `<SpacesList />` render site in its test files
  // (the majority — the pane's own docblock counts them) still compiling only by
  // accident of optionality. The pane already reads `useSessions` / `useSubagents` /
  // `useTasks` directly, so a new store field reaches it with no prop change at all.
  const bootError = useAppBoot((s) => s.error);
  const openSession = useSessions((s) => s.openSession);
  const deleteSession = useSessions((s) => s.deleteSession);
  const subagentEntries = useSubagents((s) => s.entries);
  const selectedSubagentId = useSubagentSelection((s) => s.selectedSessionId);
  const hasSelectedSubagent =
    selectedSubagentId !== null && Boolean(subagentEntries[selectedSubagentId]);
  const subagentsByParent = useMemo(() => {
    const map = new Map<string, SubagentEntry[]>();
    for (const entry of Object.values(subagentEntries)) {
      if (entry.status !== "running") continue;
      const list = map.get(entry.parentSessionId);
      if (list) list.push(entry);
      else map.set(entry.parentSessionId, [entry]);
    }
    return map;
  }, [subagentEntries]);
  // THE new-session command (Task 2's store action). This pane no longer decides
  // what "no Space selected" means — the command does, and it routes that case to
  // the Open Space dialog itself. That is why every new-session surface
  // (the `Sessions` header's `+` and the root ⌘N
  // chord) is now the same one call and cannot drift apart.
  const startSessionInActiveSpace = useSessions(
    (s) => s.startSessionInActiveSpace,
  );

  // The `spaces` arrive in the MANUAL order (`list_spaces` reads the stored
  // order column), and `views = spaces.map(spaceViewFor)` INHERITS it — so the
  // tab strip and the sidebar's group order cannot disagree (spec §4). Nothing
  // here sorts, and no database column name belongs in this file.
  const views = useMemo(
    () =>
      spaces.map((s) =>
        // `{ recency }` only, on purpose: subscribing this pane to the whole
        // `messages` map would re-render the entire list on every streamed token
        // (the hazard this call site has always avoided, and still does — a ROW
        // subscribes to its own transcript, the LIST subscribes to none). The
        // boot recency map is the same SQL expression, so the close-reason
        // banner's Landing Session is decided on the same number, just read at
        // boot.
        spaceViewFor(s, sessions, historySessions, closeReasons, archivedSessions, {
          recency: sessionRecency,
        }, sessionOrder),
      ),
    [spaces, sessions, historySessions, closeReasons, archivedSessions, sessionRecency, sessionOrder],
  );
  // The ACTIVE SPACE's view — the ROW LIST's source (`sessionIds`, the rows
  // themselves and every row's Space name), NOT a new-session input any more.
  // `⌘N` used to branch on it (`undefined` → the
  // Open Space dialog); the store's `startSessionInActiveSpace` owns that
  // routing now, so this is pure derivation for the list.
  // `undefined` while no Space is selected (no Spaces yet, or the last one was
  // removed) — which is also why the list renders nothing.
  const activeView = views.find((v) => v.path === activeSpacePath);
  // Why the last new-session attempt failed (`null` when it did not fail) — the
  // sidebar's `New Session` `+` button's `title`, so a dead control says why. It
  // replaced the deleted `useStartNewConversation` hook's local `error` state: the
  // command lives in the store now, so its failure has to be readable from the
  // store too.
  const newSessionError = useSessions((s) => s.newSessionError);
  // NO ordering subscription here, on purpose (ADR 0075): the pane used to
  // subscribe to each row's last message stamp — as a primitive key, so
  // streaming would not re-sort it — purely so it could re-rank the rows for
  // display. The order now comes from the store (`sessionIds`) already settled,
  // so the pane reads NOTHING about activity for position. A ROW still
  // subscribes to its own transcript for its time label; that is per-row and
  // does not move a slot.
  // The ROW ids — a field read off the active view, not a second construction of
  // the same order (ADR 0075). The single-construction rule is what keeps the
  // DRAG and the ROWS in positional agreement: "the Nth draggable is the Nth
  // row", and two derivations of one order is two things that can drift. No
  // `useMemo`: this is a field read, and the module-level empty array keeps the
  // input identity stable while no Space is selected.
  const rowIds = activeView?.sessionIds ?? NO_SESSION_IDS;
  // The active Space's board columns (if already loaded by TasksBoard,
  // WorkflowsCanvas, or the silent refresh below): supplies the exact
  // left-to-right stage order and display labels for the sidebar's stage
  // separators.
  const boardColumns = useTasks((s) =>
    activeSpacePath ? s.boardsBySpace[activeSpacePath] : undefined,
  );
  const boardStages = useMemo(
    () =>
      boardColumns?.map((c) => ({ slug: c.stage.slug, label: c.stage.label })),
    [boardColumns],
  );
  const stageGroups = useMemo(
    () => groupSessionsByStage(rowIds, taskNumbers, boardStages),
    [rowIds, taskNumbers, boardStages],
  );
  const hasStagedSessions = useMemo(
    () => stageGroups.some((g) => g.slug !== null),
    [stageGroups],
  );
  // Load custom board stage labels/order silently ONLY when this Space already
  // has staged sessions (proving its board already exists, so `get_board` never
  // seeds stages for a Space that does not use the Task board — ADR 0090).
  useEffect(() => {
    if (activeSpacePath && boardColumns === undefined && hasStagedSessions) {
      void useTasks.getState().refresh(activeSpacePath);
    }
  }, [activeSpacePath, boardColumns, hasStagedSessions]);
  // Visual row order for drag-reorder: identical to `rowIds` when ungrouped, or
  // flattened stage-group order when stage dividers are visible so the Nth
  // draggable always matches the Nth rendered row.
  const orderedRowIds = useMemo(
    () =>
      stageGroups.length <= 1 && stageGroups[0]?.label === null
        ? rowIds
        : stageGroups.flatMap((g) => g.sessionIds),
    [stageGroups, rowIds],
  );
  // THE DRAG, over that SAME array. `orderedRowIds` matches the rendered row
  // sequence, so the gesture and the rows read ONE sequence and cannot disagree
  // about which row is which.
  const reorderSessions = useSessions((s) => s.reorderSessions);
  const handleReorder = useCallback(
    (ids: string[]) => void reorderSessions(ids),
    [reorderSessions],
  );
  const drag = useDragReorder({ ids: orderedRowIds, onReorder: handleReorder });

  // The session awaiting delete confirmation (the ONLY destructive
  // action in the sidebar — archive/unarchive are reversible and have
  // no confirm). `null` = no dialog. (The selector is unconditional and
  // returns stable references — `undefined` or the transcript array —
  // so Zustand does not re-render in a loop.)
  const [deleteTarget, setDeleteTarget] = useState<SessionInfo | null>(null);
  const deleteTargetMessages = useSessions(
    (s) => (deleteTarget ? s.messages[deleteTarget.sessionId] : undefined),
  );
  // The title comes from the LIVE row, not the frozen `deleteTarget` snapshot —
  // a title minted by the naming pass while this dialog is open must relabel it
  // (the snapshot would keep naming the session the way it looked at click time).
  // `sessionFieldOf` is a primitive selector over the one three-list walk, so
  // this does not fall foul of the fresh-object re-render rule (sessionLookup.ts).
  const deleteTargetStoredTitle = useSessions((s) =>
    sessionFieldOf(s, deleteTarget?.sessionId, "title"),
  );
  const deleteTargetTitle = deleteTarget
    ? titleFor(
        deleteTargetMessages,
        spaceNameFor(deleteTarget.cwd, spaces),
        deleteTargetStoredTitle ?? deleteTarget.title,
      )
    : "";

  // The ONE new-session closure, STABLE because `startSessionInActiveSpace` is a
  // store action (stable across renders) — the `Sessions` header's `+` calls it,
  // and so does the root ⌘N chord's handler, so the two renderings of the
  // command cannot drift
  // apart. It replaces the old pair, where `useStartNewConversation` returned a
  // FRESH object every render and so re-subscribed the pane's keydown listener on
  // every render; the listener is gone (it lives at `App` root now) and so is the
  // churn. There is no `Open Space` handler here any more: that command left the
  // sidebar, and the store routes the no-Space case to the dialog itself.
  const handleNewSession = useCallback(
    () => void startSessionInActiveSpace(),
    [startSessionInActiveSpace],
  );

  // THE ROW CLICK — open the Session, then leave whatever view is up.
  //
  // This is the second exit every view has (N1) and it REVERSES ADR 0094's D8,
  // which kept Settings open across a row click. That was coherent while the pane
  // merely COEXISTED with Settings; once these command surfaces ARE the view
  // switcher, "show me this Session" necessarily includes leaving the page that is
  // covering the transcript — a row that opened a Session you could not see was the
  // bug D8 traded away.
  //
  // The order mirrors the recipe `SessionsSection`'s Reopen already documents
  // (`addSpace → openSession → onReturnToWorkspace()`): open, then leave. Both
  // are synchronous store/`App` state updates, so the order is for consistency
  // with that documented recipe and NOT for correctness — either order lands on
  // the same paint.
  //
  // One wrapper, both row types: the live/stored rows and the **Archived** section
  // take it as `onOpen`, so the exit cannot exist on one and be missing from the
  // other. The hover actions inside a row (`Stop` / `Archive` / …) call their own
  // commands and never route through here, which is right — archiving a Session is
  // not a request to change the view.
  const openSessionAndReturn = useCallback(
    (sessionId: string) => {
      openSession(sessionId);
      useSubagentSelection.getState().select(null);
      onReturnToWorkspace?.();
    },
    [openSession, onReturnToWorkspace],
  );

  const openSubagentAndReturn = useCallback(
    (entry: SubagentEntry) => {
      if (activeSessionId !== entry.parentSessionId) {
        openSession(entry.parentSessionId);
      }
      useSubagentSelection.getState().select(entry.sessionId);
      onReturnToWorkspace?.();
    },
    [activeSessionId, openSession, onReturnToWorkspace],
  );


  // The ⌘N / ⌘O chord lives in `useAppShortcuts`, mounted at `App` root — NOT
  // here. It sat in this component while, and this pane is inside the
  // `view === "settings"` ternary's else-branch, so the Settings page unmounted
  // the listener and both chords stopped existing there. `App.test.tsx` pins the
  // chord from that view, and `useAppShortcuts.test.ts` owns the guard cases.

  const content = (
    <>
      <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-col gap-1 px-3 pt-2 pb-1">
        <Button
          type="button"
          variant="ghost"
          size="default"
          aria-pressed={currentView === "scratchpad"}
          onClick={() =>
            currentView === "scratchpad"
              ? onReturnToWorkspace?.()
              : onOpenScratchpad?.()
          }
          className={cn(
            SIDEBAR_COMMAND_BUTTON,
            PANE_COMMAND_ROW,
            currentView === "scratchpad" && "bg-selected",
          )}
        >
          <NotebookPenIcon className="size-4" />
          <span className="flex-1 text-left">Scratchpad</span>
        </Button>
        {/* The **Workflows** canvas's door, FIRST in the row and therefore ABOVE
            `Tasks` — the owner's placement, and the reason this box now holds two
            doors rather than one. The order is a claim about discovery: the graph is
            the thing a person cannot see on a kanban (which columns are automatic,
            where the chain dead-ends), so it is the first thing the pane offers, and
            `Tasks` — the surface it describes — follows it.

            The SAME recipe and the SAME two halves as `Tasks` below it, verbatim:
            it is a COMMAND button and NOT a section header (the canvas is one
            surface, not a list of rows, so it owns no chevron, no count and no
            list), it is pressed while ITS OWN view is up, and clicking the pressed
            door leaves it. The guard is on the door's OWN view and not on
            `currentView === "workspace"`, so board → Workflows is one click rather
            than a trip back through the chat. `WorkflowIcon` is lucide's
            branching-flow glyph, which is the shape of what the canvas draws — an
            edge from one column to the next — rather than a generic settings gear. */}
        <Button
          type="button"
          variant="ghost"
          size="default"
          aria-pressed={currentView === "workflows"}
          onClick={() =>
            currentView === "workflows"
              ? onReturnToWorkspace?.()
              : onOpenWorkflows?.()
          }
          className={cn(
            SIDEBAR_COMMAND_BUTTON,
            PANE_COMMAND_ROW,
            currentView === "workflows" && "bg-selected",
          )}
        >
          <WorkflowIcon className="size-4" />
          <span className="flex-1 text-left">Workflows</span>
        </Button>
        {/* The Task board's door, and the SECOND of the two commands ABOVE the list
            (D2): the pane reads the workflow, then the tasks, then the sessions. It
            joined the labelled commands after **Agents** (spec §3) and was later
            moved to the front — the board is where work starts, and a door below
            three others is a door nobody finds. It no longer sits alone in this box:
            the **Workflows** door joined it ABOVE, on the owner's instruction, and
            the other three remain BELOW the scroller (D1), so the adjacency the
            original order defended (Settings next to Tasks, the two modal commands
            together) is still gone entirely. Nothing reads neighbours — see the
            band's comment for what the KIND split still carries.
            It is a COMMAND button and NOT a section header like
            `Sessions`, because a board is one surface rather than a list of rows —
            so it takes the shared recipe verbatim and owns no chevron, no count and
            no list. `ListTodoIcon` is lucide's kanban glyph for a list of work
            items; the label is the word a person says.

            The same two halves as **Settings**: pressed while the board is up, and
            clicking the pressed door leaves it. The guard is on the door's OWN view
            and not on `currentView === "workspace"`, so board → Settings is one
            click rather than a trip back through the workspace. */}
        <Button
          type="button"
          variant="ghost"
          size="default"
          aria-pressed={currentView === "board"}
          onClick={() =>
            currentView === "board" ? onReturnToWorkspace?.() : onOpenBoard?.()
          }
          className={cn(
            SIDEBAR_COMMAND_BUTTON,
            PANE_COMMAND_ROW,
            currentView === "board" && "bg-selected",
          )}
        >
          <ListTodoIcon className="size-4" />
          <span className="flex-1 text-left">Tasks</span>
        </Button>
      </div>
      {/* The Sessions header: the label + the `New Session` `+` (right-aligned,
          next to the word `Sessions`). This replaces the `...` menu that used to
          sit here — the menu held exactly ONE item (`New Session in this Space`),
          so the affordance was a two-step gesture to reach one command. It is the
          same store action through the same closure the root ⌘N chord calls, so the
          no-Space dialog fallback comes from the store and is not re-decided here. */}
      <div className="flex items-center justify-between px-3 py-1.5">
        <span className="pl-2 text-ui-sm font-medium text-foreground-subtlest">
          Sessions
        </span>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          aria-label="New Session"
          title={newSessionError ?? "New Session  ⌘N"}
          onClick={handleNewSession}
          className="text-foreground-subtle hover:bg-surface-hover hover:text-foreground"
        >
          <PlusIcon className="size-4" />
        </Button>
      </div>
      {/* The list scroller (inside the content region above — the region is the
          flex column, this is the part that scrolls). */}
      {/* THE RAIL. `px-3` matches the Tasks row's `p-3` and the command band's
          `px-3`, and it is what gives a row's `bg-selected` pill a symmetric inset:
          this box used to carry NO horizontal padding, so an active row's pill ran
          edge-to-edge across the full 260px while every other row in the pane sat
          12px in. The rows' own `pl-2` is measured from HERE, so this value and that
          one are one decision — see the pin that resolves both to pixels. */}
      <div className="flex-1 overflow-y-auto px-3">
        {/* THE THIRD ARM, and it exists because the arm below it is an AFFIRMATIVE
            FALSE. `views` is `spaces.map(…)`, so `views.length === 0` says only
            "the store holds no Spaces" — it has no loading term and no error term,
            so after a rejected boot it rendered `No spaces yet. Open a folder to get
            started.` about a database that has Spaces in it. `TasksBoard.tsx` draws
            the same distinction and says why: "Loaded-but-empty is NOT the same
            state as never-loaded".
            The reason an error line is NOT rendered here too is that
            `BootErrorBanner` already renders one at `App`'s root, and
            `IpcErrorLine`'s header forbids a second one in a tree — a
            `getByRole("alert")` would start throwing on multiple matches. So this
            arm carries the LABELLED sentence and the retry lives one level up, where
            the announcement is. It is keyed on `useAppBoot.error`, which is why no
            prop changed: this pane already reads its data from stores directly. */}
        {bootError !== null ? (
          <EmptyListLine className="px-0">
            The Space list could not be loaded.
          </EmptyListLine>
        ) : views.length === 0 ? (
          // `px-0` because the scroller now owns the pane's 12px rail: the base's
          // `p-3` would otherwise sum to 24px and hang the sentence twice as deep
          // as the rows it replaces. `px-0` BEATS `p-3` — `.px-0` ships after
          // `.p-3` in `dist/assets/*.css`, and `cn()` keeps both rather than
          // merging them away (measured through the real `cn()`). `py-3` survives,
          // so the vertical inset is unchanged.
          <EmptyListLine className="px-0">
            No spaces yet. Open a folder to get started.
          </EmptyListLine>
        ) : null}
        {/* The ACTIVE space's sessions (the Spaces are the top TABS —
            the sidebar is sessions-only: no group headers, no folder
            icons, no `+`, no trust shield, no collapse chevrons — the
            list just scrolls). The rows render the MANUAL order: ONE
            sequence spanning live and stored (`activeView.sessionIds`),
            with no group headers — a row's live-ness stays visible as its
            `SessionStatusMark`, never as its position. The row's time is the
            ONE recency number (`recencyOf`: its last message, else the boot
            map's stamp), and it is deliberately DECOUPLED from its slot
            (pinned by "updates a row's relative time while its POSITION stays
            frozen").

            A ROW IS THE DROP TARGET (spec §Drag mechanics): `drag.dragProps(id)`
            rides through `SessionListRow` into `RowButton`'s `...rest`, and the
            row under the pointer wears the ONE edge class the hook's `overEdge`
            names. The target test is `drag.overId === id`, NOT `overEdge` alone —
            the hook keeps the two as separate answers precisely so a call site
            cannot paint the current edge on every row. Nothing here computes an
            index, and nothing here sorts.

            `onOpen` IS THE WRAPPER (open, then leave the view) and `active` is
            GATED by `currentView` (N1): while a peer view's door is pressed the
            pane is not "where you are", so no row may wear the selection fill.
            The store's `activeSessionId` is untouched — dimming the RENDER, not
            the fact — so toggling the door off brings the mark straight back. One
            visible consequence, and it is intended: the row's `SessionStatusMark`
            takes brighter ink on the active row, so its ink dims along with the
            fill. */}
        {activeView && (
          <div className="flex flex-col gap-0.5">
            {stageGroups.map((group, groupIndex) => (
              <div
                key={group.slug ?? "__general__"}
                className="flex flex-col gap-0.5"
              >
                {group.label !== null && (
                  <div
                    data-testid="session-stage-divider"
                    data-stage={group.slug ?? "general"}
                    className={cn(
                      "flex items-center gap-2 px-2 pb-1",
                      groupIndex === 0 ? "pt-1" : "pt-2.5",
                    )}
                  >
                    <MutedCaption className="shrink-0 font-medium tracking-wide">
                      {group.label}
                    </MutedCaption>
                    <span className="h-px flex-1 bg-border" aria-hidden />
                  </div>
                )}
                {group.sessionIds.map((id) => {
                  const childSubagents = subagentsByParent.get(id);
                  return (
                    <div key={id} className="flex flex-col gap-0.5">
                      <SessionRow
                        sessionId={id}
                        spaceName={
                          activeView.title !== ""
                            ? activeView.title
                            : activeView.path
                        }
                        active={
                          currentView === "workspace" &&
                          activeSessionId === id &&
                          !hasSelectedSubagent
                        }
                        onOpen={openSessionAndReturn}
                        drag={drag.dragProps(id)}
                        dropEdge={drag.overId === id ? drag.overEdge : null}
                        recencyMap={sessionRecency}
                        badgeMap={taskNumbers}
                      />
                      {childSubagents && childSubagents.length > 0 && (
                        <div
                          data-testid={`subagent-children-${id}`}
                          className="flex flex-col gap-0.5 pl-5 py-0.5"
                        >
                          {childSubagents.map((child) => (
                            <SubagentSessionRow
                              key={child.sessionId}
                              entry={child}
                              active={
                                currentView === "workspace" &&
                                selectedSubagentId === child.sessionId
                              }
                              onSelect={openSubagentAndReturn}
                            />
                          ))}
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            ))}
          </div>
        )}
        {/* The **Archived** section reaches the same two rules through the OTHER
            pair of sites, and deliberately not the same TECHNIQUE: its rows gate
            on the `activeSessionId` this call site hands it (`null` while a peer
            view is pressed — `null` is already in that prop's type union, so no
            new prop is needed) rather than on an `active` ternary of their own,
            and its `onOpen` is the same wrapper. The shared `activeSessionId`
            variable is never nulled — other code reads it. */}
        <ArchivedSection
          activeSessionId={currentView === "workspace" ? activeSessionId : null}
          onOpen={openSessionAndReturn}
          onDelete={setDeleteTarget}
          badgeMap={taskNumbers}
        />
      </div>
      </div>
      {/* NO Open Space dialog here: the render site is `App` root. Skills and
          Agents moved to the composer mention triggers and Settings → Agents;
          only the session delete-confirm dialog lives here. */}
      {deleteTarget && (
        <DeleteSessionDialog
          title={deleteTargetTitle}
          onConfirm={() => {
            // The store's `deleteSession` removes the id from ALL lists
            // (live / stored / archived + messages + activeSessionId). The
            // dialog closes on success AND on failure (a stuck-open dialog
            // is worse); a failure is logged (no unhandled rejection).
            deleteSession(deleteTarget.sessionId)
              .then(() => setDeleteTarget(null))
              .catch((err) => {
                console.error("Failed to delete session:", err);
                setDeleteTarget(null);
              });
          }}
          onClose={() => setDeleteTarget(null)}
        />
      )}
    </>
  );

  if (embedded) {
    return content;
  }

  return (
    <aside
      style={{ width: LEFT_PANE_WIDTH }}
      className="relative flex shrink-0 flex-col overflow-hidden bg-frame"
    >
      {content}
    </aside>
  );
}
