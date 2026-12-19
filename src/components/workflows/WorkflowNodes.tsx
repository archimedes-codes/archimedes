import { Handle, Position, type NodeProps } from "@xyflow/react";
import type { CSSProperties, KeyboardEvent, MouseEvent, ReactElement } from "react";
import {
  CornerDownRightIcon,
  SettingsIcon,
  SparklesIcon,
  Trash2Icon,
  ZapIcon,
} from "lucide-react";

import { ARCHIVE_STAGE_SLUG } from "../../lib/archiveStage";
import { MutedCaption } from "../MutedCaption";
import { cn } from "../lib/utils";
import { ACTION_NODE_TYPE, WorkflowActionNode } from "./WorkflowActionNode";
import {
  MISSING_NODE_TYPE,
  NODE_HEIGHT,
  NODE_WIDTH,
  STAGE_NODE_TYPE,
  type WorkflowMissingFlowNode,
  type WorkflowStageFlowNode,
} from "./workflowGraphLayout";

/**
 * The canvas's TWO node components, and why they are one file: both are presentational
 * boxes with no store, no fetch and no dialog of their own, and the pair is registered
 * into one `nodeTypes` object the canvas hands to `<ReactFlow>`. Splitting them into
 * two files would put the pair on opposite sides of a module boundary that the
 * registration crosses anyway.
 *
 * ## NEITHER NODE HOSTS AN INPUT, AND THAT IS WHY EITHER CAN BE DRAGGABLE
 *
 * `draggable` inherits to children — the hazard `TaskCard.tsx` records for a card, the
 * one `TasksBoard` cites as the reason stage editing lives behind its `Configure` door
 * rather than on a column header, and the one the settings panel's header repeats for
 * its two text fields. A drag surface that hosts a text input is that defect: the caret
 * and the drag handler are both answering the same mousedown, and the drag wins.
 *
 * These nodes host NO input. There is no label field, no Skill picker, no extra-prompt
 * `<textarea>`, no Auto switch and no destination editor on a node — every one of those
 * eight fields is edited by the settings panel (`NodeSettingsPanel.tsx`), which the
 * canvas opens on a node click. That decision is what makes a draggable node legal here
 * at all, and it is the reason the canvas ships no second form. A future executor
 * tempted to put a field on a node is re-opening that defect; the answer is the panel.
 *
 * The one interactive element a node does hold is a `<button>`, and a button is not the
 * hazard above: nothing types into it, and its activation is a click like any other
 * click on the node — the same handler, the same dialog. It is a `<button>` rather than
 * a `<div role="button">` precisely so it needs NO key handler: a native button
 * activates on Enter and Space on its own, so the `ChecklistPanel` precedent (a
 * non-native control spelling those two keys plus `preventDefault` by hand) is not
 * wanted here — copying it would be re-implementing the platform.
 *
 * ## The badges are the column's REAL state, read off the row
 *
 * Nothing here derives or guesses. `onEnterSkill`, `auto` and `promptPrefix` arrive on
 * the `StageDto` the board already paints, and the dead-end marker arrives as a
 * computed boolean from the layout (it is "this column produced no edge", which is a
 * graph fact and not a column fact). An absent Skill renders NOTHING rather than a
 * placeholder: a badge that says "no Skill" on every column of a board that predates
 * the feature would be noise wearing the same weight as the signal.
 */

/** The shared box's CLASSES. Its SIZE is not here — see `NODE_BOX_STYLE`.
 *
 *  `nodrag` is xyflow's own escape hatch and is deliberately NOT on the button: the
 *  button lives inside the drag surface and a click that never moved is a click, which
 *  is the behaviour we want to keep.
 *
 *  The seam is `border-card-border` and NOT `border-border`, because this box is a CARD
 *  and every other card in the app spells it that way (`ui/card.tsx`, `TaskCard.tsx`).
 *  `--color-border` is the app-wide divider — inputs, popovers, tabs — and ADR 0096's
 *  issue-#173 amendment says the resting card seam is the card token precisely so a card
 *  does not wear the loud rule: on Dracula the two are 2.51 and 1.34 against this surface,
 *  and in Ayu light / Catppuccin light / Rosé Pine light the `border-border` outline
 *  measures 3.5–4.2 against a fill step of ~1.1, i.e. the outline dominates the elevation
 *  it is meant to be signalling. */
const NODE_BOX =
  "flex flex-col justify-between rounded-2xl border border-card-border bg-card p-3 text-left shadow-sm transition-colors hover:border-border-hover";

/** The shared box's SIZE, and the reason it is inline rather than a class.
 *
 *  `workflowGraphLayout.ts` tells dagre that every node occupies `NODE_WIDTH` ×
 *  `NODE_HEIGHT`, and dagre's rank separation is measured between THOSE boxes — so the
 *  element has to be exactly that, or a long label pushes the node past the rank beside
 *  it and the layout's stated invariant is simply false. It cannot be a Tailwind
 *  `w-[240px]`/`h-[104]` pair, because that spells the two numbers a second time and
 *  lets them drift from the constants; and `w-full`/`h-full` does not pin anything at
 *  all: xyflow's node wrapper is `position: absolute` with no width of its own, so
 *  `w-full` resolves against a shrink-to-fit parent, the box sizes to max-content, the
 *  label's `truncate` never engages, and a label over ~28 characters overruns the 240
 *  the layout reserved. Importing the constants and writing them inline is what keeps
 *  the two answers from drifting, and `WorkflowsCanvas.test.tsx` reads the inline style
 *  so a restyle reddens. */
const NODE_BOX_STYLE: CSSProperties = { width: NODE_WIDTH, height: NODE_HEIGHT };

/** The three `<Handle>` props that make a handle an ANCHOR and not a CONTROL, for one
 *  node's `isConnectable`. Spread onto every handle on both node types — see
 *  `WorkflowStageNode`'s header for why one prop is not the whole decision. */
const handleAnchorProps = (isConnectable: boolean) => ({
  isConnectable,
  isConnectableStart: isConnectable,
  isConnectableEnd: isConnectable,
});

/** One badge's GEOMETRY. The caption pair it used to carry is NOT here: the
 *  `mutedCaption.test.ts` census refuses a second file spelling
 *  `text-ui-xs text-foreground-subtlest`, and its stated reading of an offender is
 *  "this file should have rendered a `MutedCaption` instead" — which is exactly right
 *  here, so the component owns the pair and this constant owns only the chip's box.
 *  A badge's `title` carries the meaning a glyph alone does not. */
const BADGE =
  "inline-flex items-center gap-1 rounded-full border border-card-border px-2 py-0.5";

/** One column of the workflow, as a node.
 *
 *  The whole body is the `<button>` described above, and it carries NO `onClick` of its
 *  own: the click bubbles to xyflow's node wrapper, which calls `onNodeClick`, which is
 *  where the canvas selects the column and the settings panel opens. Two handlers on one
 *  gesture would be two owners of "open the settings for this column", and the wrapper's
 *  is the one xyflow documents.
 *
 *  `isConnectable` is a PROP and not a global. `nodesConnectable` on `<ReactFlow>` lands
 *  on the node component as `isConnectable`; it does NOT reach a `<Handle>`, whose own
 *  default is `true`. A node component that ignores the prop therefore ships connectable
 *  handles — the hover ring, `pointer-events: all`, the whole control — on a canvas that
 *  has no drag-to-connect, which is the single most common `@xyflow/react` surprise.
 *
 *  Forwarding that ONE prop is NOT enough, which is why all three appear on every handle
 *  below. `<Handle>` reads three, each defaulting to `true` on its own: `isConnectable`
 *  (the `connectable` class), `isConnectableStart` (the `connectablestart` class AND the
 *  gate on the pointer-down that starts a connection) and `isConnectableEnd` (the
 *  `connectableend` class and whether the handle counts as a target for a connection in
 *  flight); the `connectionindicator` hover ring is a function of all three. Measured on
 *  the installed @xyflow/react@13.0.3: with only `isConnectable` forwarded, the handles
 *  still carry `connectablestart`/`connectableend`. One canvas-level decision, three
 *  props — and `WorkflowsCanvas.test.tsx` pins each class individually. */
export function WorkflowStageNode({
  data,
  isConnectable,
  selected,
}: NodeProps<WorkflowStageFlowNode>): ReactElement {
  const {
    slug,
    label,
    onEnterSkill,
    auto,
    hasV2Edges,
    promptPrefix,
    taskCount,
    deadEnd,
    nextLabels,
    onOpenSettings,
    onDelete,
  } = data;

  const isArchive = slug === ARCHIVE_STAGE_SLUG;
  const showDeadEndWarning = deadEnd && !isArchive;
  const showDelete = Boolean(onDelete) && !isArchive;

  const handleCogClick = (e: MouseEvent<HTMLButtonElement>) => {
    e.stopPropagation();
    onOpenSettings?.(slug);
  };
  const handleDeleteClick = (e: MouseEvent<HTMLButtonElement>) => {
    e.stopPropagation();
    onDelete?.(slug);
  };
  // THE KEYBOARD ROUTE INTO THE PANEL. Selecting a node used to be opening it — one
  // gesture, one affordance, on the node's own `<button>` — and moving the write onto
  // the cog left the node's Enter doing nothing at all while the cog itself stayed out
  // of the tab order (`tabIndex={-1}`, to keep a node at ONE tab stop). Keyboard users
  // therefore had NO route to a column's settings.
  //
  // Enter on an already-selected node opens the panel, and it stops the event so
  // xyflow's own selection handling does not run twice for one press. The cog stays
  // pointer-only ON PURPOSE: it is inside the same node box, so putting it in the tab
  // order would spend a second stop per column inside one card — the two-stops-per-node
  // defect `WorkflowsCanvas.test.tsx`'s "makes a node exactly ONE tab stop" refuses.
  const handleNodeKeyDown = (e: KeyboardEvent<HTMLButtonElement>): void => {
    if (e.key !== "Enter" || !selected || !onOpenSettings) return;
    e.stopPropagation();
    onOpenSettings(slug);
  };
  return (
    <div
      className="group relative"
      data-testid={`workflow-node-${slug}`}
    >
      {/* The two handles are xyflow's anchor points, not controls. An edge needs
          somewhere to land and a node without one renders no edge at all, so they exist;
          `isConnectable` is what keeps them anchors and not controls. */}
      <Handle
        type="target"
        position={Position.Left}
        className="!size-2.5 !border-2"
        {...handleAnchorProps(isConnectable)}
      />
      <button
        type="button"
        style={NODE_BOX_STYLE}
        className={cn(
          NODE_BOX,
          showDeadEndWarning && "border-warning",
          selected && "border-brand ring-2 ring-brand/25",
        )}
        onKeyDown={handleNodeKeyDown}
        // The accessible name says what the badges say visually, in the order a person
        // reads them, and includes the destinations — a node's outgoing edges are
        // invisible to anything that is not the picture.
        aria-label={`Column ${label}. ${auto ? "Auto-advance on. " : ""}${
          onEnterSkill === null ? "No skill. " : `Skill ${onEnterSkill}. `
        }${
          promptPrefix === null ? "" : "Has an extra prompt. "
        }${taskCount === 0 ? "No cards. " : `${taskCount} cards. `}${
          deadEnd
            ? "Leads nowhere — the chain stops here."
            : `Leads to ${nextLabels.join(", ")}.`
        }`}
      >
        <span className="flex w-full items-center gap-2">
          <span
            aria-hidden
            className={cn(
              "size-2 shrink-0 rounded-full",
              showDeadEndWarning
                ? "bg-warning"
                : auto
                  ? "bg-brand"
                  : "bg-foreground-subtlest/60",
            )}
          />
          <span className="min-w-0 flex-1 truncate text-ui-base font-medium">
            {label}
          </span>
          <MutedCaption className="shrink-0 rounded-full bg-background px-2 py-0.5 font-mono tabular-nums text-foreground-subtle">
            {taskCount}
          </MutedCaption>
        </span>
        <span className="flex w-full flex-wrap items-center gap-1">
          {/* The amber carries the MEANING and the fill carries the amber; the WORDS stay
           *  readable ink. This is the app's own split for a tinted state — see
           *  `SessionStalledBanner` / `NewSessionErrorBanner`, both `border-warning
           *  bg-warning/10` over normal text — and `docs/css-theme-tokens.md` states it
           *  outright: status text keeps the bright hues while the functional palette
           *  drives fills and borders. `text-warning` as 12px TEXT is the worst token in
           *  five of the six light readings (Everforest light 2.12, Rosé Pine light 2.16,
           *  Catppuccin light 2.31), and it is the live defect the board's own card T20
           *  records ("Light accent is illegible as text in every palette that ships a
           *  light reading"). The hue is not the problem and is not changed. */}
          {auto && !hasV2Edges && (
            <MutedCaption
              className={cn(BADGE, "border-warning/60 bg-warning/10 text-foreground")}
              title="A card launched on this column advances itself when its Session settles"
              data-testid={`workflow-node-auto-${slug}`}
            >
              <ZapIcon className="size-3" />
              Auto
            </MutedCaption>
          )}
          {onEnterSkill !== null && (
            <MutedCaption
              className={BADGE}
              title="The Skill a Session started from this column loads"
              data-testid={`workflow-node-skill-${slug}`}
            >
              <SparklesIcon className="size-3" />
              {onEnterSkill}
            </MutedCaption>
          )}
          {promptPrefix !== null && (
            <MutedCaption
              // The badge is a MARKER and not the text: a column's extra prompt can be
              // a paragraph, and a paragraph on a node would decide the node's height,
              // which the layout does not know about. The full text is in the panel.
              className={BADGE}
              title="This column prepends an extra prompt before its Skill"
              data-testid={`workflow-node-prompt-${slug}`}
            >
              Extra prompt
            </MutedCaption>
          )}
          {showDeadEndWarning && (
            <MutedCaption
              className={cn(
                BADGE,
                "border-warning/60 bg-warning/10 text-foreground",
              )}
              title="No destination: a card that lands here stays here"
              data-testid={`workflow-node-dead-end-${slug}`}
            >
              <CornerDownRightIcon className="size-3" />
              Leads nowhere
            </MutedCaption>
          )}
        </span>
      </button>
      {!isArchive && (
        <Handle
          type="source"
          position={Position.Right}
          className="!size-2.5 !border-2"
          {...handleAnchorProps(isConnectable)}
        />
      )}
      {(onOpenSettings || showDelete) && (
        <div
          className={cn(
            "nodrag nopan absolute -top-3 right-2 z-20 flex items-center gap-0.5 rounded-full border border-card-border bg-card/95 p-0.5 shadow-md transition-opacity",
            selected
              ? "opacity-100"
              : "opacity-0 group-hover:opacity-100 focus-within:opacity-100",
          )}
        >
          {onOpenSettings && (
            <button
              type="button"
              tabIndex={-1}
              onClick={handleCogClick}
              aria-label={`Configure ${label}`}
              title={`Configure ${label}`}
              data-testid={`workflow-node-cog-${slug}`}
              className="inline-flex size-6 items-center justify-center rounded-full text-foreground-subtle transition-colors hover:bg-surface-hover hover:text-brand"
            >
              <SettingsIcon className="size-3.5" />
            </button>
          )}
          {showDelete && (
            <button
              type="button"
              tabIndex={-1}
              onClick={handleDeleteClick}
              aria-label={`Delete ${label}`}
              title={
                taskCount > 0
                  ? `Delete ${label} (${taskCount} cards — opens relocation)`
                  : `Delete ${label}`
              }
              data-testid={`workflow-node-delete-${slug}`}
              className="inline-flex size-6 items-center justify-center rounded-full text-foreground-subtle transition-colors hover:bg-destructive/15 hover:text-destructive"
            >
              <Trash2Icon className="size-3.5" />
            </button>
          )}
        </div>
      )}
    </div>
  );
}

/** An edge's target that the loaded slice cannot name.
 *
 *  Deliberately NOT a `WorkflowStageNode` with empty fields: a column that is not in the
 *  read has no label, no Skill and no auto flag, and printing those three as absent
 *  would claim the canvas knows the column is unconfigured when all it knows is that it
 *  cannot see the row. So this node says one thing — the slug, and that it is missing.
 */
export function WorkflowMissingNode({
  data,
  isConnectable,
}: NodeProps<WorkflowMissingFlowNode>): ReactElement {
  const { slug } = data;
  return (
    <div
      className="rounded-2xl border border-dashed border-warning/60 bg-warning/10 px-3 py-2 text-ui-sm text-foreground"
      style={NODE_BOX_STYLE}
      data-testid={`workflow-node-missing-${slug}`}
      // Not a `<button>`: there is nothing to open. A destination with no column has no
      // row for the settings panel to edit, and a control that opens nothing is the
      // dead-button shape this repo refuses.
      aria-label={`Destination "${slug}" is not a column of this board`}
    >
      <span className="block truncate">{slug}</span>
      <MutedCaption as="span" className="mt-1 block">
        No such column
      </MutedCaption>
      <Handle
        type="target"
        position={Position.Left}
        {...handleAnchorProps(isConnectable)}
      />
    </div>
  );
}

/** The registry `<ReactFlow>` matches a node's `type` against.
 *
 *  Module scope, and it must stay there: xyflow documents that a `nodeTypes` object
 *  rebuilt on every render remounts every node, which on a live board would drop the
 *  pan/zoom state on each store write. */
export const workflowNodeTypes = {
  [STAGE_NODE_TYPE]: WorkflowStageNode,
  [MISSING_NODE_TYPE]: WorkflowMissingNode,
  [ACTION_NODE_TYPE]: WorkflowActionNode,
};
