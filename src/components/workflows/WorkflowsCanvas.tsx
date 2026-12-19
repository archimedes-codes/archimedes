import {
  type DragEvent,
  type KeyboardEvent,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { RepeatIcon, SquareIcon } from "lucide-react";
import {
  Background,
  BackgroundVariant,
  Controls,
  MarkerType,
  Panel,
  ReactFlow,
  useEdgesState,
  useNodesState,
  type Connection,
  type DefaultEdgeOptions,
  type Edge,
  type FitViewOptions,
  type OnConnectEnd,
  type ReactFlowInstance,
} from "@xyflow/react";
// NO `@xyflow/react/dist/style.css` import here, and do not add one. `src/index.css`
// owns that sheet and its cascade position (its comment argues the placement against the
// palette blocks); this component needs only the CLASS NAMES, which the global sheet
// supplies. The local copy used to sit on this line, Vite deduped it so nothing broke, and
// it made the stylesheet look duplicated to the next reader — who would then delete the
// `index.css` line and silently move the sheet after the palette imports.

import { EmptyListLine } from "../EmptyListLine";
import { IpcErrorLine } from "../IpcErrorLine";
import { Button } from "../ui/button";
import { Spinner } from "../ui/spinner";
import { workflowNodeTypes } from "./WorkflowNodes";
import { NodeSettingsPanel } from "./NodeSettingsPanel";
import { WorkflowQuickAddPopover } from "./WorkflowQuickAddPopover";
import {
  connectQuickAddStage,
  createQuickAddStage,
  createWorkflowActionNode,
  syncStageOrderFromWorkflow,
  type QuickAddState,
} from "./workflowQuickAddActions";
import {
  DOCK_DRAG_MIME,
  WorkflowBottomDock,
  type DockNodeKind,
} from "./WorkflowBottomDock";
import { workflowEdgeTypes, type WorkflowRuleEdgeData } from "./WorkflowRuleEdge";
import { ACTION_NODE_TYPE } from "./WorkflowActionNode";
import {
  layoutWorkflowGraph,
  storedPositionOf,
  type WorkflowFlowNode,
} from "./workflowGraphLayout";
import {
  canConnectStages,
  nextOutcomesAfterConnect,
  nextSlugsAfterConnect,
} from "../../lib/workflowEdgeWrite";
import { useMentionCatalogs } from "../../hooks/useMentionCatalogs";
import { useSessions } from "../../store/sessions";
import { useTasks } from "../../store/tasks";
import { useWorkflowGraph } from "../../store/workflowGraph";
import { useTaskBoardAutoRefresh } from "../../hooks/useTaskBoardAutoRefresh";

/**
 * The **Workflows editor** — the graph the Task board's columns form, which is what
 * `App`'s `"workflows"` view renders in place of the chat column and the Side pane.
 *
 * ---------------------------------------------------------------------------
 * IT IS AN EDITOR, AND THIS HEADER USED TO ARGUE THAT IT WAS NOT
 * ---------------------------------------------------------------------------
 *
 * The page this replaced was titled "IT IS READ-ONLY, AND THAT IS A DECISION AND NOT AN
 * OMISSION", and every sentence under it was a reason not to put a control on the
 * canvas: a second editor would be a second owner of the same eight fields, a drag needs
 * a keyboard route the repo does not have, and positions could not persist because no
 * column existed to hold them. Three things happened since, and they took the argument
 * one at a time:
 *
 *  - `NodeSettingsPanel.tsx` became the **sole owner** of those eight fields (the dialog
 *    this header pointed at is being retired by the next task), so the panel beside the
 *    graph is not a second owner — it is the only one;
 *  - `stages` gained `position_x` / `position_y`, so a dragged node has somewhere to
 *    live;
 *  - and `NodeDestinations` inside the panel turned the destination write into a
 *    `Select` and a keyboard, which is the answer the header said it needed before it
 *    would allow a drag.
 *
 * What is left is the editor. The rest of this file says what each surface owns.
 *
 * ---------------------------------------------------------------------------
 * SELECTION IS XYFLOW'S, AND THE PANEL READS IT
 * ---------------------------------------------------------------------------
 *
 * The canvas keeps NO notion of "the selected node" of its own beyond a copy of what
 * xyflow reports through `onSelectionChange`, and that copy is write-only in one
 * direction: it is never handed back to decide what is highlighted. Two owners of "what
 * is selected" is how a panel and a picture disagree about the same click.
 *
 * So the panel's `stageSlug` is `selectedNodes[0]?.id ?? null`, and the two modes fall
 * out of it: a node's slug → the node's settings; nothing selected → the workflow's own
 * settings, which is what clicking empty canvas is FOR (`resetSelectedElements` runs on
 * a pane click inside xyflow; the canvas adds no handler to compete with it). A ghost
 * node's id is a slug the slice cannot name, and the panel says so instead of changing
 * subject — its third arm.
 *
 * The re-derivation effect below PRESERVES the selection when it rebuilds the node
 * array, and that is load-bearing rather than tidy: a panel write (a rename, the Auto
 * switch) repaints the board slice, which re-runs the layout, which hands xyflow a fresh
 * array. Rebuilt without the flag, the person's keystroke would deselect the node they
 * were typing about and swap the panel to the Space's settings under them.
 *
 * THE ONE TAB STOP, updated for what ships now. `nodesFocusable` is still off, so the
 * wrapper xyflow would otherwise put in the tab order is not there and each node has
 * exactly one stop: its own `<button>`. That stop still does something real — the
 * wrapper routes the button's click through `onNodeClick`, and a click is what selects,
 * so **Enter on a focused node opens its settings in the panel**. Left on its default
 * every node cost two stops and the first one's Enter did the same thing as the second,
 * which is a wrapper paying for nothing. What the wrapper's keys would have added —
 * arrow-key nudging of a selected node — is NOT lost, it is just not the only route:
 * arrow keys move a node without ever calling `onNodeDragStop`, so they move it for the
 * view and not for the database, i.e. the snap-back. Dragging is the verb that persists.
 *
 * THE KEYBOARD GAP, NARROWED — and what is left is named rather than papered over.
 *
 *  Leaving node mode BY KEYBOARD is shipped: `Escape` inside the viewport calls the same
 *  `clearSelection` the panel's Close control calls, and it hands focus back to the node
 *  that opened the panel (see `clearSelection` — without the restore, Escape is a route
 *  that drops the person on `<body>` and loses their place in the graph). Reaching node
 *  mode was always possible by keyboard — Tab lands on a node's `<button>`, Enter selects
 *  — so open-and-close is now a round trip. That closes what this paragraph used to state
 *  in the present tense as an unfixable gap; `known-gaps` §10c carries the same amendment
 *  and the three reasons the fix is spelled the way it is (the handler sits on the viewport
 *  `<div>` and NOT on `document`, so Escape in a panel field still means what it means
 *  everywhere else; it could not reuse xyflow's own Escape handling, because that means
 *  `nodesFocusable` back on and the focused wrapper is exactly the non-persisting arrow-key
 *  mover below).
 *
 *  What REMAINS pointer-only, and is the actual residual gap: the POSITION verb, and the
 *  edge DELETE. Dragging is the only thing that calls `onNodeDragStop`, and `deleteKeyCode`
 *  is `null` with `edgesFocusable` off, so an edge goes away through the panel's destination
 *  list rather than by selecting the edge. The panel is a real mitigation for edges and there
 *  is none for positions — that half is filed in §10c with the shape of a fix.
 *
 *  The panel's Close control is still passed ONLY while a node is selected. Escape made it
 *  redundant, not wrong: in workflow mode it would be a button that clears an already-empty
 *  selection, and a dead control is the shape this repo refuses, so the control exists
 *  exactly when it has a subject.
 *
 * ---------------------------------------------------------------------------
 * TWO WRITES LIVE ON THE PICTURE ITSELF, AND BOTH GO THROUGH THE STORE
 * ---------------------------------------------------------------------------
 *
 *  - **Drag-to-connect.** `onConnect` writes through `store/workflowGraph`'s
 *    `upsertEdge` — `workflow_edges` is the ONLY edge store now, including for a
 *    Stage → Stage hop in a Space whose graph is otherwise empty. The legacy
 *    `setStageNext` door this used to fall back to wrote a `stages.next_slugs` row with
 *    no id, so the edge it produced had no `dbEdgeId`, selecting it could not open
 *    `EdgeSettingsBody`, and nothing reloaded the graph to materialize one: a first
 *    connection was unconfigurable until the editor was reopened. The rule — the
 *    self-loop refusal, the already-there refusal, and the option set — is
 *    `lib/workflowEdgeWrite.ts`, the SAME module the panel calls. Name the caller
 *    exactly, because the obvious one is the wrong file: the `Select` WIDGET is
 *    `NodeDestinations.tsx` and it holds NO rule — it takes `onAdd`/`onWrite` as props —
 *    and the rule call lives one level up in `NodeSettingsBody.tsx`, which is the file
 *    that holds the loaded slice. So the drag is a pointer convenience for an edge the
 *    panel can make and remove by keyboard, which is the honest resolution of the
 *    objection this header used to raise rather than a silent dropping of it. The refusal
 *    is handed to `isValidConnection` as well as to the handler, so a self-loop reads as
 *    refused WHILE THE LINE IS STILL DOWN instead of failing after the drop.
 *    `nodesConnectable` is on, and it only becomes real because both node components
 *    forward `isConnectable` into all three of a `<Handle>`'s connectability props —
 *    `WorkflowNodes.tsx` carries that detail and the canvas test pins each class.
 *  - **Drag-to-position.** `onNodeDragStop` writes through `setStagePosition`. The store
 *    is the authority (see `workflowGraphLayout.ts`'s header), the drag paints
 *    optimistically, and the layout re-derives to the number it was just given — so the
 *    node stays where it was dropped. **Tidy up** is the other half of that: without a
 *    way back to dagre, a hand-arranged graph can never be un-arranged.
 *
 * Neither write touches xyflow's own arrays. The store echoes, `graph` re-derives, and
 * the effect hands xyflow the answer — one direction, always.
 *
 * ---------------------------------------------------------------------------
 * IT LOADS ITS STORE, ON THE SAME SCHEDULE THE BOARD DOES
 * ---------------------------------------------------------------------------
 *
 * `store/tasks.ts`'s `load` had exactly ONE call site before this file —
 * `TasksBoard.tsx`'s mount effect. Verified at the base commit: the literal call form
 * that file uses appears at ONE production site and nowhere else (every other hit is a
 * store test). This file's own call is spelled through `getState()` below, so the
 * census stays one production site plus this one and the comment does not name the
 * pattern it cites — a doc-comment that reproduces a grep needle makes the grep count
 * prose, which is the trap `tauriBoundary.test.ts:24` records. A canvas that only read the slice
 * would render an EMPTY graph on a Space whose board was never mounted, which is the
 * silent-nothing failure this feature has been fighting since issue #185 — the door is
 * on screen, the click works, and the picture is blank. So the canvas calls `load`
 * itself, on mount and whenever the Space changes, exactly as the board does.
 *
 * It is UNCONDITIONAL rather than "only when `boardsBySpace[path]` is `undefined`", for
 * the same reason the board's is: the store's own `loadEpoch` guard already collapses
 * the racing replies, and a view that refuses to re-read shows whatever the last view
 * left behind. `get_board` seeds a Space's default stages on read (ADR 0090's lazy
 * seeding), which is precisely what you want when a person opens a workflow for a Space
 * they have never looked at.
 *
 * THE COST, stated so the next reader weighs it instead of inheriting it: an
 * unconditional mount read means board → workflows → board pays TWO extra `get_board`
 * calls per hop, one per view, and `get_board` is not a pure read — it WRITES, the lazy
 * stage seeding of ADR 0090. So a hop between two views of a Space that has never been
 * seeded performs that write twice, and a hop between two views of one that has performs
 * two reads that can only answer what the other already had. A guard on
 * `boardsBySpace[path] === undefined` would buy both back and would cost the "show
 * whatever the last view left behind" failure the paragraph above names. Neither answer
 * is wrong; this file currently pays the calls, deliberately.
 *
 * ---------------------------------------------------------------------------
 * IT READS THE SELECTED SPACE, NOT A SESSION'S FOLDER
 * ---------------------------------------------------------------------------
 *
 * A Task board is PER-**SPACE** (`CONTEXT.md`) and ADR 0090 keys stages on a `space_path`
 * STRING with no foreign key to a Session, so a Space with no Session running in it is
 * a graph with nodes in it, not a graph out of input. `App`'s comment at the board's
 * render site carries the whole argument (issue #185); the short form is that a
 * per-Session projection cannot key a per-Space view. Hence no Space prop — the canvas
 * reads `activeSpacePath`, the field the Session list and the tab strip already read.
 *
 * ---------------------------------------------------------------------------
 * THE ERROR LINE IS THE PANEL'S, WITH ONE EXCEPTION
 * ---------------------------------------------------------------------------
 *
 * The store's `error` cell has one renderer in this view: `NodeSettingsPanel`, which
 * mounts it in both of its modes. This file renders it ONLY when there is no Space at
 * all, because that is the one state where the panel renders nothing and the cell would
 * otherwise be invisible — a failed write whose sentence is off-screen is a control that
 * looks broken. Two lines for one cell would be two answers to "what went wrong", which
 * is the reason both files' headers have been arguing about this since they were
 * written. It sits in the CANVAS island's own column, at the top, because that is the
 * island that survives a Spaceless render: the panel is not mounted there at all, so a
 * line parked in the panel would be parked on nothing.
 *
 * ---------------------------------------------------------------------------
 * TWO ISLANDS, NOT ONE ISLAND WITH A PANE NESTED IN IT (ADR 0097)
 * ---------------------------------------------------------------------------
 *
 * This file used to return ONE `<section>` whose flex row held the picture and the
 * panel. The panel wore `m-1 rounded-xl` — the island recipe — INSIDE an island, so its
 * 4px gap was an inset, its corners were clipped by the parent's `overflow-hidden`, and
 * what read on screen was a flat, divider-separated strip: the exact defect ADR 0097 was
 * written to end ("Adding a third pane to the content row without `m-1 rounded-xl` is
 * the same defect this decision was made to fix"). It now returns TWO SIBLINGS and
 * `App`'s content row is their flex parent, exactly as it is the parent of `SidePane`.
 * The divider went with the nesting: a border between two surfaces that no longer touch
 * is a line describing a seam that no longer exists.
 *
 * ---------------------------------------------------------------------------
 * THE GRAPH PLANE IS THAMED, NOT PAINTED OVER
 * ---------------------------------------------------------------------------
 *
 * `src/index.css` imports `@xyflow/react/dist/style.css` and that sheet is a COMPONENT
 * sheet: it ships in `@layer xyflow`, which the compiled stylesheet emits AFTER
 * `@layer utilities`, so its rules out-rank the app's own utilities at equal
 * specificity. It also defaults its own plane to a near-black `--xy-background-color`
 * that has nothing to do with any palette. Fighting that with class selectors would
 * mean `!important` or a new block in `src/styles/`, and the second is refused outright
 * by `paletteCompleteness.test.ts`'s layer gate. So the theme is written as the values
 * xyflow's own sheet asks for — its rules read `var(--xy-*, var(--xy-*-default))`, so
 * setting the custom property IS the sheet's documented override point, and a custom
 * property set on the wrapper needs no specificity argument at all.
 *
 * Every value below is a palette token and never a hex, so the graph follows the palette
 * the person picked (`--color-chat` is a different colour in all seven Palettes and in
 * both readings of each). Two of them are the same argument the app already makes about
 * the wires it draws: `--color-workflow-trace` / `-trace-strong` are the tokens
 * `theme.css` declares for a workflow wire and its emphasised wire. They are ALPHA
 * overlays (`.dark` reads `color-mix(… var(--color-white) 35% / 60%, transparent)`) and
 * every non-default Palette INHERITS them rather than re-huing them, so they land as a
 * step above whatever plane they are painted on — which is what keeps the stored edge and
 * the INFERRED edge two different marks on every palette rather than two greys xyflow
 * invented (measured on Dracula's `#282a36`: 3.10 and 6.14 against the plane, 1.98 apart
 * from each other; xyflow's own default edge reaches only 1.72 on its own default plane).
 */

/** The graph's palette, written as the properties xyflow's own sheet reads.
 *
 *  One static string, applied to `<ReactFlow className>` — which lands on the root
 *  `.react-flow` element, the element that declares every `--xy-*-default` and the
 *  ancestor every one of those rules matches on. A static string and not `cn()`:
 *  xyflow builds that class list with `classcat`, not tailwind-merge, so there is no
 *  base for a merge to reconcile and nothing to conflict with.
 *
 *  THE ORDER OF THE TWO EDGE ENTRIES IS LOAD-BEARING. Both set the same property on the
 *  same element for different subjects — the wrapper for every edge, the implicit class
 *  for the inferred ones — and the descendant selector the class form compiles to
 *  (`[&_.workflow-edge-implicit]` → `.wrapper .workflow-edge-implicit`) is one class
 *  deeper than the plain property on the wrapper, so the inherited value loses to it on
 *  the marked edge whatever the source order. The dash stays too: two marks are cheaper
 *  to tell apart than one.
 *
 *  `--xy-attribution-background-color` is an OVERLAY token (`--color-surface` is a 5%
 *  alpha wash) and not a fill, on the reason `lib/slabFloatSeparation.test.ts` records:
 *  a float painted with a surface token measures 1.00 against the surface it floats on,
 *  and the badge is a float on the plane it sits on. The link is themed by a utility
 *  with `!` on purpose — xyflow hardcodes `color: #999` for it, and that rule is in
 *  `@layer xyflow`, which compiles after `@layer utilities`, so an unqualified utility
 *  loses to it.
 *
 *  ⚠️ The `\\_` in the attribution selector is not a typo and not decoration. Tailwind
 *  reads a bare `_` inside an arbitrary variant as a SPACE — measured,
 *  `[class~='react-flow__attribution']` compiles to `[class~="react-flow  attribution"]`
 *  and matches nothing. An escaped `\_` survives into the selector as the literal `_`
 *  the class actually contains.
 */
const FIT_VIEW_OPTIONS: FitViewOptions = { padding: "15%", maxZoom: 1.1, minZoom: 0.4 };
const PRO_OPTIONS = { hideAttribution: true } as const;

const DEFAULT_EDGE_OPTIONS: DefaultEdgeOptions = {
  markerEnd: {
    type: MarkerType.ArrowClosed,
    width: 16,
    height: 16,
  },
  style: { strokeWidth: 1.5 },
};

const CANVAS_THEME =
  // THE GRAPH PLANE IS THE ISLAND'S OWN PLANE. Two wrong answers were tried before this
  // one, and both are recorded here because each looks right from a different angle.
  //
  //   1. xyflow's default — a near-black `--xy-background-color` that covered the island
  //      entirely. That was the original defect.
  //   2. `--color-panel`, on the argument that a node is `bg-card` and card-on-chat is a
  //      weak step (1.21 in Dracula), so the plane should be the RECESSED rung the Task
  //      board's columns use. WRONG, and worse than the problem it solved: `--color-panel`
  //      is byte-identical to `--color-frame` in 6 of the 13 readings — Dracula, both Ayu,
  //      both Kanagawa, Catppuccin dark — and ADR 0097 states that `bg-frame` means CHROME
  //      and chrome is exactly two surfaces, the titlebar and the Session list. Painting the
  //      graph with it makes the whole view read as background rather than surface, which is
  //      the defect issue #173 exists to prevent. A recessed well works for a COLUMN because
  //      it is a small inset INSIDE a lighter island with gaps of island colour between the
  //      columns; full-bleed it is just chrome with rounded corners.
  //
  // So the plane is `--color-chat` and the node's separation is carried the way ADR 0096
  // says a collapsed step must be carried: by its BORDER, not by the plane under it. That
  // is why `NODE_BOX` wears `border-card-border` (it was on the loud app-wide
  // `--color-border`, which is what a weak plane pushes you toward).
  "[--xy-background-color:var(--color-chat)]" +
  " [--xy-edge-stroke:var(--color-workflow-trace-strong)]" +
  " [--xy-edge-stroke-selected:var(--color-foreground)]" +
  " [--xy-connectionline-stroke:var(--color-workflow-trace-strong)]" +
  " [--xy-handle-background-color:var(--color-foreground-subtle)]" +
  " [--xy-handle-border-color:var(--color-card)]" +
  " [--xy-attribution-background-color:var(--color-surface)]" +
  " [&_.workflow-edge-implicit]:[--xy-edge-stroke:var(--color-workflow-trace)]" +
  " [&_.react-flow\\_\\_attribution_a]:text-foreground-subtlest!";

export default function WorkflowsCanvas() {
  // Read BEFORE the `useTasks` selectors below, for the reason `TasksBoard` records: a
  // zustand selector runs synchronously during the render, so one that closed over this
  // name would read it in its temporal dead zone and throw on the first render. A
  // PRIMITIVE selector — an object or array result would re-render forever.
  const activeSpacePath = useSessions((s) => s.activeSpacePath);
  const columns = useTasks((s) =>
    activeSpacePath ? s.boardsBySpace[activeSpacePath] : undefined,
  );
  const loading = useTasks((s) => s.loading);
  const error = useTasks((s) => s.error);
  // The writes the picture makes, taken as ACTIONS and not as slices: zustand keeps
  // an action's identity for the life of the store, so subscribing to one re-renders the
  // canvas for nothing. Both own the optimistic paint, the whole-slice re-derivation and
  // the revert into `error`, and both rethrow on a refusal.
  const setStageNext = useTasks((s) => s.setStageNext);
  const setStagePosition = useTasks((s) => s.setStagePosition);

  const v2Graph = useWorkflowGraph((s) =>
    activeSpacePath ? s.graphBySpace[activeSpacePath] : undefined,
  );
  const { skills } = useMentionCatalogs(activeSpacePath);

  useEffect(() => {
    if (activeSpacePath === null) return;
    void useTasks.getState().load(activeSpacePath);
    void useWorkflowGraph.getState().load(activeSpacePath);
  }, [activeSpacePath]);

  useEffect(() => {
    if (activeSpacePath === null || !columns || !v2Graph || v2Graph.edges.length === 0) {
      return;
    }
    void syncStageOrderFromWorkflow(activeSpacePath);
  }, [activeSpacePath, columns, v2Graph]);

  useTaskBoardAutoRefresh(activeSpacePath);

  const rfRef = useRef<ReactFlowInstance<WorkflowFlowNode, Edge> | null>(null);
  const [selectedSlug, setSelectedSlug] = useState<string | null>(null);
  const [selectedActionId, setSelectedActionId] = useState<string | null>(null);
  const [selectedEdgeId, setSelectedEdgeId] = useState<string | null>(null);
  const [inspectorOpen, setInspectorOpen] = useState(false);

  const [quickAdd, setQuickAdd] = useState<QuickAddState | null>(null);

  const graph = useMemo(
    () =>
      columns === undefined ? undefined : layoutWorkflowGraph(columns, v2Graph ?? null),
    [columns, v2Graph],
  );

  const [nodes, setNodes, onNodesChange] = useNodesState<WorkflowFlowNode>([]);
  const [edges, setEdges, onEdgesChange] = useEdgesState<Edge>([]);

  const handleOpenStageSettings = useCallback(
    (slug: string) => {
      setSelectedSlug(slug);
      setSelectedActionId(null);
      setSelectedEdgeId(null);
      setInspectorOpen(true);
      setNodes((prev) => prev.map((n) => ({ ...n, selected: n.id === slug })));
      setEdges((prev) => prev.map((e) => (e.selected ? { ...e, selected: false } : e)));
    },
    [setNodes, setEdges],
  );

  const handleOpenActionSettings = useCallback(
    (actionId: string) => {
      setSelectedActionId(actionId);
      setSelectedSlug(null);
      setSelectedEdgeId(null);
      setInspectorOpen(true);
      setNodes((prev) => prev.map((n) => ({ ...n, selected: n.id === actionId })));
      setEdges((prev) => prev.map((e) => (e.selected ? { ...e, selected: false } : e)));
    },
    [setNodes, setEdges],
  );

  const handleDeleteStage = useCallback(
    (slug: string) => {
      if (activeSpacePath === null || !columns) return;
      const col = columns.find((c) => c.stage.slug === slug);
      if (!col) return;
      if (col.tasks.length > 0) {
        // Open settings so the user can choose where to relocate the cards.
        handleOpenStageSettings(slug);
        return;
      }
      void useTasks
        .getState()
        .deleteStage(activeSpacePath, slug, null)
        .then(() => {
          if (selectedSlug === slug) {
            setSelectedSlug(null);
            setInspectorOpen(false);
          }
          void useWorkflowGraph.getState().load(activeSpacePath).catch(() => {});
        })
        .catch(() => {
          // If refused (e.g. still referenced as a destination), open settings so the error is visible.
          handleOpenStageSettings(slug);
        });
    },
    [activeSpacePath, columns, handleOpenStageSettings, selectedSlug],
  );

  const handleDeleteAction = useCallback(
    (actionId: string) => {
      if (activeSpacePath === null) return;
      void useWorkflowGraph
        .getState()
        .deleteAction(activeSpacePath, actionId)
        .then(() => {
          if (selectedActionId === actionId) {
            setSelectedActionId(null);
            setInspectorOpen(false);
          }
        })
        .catch(() => {});
    },
    [activeSpacePath, selectedActionId],
  );

  const handleSelectEdge = useCallback(
    (edgeId: string) => {
      setSelectedSlug(null);
      setSelectedActionId(null);
      setSelectedEdgeId(edgeId);
      setInspectorOpen(true);
      setNodes((prev) => prev.map((n) => (n.selected ? { ...n, selected: false } : n)));
      setEdges((prev) => prev.map((e) => ({ ...e, selected: e.id === edgeId })));
    },
    [setNodes, setEdges],
  );

  const handleSpliceEdge = useCallback(
    (edgeId: string, anchor: { x: number; y: number }) => {
      const dbEdge = v2Graph?.edges.find((e) => e.id === edgeId);
      if (!dbEdge) return;
      setQuickAdd({
        anchor,
        sourceId: dbEdge.sourceId,
        sourceKind: dbEdge.sourceKind,
        sourcePort: dbEdge.sourcePort,
        spliceEdgeId: dbEdge.id,
      });
    },
    [v2Graph],
  );

  const handleDeleteEdge = useCallback(
    (edgeId: string) => {
      if (activeSpacePath === null) return;
      void useWorkflowGraph
        .getState()
        .deleteEdge(activeSpacePath, edgeId)
        .then(() => {
          if (selectedEdgeId === edgeId) setSelectedEdgeId(null);
          void syncStageOrderFromWorkflow(activeSpacePath);
        })
        .catch(() => {});
    },
    [activeSpacePath, selectedEdgeId],
  );

  const autoSlugs = useMemo(
    () =>
      new Set(
        (columns ?? []).filter((c) => c.stage.auto).map((c) => c.stage.slug),
      ),
    [columns],
  );
  const renderedEdges = useMemo(
    () =>
      edges.map((edge) => {
        const isV2 = Boolean((edge.data as WorkflowRuleEdgeData | undefined)?.dbEdgeId);
        const withCallbacks =
          edge.type === "rule"
            ? {
                ...edge,
                data: {
                  ...(edge.data as WorkflowRuleEdgeData),
                  onSelectEdge: handleSelectEdge,
                  onSpliceEdge: handleSpliceEdge,
                  onDeleteEdge: handleDeleteEdge,
                },
              }
            : edge;
        if (!isV2 && autoSlugs.has(edge.source)) {
          return { ...withCallbacks, animated: true };
        }
        return withCallbacks;
      }),
    [edges, autoSlugs, handleSelectEdge, handleSpliceEdge, handleDeleteEdge],
  );

  useEffect(() => {
    if (graph === undefined) {
      setNodes([]);
      setEdges([]);
      return;
    }
    setNodes((previous) => {
      const selected = new Set(
        previous.filter((node) => node.selected).map((node) => node.id),
      );
      const canDeleteStages = (columns?.length ?? 0) > 1;
      return graph.nodes.map((node) => {
        const withSettings =
          node.type === "stage"
            ? {
                ...node,
                data: {
                  ...node.data,
                  onOpenSettings: handleOpenStageSettings,
                  onDelete: canDeleteStages ? handleDeleteStage : undefined,
                },
              }
            : node.type === ACTION_NODE_TYPE
              ? {
                  ...node,
                  data: {
                    ...node.data,
                    onOpenSettings: handleOpenActionSettings,
                    onDelete: handleDeleteAction,
                  },
                }
              : node;
        return selected.has(node.id)
          ? ({ ...withSettings, selected: true } as WorkflowFlowNode)
          : (withSettings as WorkflowFlowNode);
      });
    });
    setEdges((previous) => {
      const selected = new Set(
        previous.filter((edge) => edge.selected).map((edge) => edge.id),
      );
      return graph.edges.map((edge) =>
        selected.has(edge.id) ? { ...edge, selected: true } : edge,
      );
    });
  }, [
    graph,
    columns?.length,
    setNodes,
    setEdges,
    handleOpenStageSettings,
    handleOpenActionSettings,
    handleDeleteStage,
    handleDeleteAction,
  ]);

  const onSelectionChange = useCallback(
    ({
      nodes: selectedNodes,
      edges: selectedEdges,
    }: {
      nodes: WorkflowFlowNode[];
      edges: Edge[];
    }): void => {
      const firstNode = selectedNodes[0];
      if (firstNode) {
        if (firstNode.type === ACTION_NODE_TYPE) {
          setSelectedActionId(firstNode.id);
          setSelectedSlug(null);
          setSelectedEdgeId(null);
        } else {
          setSelectedSlug(firstNode.id);
          setSelectedActionId(null);
          setSelectedEdgeId(null);
        }
        return;
      }
      const firstEdge = selectedEdges[0];
      if (firstEdge && (firstEdge.data as WorkflowRuleEdgeData | undefined)?.dbEdgeId) {
        setSelectedEdgeId(firstEdge.id);
        setSelectedSlug(null);
        setSelectedActionId(null);
        setInspectorOpen(true);
        return;
      }
      setSelectedSlug(null);
      setSelectedActionId(null);
      setSelectedEdgeId(null);
    },
    [],
  );

  const clearSelection = useCallback((): void => {
    const opened = selectedSlug;
    setInspectorOpen(false);
    setQuickAdd(null);
    setSelectedSlug(null);
    setSelectedActionId(null);
    setSelectedEdgeId(null);
    setNodes((previous) =>
      previous.some((node) => node.selected)
        ? previous.map((node) =>
            node.selected ? { ...node, selected: false } : node,
          )
        : previous,
    );
    setEdges((previous) =>
      previous.some((edge) => edge.selected)
        ? previous.map((edge) =>
            edge.selected ? { ...edge, selected: false } : edge,
          )
        : previous,
    );
    if (opened !== null) {
      document
        .querySelector<HTMLElement>(
          `[data-testid="workflow-node-${opened}"] button`,
        )
        ?.focus();
    }
  }, [setNodes, setEdges, selectedSlug]);

  /** Escape inside the viewport is the keyboard's route from node mode back to
   *  workflow mode, and it calls the SAME `clearSelection` the panel's Close control
   *  calls — one owner of the gesture's effect, spelled on xyflow's own `selected`
   *  flag. It writes NOTHING: deselecting is a view change, and the verb that persists
   *  a column is the panel's, not the canvas's.
   *
   *  WHY THE HANDLER LIVES ON THE VIEWPORT `<div>` AND NOT ON `document`. The panel is
   *  this div's SIBLING, so a key pressed in a panel field never reaches here — which is
   *  what keeps Escape meaning what it already means inside those fields (the Skill
   *  `Select`'s popup, and every other Escape handler in the app). A document-level
   *  listener would close the panel from inside a half-typed rename: a discarded draft
   *  and a lost place in the form, on a key the person pressed to dismiss a popup.
   *
   *  This closes the gap the header used to disclose. Reaching node mode was ALWAYS
   *  possible by keyboard (Tab to a node's `<button>`, Enter selects); it was LEAVING
   *  that needed a pointer, because the pane click that deselects is a mouse event and
   *  the xyflow wrapper that owns its own Escape handling is deliberately not in the tab
   *  order (`nodesFocusable={false}` — a focused wrapper is the second tab stop, and its
   *  arrow keys move a node without ever calling `onNodeDragStop`, i.e. a move that
   *  cannot persist). xyflow's Escape cannot be reused for this precisely because
   *  turning it on means turning that wrapper back on. */
  const onViewportKeyDown = useCallback(
    (event: KeyboardEvent<HTMLDivElement>): void => {
      if (event.key === "Escape") clearSelection();
    },
    [clearSelection],
  );

  const onConnect = useCallback(
    (connection: Connection): void => {
      if (activeSpacePath === null || !connection.source || !connection.target) return;
      const actionIds = new Set((v2Graph?.actions ?? []).map((a) => a.id));
      const sourceKind = actionIds.has(connection.source) ? "action" : "stage";
      const targetKind = actionIds.has(connection.target) ? "action" : "stage";
      const sourcePort = connection.sourceHandle ?? "out";

      // Persist through `workflow_edges` and immediately open the Connection Inspector
      // so the user can configure Auto / Keep / Compact rules right after wiring.
      //
      // WHICH DOOR, AND WHY IT IS A THREE-WAY CHOICE. A Stage → Stage drag in a graph
      // that ALREADY has v2 edges or actions goes through v2 (unchanged). A Stage → Stage
      // drag in a graph with NOTHING in it goes through `setStageNext` — the legacy door —
      // because that graph is not half-migrated, it is un-migrated: its `stages.next_slugs`
      // is the rule, `ensure_workflow_edges_seeded_on` has not run for it, and writing an
      // edge there would be writing a rule into a table whose mirror is about to be
      // re-derived from it.
      //
      // WHAT THE LEGACY DOOR COSTS, stated rather than hidden: the edge it writes has no
      // `dbEdgeId`, so selecting it cannot open `EdgeSettingsBody` until the graph is
      // loaded — and the graph IS loaded here now, which is the fix for "the first
      // connection cannot be configured without leaving and reopening the editor". The
      // reload is what materializes the edge as a v2 row, so the inspector is reachable on
      // the next selection rather than never.
      const legacyGraph =
        sourceKind === "stage" &&
        targetKind === "stage" &&
        (v2Graph === undefined ||
          (v2Graph.edges.length === 0 && v2Graph.actions.length === 0));
      if (legacyGraph) {
        const next = nextSlugsAfterConnect(
          columns,
          connection.source,
          connection.target,
        );
        const outcomes = nextOutcomesAfterConnect(
          columns,
          connection.source,
          connection.target,
        );
        if (next === null || outcomes === null) return;
        void setStageNext(activeSpacePath, connection.source, next, outcomes)
          .then(() => useWorkflowGraph.getState().load(activeSpacePath))
          .catch(() => {});
        return;
      }

      void useWorkflowGraph
        .getState()
        .upsertEdge({
          spacePath: activeSpacePath,
          sourceKind,
          sourceId: connection.source,
          sourcePort,
          targetKind,
          targetId: connection.target,
          auto: sourceKind === "action",
          outcome: null,
          sessionMode: "new",
        })
        .then((createdEdge) => {
          setSelectedSlug(null);
          setSelectedActionId(null);
          setSelectedEdgeId(createdEdge.id);
          setInspectorOpen(true);
          void syncStageOrderFromWorkflow(activeSpacePath);
        })
        .catch(() => {});
    },
    [activeSpacePath, columns, setStageNext, v2Graph],
  );

  const onConnectEnd: OnConnectEnd = useCallback(
    (event, connectionState) => {
      if (connectionState.isValid || !connectionState.fromNode) return;
      const target = event.target as HTMLElement | null;
      if (!target?.classList?.contains("react-flow__pane")) return;
      const clientX =
        "clientX" in event ? event.clientX : (event.changedTouches?.[0]?.clientX ?? 200);
      const clientY =
        "clientY" in event ? event.clientY : (event.changedTouches?.[0]?.clientY ?? 200);
      const fromId = connectionState.fromNode.id;
      const fromKind =
        connectionState.fromNode.type === ACTION_NODE_TYPE ? "action" : "stage";
      const fromPort = connectionState.fromHandle?.id ?? "out";
      setQuickAdd({
        anchor: { x: clientX, y: clientY },
        sourceId: fromId,
        sourceKind: fromKind,
        sourcePort: fromPort,
        flowPos: connectionState.to ?? undefined,
      });
    },
    [],
  );

  const isValidConnection = useCallback(
    (connection: Connection | Edge): boolean => {
      if (activeSpacePath === null || !connection.source || !connection.target) return false;
      if (connection.source === connection.target) return false;
      const actionIds = new Set((v2Graph?.actions ?? []).map((a) => a.id));
      if (actionIds.has(connection.source) || actionIds.has(connection.target)) {
        return true;
      }
      return canConnectStages(columns, connection.source, connection.target);
    },
    [activeSpacePath, columns, v2Graph],
  );

  const onNodeDragStop = useCallback(
    (_event: MouseEvent | TouchEvent, node: WorkflowFlowNode): void => {
      if (activeSpacePath === null) return;
      if (node.type === ACTION_NODE_TYPE) {
        void useWorkflowGraph
          .getState()
          .setActionPosition(activeSpacePath, node.id, node.position.x, node.position.y)
          .catch(() => {});
        return;
      }
      void setStagePosition(
        activeSpacePath,
        node.id,
        node.position.x,
        node.position.y,
      ).catch(() => {});
    },
    [activeSpacePath, setStagePosition],
  );

  /** Every column a person has moved. `storedPositionOf` is the layout's own pair rule,
   *  imported rather than re-spelled: a second answer to "is this node positioned" is
   *  how **Tidy up** ends up clearing the wrong set. */
  const positionedSlugs = useMemo(
    () =>
      (columns ?? [])
        .filter((column) => storedPositionOf(column.stage) !== null)
        .map((column) => column.stage.slug),
    [columns],
  );

  const positionedActionIds = useMemo(
    () =>
      (v2Graph?.actions ?? [])
        .filter((a) => a.positionX !== null && a.positionY !== null)
        .map((a) => a.id),
    [v2Graph],
  );

  const hasPositionedNodes =
    positionedSlugs.length > 0 || positionedActionIds.length > 0;

  const tidyUp = useCallback((): void => {
    if (activeSpacePath === null) return;
    for (const slug of positionedSlugs) {
      void setStagePosition(activeSpacePath, slug, null, null).catch(() => {});
    }
    for (const actionId of positionedActionIds) {
      void useWorkflowGraph
        .getState()
        .setActionPosition(activeSpacePath, actionId, null, null)
        .catch(() => {});
    }
    void syncStageOrderFromWorkflow(activeSpacePath);
  }, [activeSpacePath, positionedSlugs, positionedActionIds, setStagePosition]);

  const handleCreateDockAction = useCallback(
    async (kind: "sequence" | "pull_next", pos?: { x: number; y: number }) => {
      if (activeSpacePath === null) return;
      const action = await createWorkflowActionNode({
        spacePath: activeSpacePath,
        kind,
        columns,
        pos,
      });
      setSelectedActionId(action.id);
      setSelectedSlug(null);
      setSelectedEdgeId(null);
      setInspectorOpen(true);
    },
    [activeSpacePath, columns],
  );

  const onCanvasDragOver = useCallback((e: DragEvent<HTMLDivElement>) => {
    if (e.dataTransfer.types.includes(DOCK_DRAG_MIME)) {
      e.preventDefault();
      e.dataTransfer.dropEffect = "copy";
    }
  }, []);

  const onCanvasDrop = useCallback(
    (e: DragEvent<HTMLDivElement>) => {
      const kind = e.dataTransfer.getData(DOCK_DRAG_MIME) as DockNodeKind | "";
      if (!kind || activeSpacePath === null) return;
      e.preventDefault();
      const flowPos = rfRef.current?.screenToFlowPosition({
        x: e.clientX,
        y: e.clientY,
      });
      if (kind === "stage") {
        setQuickAdd({
          anchor: { x: e.clientX, y: e.clientY },
          sourceId: null,
          sourceKind: null,
          sourcePort: "out",
          flowPos,
        });
        return;
      }
      void handleCreateDockAction(kind, flowPos);
    },
    [activeSpacePath, handleCreateDockAction],
  );

  return (
    <>
      {/* SIBLING ISLAND ONE — the picture. ADR 0097's island recipe, taken from
          `TasksBoard` verbatim: the frame plane is CHROME and every view surface is an
          ISLAND above it, so the canvas and the board cannot sit at different contrasts
          against the pane beside them. `min-w-0` is the load-bearing one (the parent is
          `App`'s content-row flex ROW, so width is the main axis) and `overflow-hidden`
          clips the island's corners — xyflow sizes itself to this box, which is why the
          box must be a real flex item and not a shrink-to-fit one.

          There is NO header, and no `h1`. The surface used to name itself to a screen
          reader because it replaced the whole content row; the sidebar door that opened
          it is on screen the entire time it is up (ADR 0094/0095), so the bar cost a row
          of the picture to repeat a word the chrome already says. `App.workflows.test.tsx`
          carries the silent-else pin the `h1` used to serve, re-pointed at the panel's
          accessible name. */}
      <section
        className="relative m-1 flex min-w-0 flex-1 flex-col overflow-hidden rounded-[20px] bg-chat"
        data-testid="workflows-canvas"
        aria-label="Workflow graph"
      >
        {/* The store's error cell, and ONLY here — see the header: the panel beside the
            graph renders the same cell for every state where it is mounted, and this is
            the one state where it is not. It stayed when the header around it went, and
            `WorkflowsCanvas.test.tsx` pins that it did. */}
        {(!inspectorOpen || activeSpacePath === null) && (
          <IpcErrorLine error={error} className="shrink-0 px-3 pt-2" />
        )}

        {activeSpacePath === null ? (
          // `subtle`, not `EmptyListLine`'s default `subtlest`: everywhere else that
          // component is a quiet row inside a list, and its 8 other call sites keep the
          // default. Here it is the WHOLE VIEW — the only thing on screen — and
          // `subtlest` on this plane is 2.33 default-light / 2.21 default-dark, a pair the
          // default palette declares `textUngradeable` and so no palette gate reads. The
          // same step the node's card count takes, for the same reason.
          <EmptyListLine className="text-foreground-subtle">
            No Space is open, so there is no workflow to show.
          </EmptyListLine>
        ) : graph === undefined && loading ? (
          // `Spinner` IS the `role="status"` node, so this wrapper adds no second live
          // region — the reason is spelled out at the board's copy of this branch.
          <div className="flex items-center gap-2 p-3">
            <Spinner className="size-4 text-foreground-subtle" />
            <span className="text-ui-sm text-foreground-subtle">
              Loading the workflow…
            </span>
          </div>
        ) : graph === undefined ? (
          // Never-loaded is NOT the same state as empty, and after a failed fetch
          // `columns` is still `undefined` — so this line, under the error, must not
          // claim the Space has no columns when the FETCH failed.
          <EmptyListLine className="text-foreground-subtle">
            The board has not loaded yet.
          </EmptyListLine>
        ) : graph.nodes.length === 0 ? (
          <EmptyListLine className="text-foreground-subtle">
            This Space has no columns yet.
          </EmptyListLine>
        ) : (
          // The canvas. The attribution corner is deliberately LEFT IN: `@xyflow/react`
          // is MIT and asks only that the credit stay unless a licence is bought, so
          // hiding it would be a licensing decision made inside a component file. No
          // `proOptions` override is passed, and none should be added to reclaim 20px
          // of corner. It is THEMED below instead, which is the other half of the same
          // refusal: a credit that is invisible is a credit removed by another route.
          // `onKeyDown` here and not on `document` — see `onViewportKeyDown`: the
          // panel is this div's SIBLING ISLAND now, so Escape in a panel field stays the
          // field's own business and only Escape from the graph clears the selection.
          <div
            className="min-h-0 flex-1"
            data-testid="workflows-canvas-viewport"
            onKeyDown={onViewportKeyDown}
            onDragOver={onCanvasDragOver}
            onDrop={onCanvasDrop}
          >
            <ReactFlow
              className={CANVAS_THEME}
              proOptions={PRO_OPTIONS}
              onInit={(instance) => {
                rfRef.current = instance;
              }}
              nodes={nodes}
              edges={renderedEdges}
              nodeTypes={workflowNodeTypes}
              edgeTypes={workflowEdgeTypes}
              defaultEdgeOptions={DEFAULT_EDGE_OPTIONS}
              fitView
              fitViewOptions={FIT_VIEW_OPTIONS}
              onNodesChange={onNodesChange}
              onEdgesChange={onEdgesChange}
              onSelectionChange={onSelectionChange}
              onPaneClick={() => {
                setInspectorOpen(false);
                setQuickAdd(null);
              }}
              onConnect={onConnect}
              onConnectEnd={onConnectEnd}
              isValidConnection={isValidConnection}
              onNodeDragStop={onNodeDragStop}
              nodesConnectable
              nodesFocusable={false}
              deleteKeyCode={null}
              edgesFocusable
              elevateEdgesOnSelect
              minZoom={0.2}
              maxZoom={1.75}
            >
              <Background
                variant={BackgroundVariant.Dots}
                gap={20}
                size={1.25}
                color="var(--color-workflow-trace)"
              />
              {v2Graph?.activeLoop && activeSpacePath && (
                <Panel position="top-left">
                  <div
                    className="inline-flex items-center gap-2 rounded-full border border-brand/50 bg-card px-3 py-1 text-ui-xs shadow-sm"
                    data-testid="active-ralph-loop-banner"
                  >
                    <RepeatIcon className="size-3.5 animate-spin text-brand" />
                    <span className="font-medium text-foreground">
                      Ralph loop active · {v2Graph.activeLoop.tasksCompleted} task(s)
                      {v2Graph.activeLoop.totalCostUsd !== null
                        ? ` · $${v2Graph.activeLoop.totalCostUsd.toFixed(2)}`
                        : ""}
                    </span>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      className="h-6 gap-1 rounded-full px-2 text-[11px] text-destructive hover:bg-destructive/10 hover:text-destructive"
                      onClick={() =>
                        void useWorkflowGraph.getState().stopLoop(activeSpacePath)
                      }
                    >
                      <SquareIcon className="size-2.5 fill-current" />
                      Stop loop
                    </Button>
                  </div>
                </Panel>
              )}
              <Panel position="bottom-center">
                <WorkflowBottomDock
                  spacePath={activeSpacePath}
                  currentColumns={columns ?? []}
                  canTidyUp={hasPositionedNodes}
                  workflowSettingsOpen={
                    inspectorOpen &&
                    selectedSlug === null &&
                    selectedActionId === null &&
                    selectedEdgeId === null
                  }
                  onAddStageClick={(anchor) =>
                    setQuickAdd({
                      anchor,
                      sourceId: null,
                      sourceKind: null,
                      sourcePort: "out",
                    })
                  }
                  onAddActionClick={(kind) => void handleCreateDockAction(kind)}
                  onTidyUp={tidyUp}
                  onToggleWorkflowSettings={() => {
                    const isWorkflowMode =
                      inspectorOpen &&
                      selectedSlug === null &&
                      selectedActionId === null &&
                      selectedEdgeId === null;
                    if (isWorkflowMode) {
                      setInspectorOpen(false);
                    } else {
                      setSelectedSlug(null);
                      setSelectedActionId(null);
                      setSelectedEdgeId(null);
                      setInspectorOpen(true);
                    }
                  }}
                />
              </Panel>
              <Controls
                showInteractive={false}
                position="bottom-left"
                className="overflow-hidden rounded-xl border border-card-border shadow-md"
              />
            </ReactFlow>
            {quickAdd && activeSpacePath && (
              <WorkflowQuickAddPopover
                anchor={quickAdd.anchor}
                stages={(columns ?? []).map((c) => c.stage)}
                skills={skills}
                excludeStageSlug={quickAdd.sourceKind === "stage" ? quickAdd.sourceId : null}
                onClose={() => setQuickAdd(null)}
                onCreateStage={async (label, skill) => {
                  const res = await createQuickAddStage({
                    spacePath: activeSpacePath,
                    quickAdd,
                    v2Graph,
                    label,
                    skill,
                  });
                  if (!res) return;
                  if (res.kind === "edge") {
                    setSelectedEdgeId(res.edge.id);
                    setSelectedSlug(null);
                    setSelectedActionId(null);
                  } else {
                    setSelectedSlug(res.slug);
                    setSelectedActionId(null);
                    setSelectedEdgeId(null);
                  }
                  setInspectorOpen(true);
                  void syncStageOrderFromWorkflow(activeSpacePath);
                }}
                onConnectStage={async (targetSlug) => {
                  const newEdge = await connectQuickAddStage({
                    spacePath: activeSpacePath,
                    quickAdd,
                    targetSlug,
                  });
                  if (!newEdge) return;
                  setSelectedEdgeId(newEdge.id);
                  setSelectedSlug(null);
                  setSelectedActionId(null);
                  setInspectorOpen(true);
                }}
                onCreateAction={async (kind) => {
                  const spliced = quickAdd.spliceEdgeId
                    ? v2Graph?.edges.find((e) => e.id === quickAdd.spliceEdgeId)
                    : undefined;
                  const action = await createWorkflowActionNode({
                    spacePath: activeSpacePath,
                    kind,
                    columns,
                    pos: quickAdd.flowPos,
                    connectFrom:
                      quickAdd.sourceId && quickAdd.sourceKind
                        ? {
                            sourceId: quickAdd.sourceId,
                            sourceKind: quickAdd.sourceKind,
                            sourcePort: quickAdd.sourcePort,
                          }
                        : undefined,
                    spliceFrom: spliced,
                  });
                  setSelectedActionId(action.id);
                  setSelectedSlug(null);
                  setSelectedEdgeId(null);
                  setInspectorOpen(true);
                  void syncStageOrderFromWorkflow(activeSpacePath);
                }}
              />
            )}
          </div>
        )}

        {inspectorOpen && activeSpacePath !== null && (
          <NodeSettingsPanel
            spacePath={activeSpacePath}
            stageSlug={selectedSlug}
            edgeId={selectedEdgeId}
            actionId={selectedActionId}
            onClose={clearSelection}
            className="absolute top-3 right-3 z-30 m-0 max-h-[calc(100%-6rem)] w-80 border border-card-border shadow-2xl"
          />
        )}
      </section>
    </>
  );
}
