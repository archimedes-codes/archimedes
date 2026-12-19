import type { ReactElement } from "react";

import type {
  SkillInfo,
  StageWithTasks,
  WorkflowGraphDto,
} from "../../lib/tauri";
import {
  connectQuickAddStageSplice,
  createQuickAddStage,
  createWorkflowActionNode,
  syncStageOrderFromWorkflow,
  type QuickAddState,
} from "./workflowQuickAddActions";
import { WorkflowQuickAddPopover } from "./WorkflowQuickAddPopover";

/**
 * The **quick-add popover** and its three submission callbacks, moved out of
 * `WorkflowsCanvas.tsx` on a subject boundary rather than on a line count.
 *
 * WHAT THE SUBJECT IS. The canvas owns the stores, the graph load, the selection and the
 * drag verbs; this owns "the user opened a small menu at a point on the canvas, and here
 * is what each of its three answers writes". The two share nothing but the callbacks, and
 * every one of them is a call into `workflowQuickAddActions` plus a selection update —
 * which is exactly the shape a component of this name should have.
 *
 * WHY IT MOVED AND NOT MERELY STAYED. `WorkflowsCanvas.tsx` crossed the production size
 * gate at 805 code lines, and `AGENTS.md`'s rule for that is "split it by subject, do not
 * add the entry" — with the caveat that a file with no subject to separate is the one case
 * not to split. This one HAS one: the popover block was 77 lines of JSX whose every branch
 * is a store call, and it was the largest single non-load-bearing region in the file. The
 * canvas lands back UNDER the gate at this commit; a reader who greps for the quick-add
 * wiring finds it in a file named for it.
 *
 * WHAT IT DELIBERATELY DOES NOT OWN. The `quickAdd` STATE stays in the canvas, because the
 * canvas is what opens the popover (`handleSpliceEdge`, the pane's own context handler) and
 * what clears it on a Space switch. Passing the state down and the close callback up keeps
 * one owner, which is the same rule `NodeSettingsBody`'s header states for its drafts.
 *
 * THE SELECTION UPDATES ARE PASSED, NOT RE-DERIVED. Each callback ends by selecting what
 * it just wrote and opening the inspector — but "what is selected" is the canvas's fact,
 * and three `setState` calls copied into this file would be a second owner of it that the
 * canvas's own selection changes could desynchronise from.
 */
export function QuickAddPopoverHost({
  spacePath,
  quickAdd,
  columns,
  skills,
  v2Graph,
  onSelectCreated,
  onClose,
}: {
  /** The Space the popover writes to. Non-null by the caller's guard. */
  spacePath: string;
  /** The pending quick-add, as the canvas holds it. See the header for the owner. */
  quickAdd: QuickAddState;
  /** The canvas's column set, which supplies the popover's Stage list and the
   *  quick-add action config's default source/target. */
  columns: readonly StageWithTasks[] | undefined;
  /** The Space's Skill catalog, from the canvas's ONE `useMentionCatalogs` mount. */
  skills: SkillInfo[];
  /** The loaded v2 graph, which the splice resolves its `spliceEdgeId` against. */
  v2Graph: WorkflowGraphDto | undefined;
  /** Point the canvas's selection at what this callback just wrote, and open the
   *  inspector. One argument, three fields, so a new selection kind is one change here. */
  onSelectCreated: (sel: {
    edgeId?: string | null;
    slug?: string | null;
    actionId?: string | null;
  }) => void;
  /** Close the popover. The canvas owns the state, so this is its setter. */
  onClose: () => void;
}): ReactElement {
  return (
    <WorkflowQuickAddPopover
      anchor={quickAdd.anchor}
      stages={(columns ?? []).map((c) => c.stage)}
      skills={skills}
      excludeStageSlug={
        quickAdd.sourceKind === "stage" ? quickAdd.sourceId : null
      }
      // THE SOURCE GATES THE CHOICE. `connectQuickAddStage` returns `null` when the
      // quick-add has no `sourceId` / `sourceKind` — which is what the dock's own entry
      // point opens it with — and the callback below then returns without writing
      // anything while the popover's own handler closed it as though the connect had
      // succeeded. Offering the section in that state is a control that can only do
      // nothing.
      canConnect={Boolean(quickAdd.sourceId && quickAdd.sourceKind)}
      onClose={onClose}
      onCreateStage={async (label, skill) => {
        const res = await createQuickAddStage({
          spacePath,
          quickAdd,
          v2Graph,
          label,
          skill,
        });
        if (!res) return;
        if (res.kind === "edge") {
          onSelectCreated({ edgeId: res.edge.id, slug: null, actionId: null });
        } else {
          onSelectCreated({ edgeId: null, slug: res.slug, actionId: null });
        }
        void syncStageOrderFromWorkflow(spacePath);
      }}
      onConnectStage={async (targetSlug) => {
        // THE SPLICE, and this is the choice that ignored it. Answering an Insert-step
        // quick-add with an EXISTING Stage used to take the plain append path, so it added
        // a second outgoing edge from the source and never linked to the connection's
        // original target — the connection the user asked to split still routed straight
        // past the new node. `connectQuickAddStageSplice` runs the same
        // remove-and-reconnect the other two choices run, and falls back to the plain
        // append when there is no `spliceEdgeId`.
        const newEdge = await connectQuickAddStageSplice({
          spacePath,
          quickAdd,
          v2Graph,
          targetSlug,
        });
        if (!newEdge) return;
        onSelectCreated({ edgeId: newEdge.id, slug: null, actionId: null });
      }}
      onCreateAction={async (kind) => {
        const spliced = quickAdd.spliceEdgeId
          ? v2Graph?.edges.find((e) => e.id === quickAdd.spliceEdgeId)
          : undefined;
        const action = await createWorkflowActionNode({
          spacePath,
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
        onSelectCreated({ edgeId: null, slug: null, actionId: action.id });
        void syncStageOrderFromWorkflow(spacePath);
      }}
    />
  );
}

/**
 * Select whatever a quick-add just wrote and open the inspector.
 *
 * Exported as a FACTORY rather than re-spelled at each call site because the three
 * callbacks differ only in WHICH of the three selection fields they set, and a copy of the
 * four-line reset in three places is three places a fourth selection kind has to be added
 * to. The canvas passes its own setters in: this file reaches for no store, so it cannot
 * become a second owner of the selection.
 */
export function makeQuickAddSelectHandler(
  setters: {
    setSelectedEdgeId: (id: string | null) => void;
    setSelectedSlug: (slug: string | null) => void;
    setSelectedActionId: (id: string | null) => void;
    setInspectorOpen: (open: boolean) => void;
  },
): (sel: {
  edgeId?: string | null;
  slug?: string | null;
  actionId?: string | null;
}) => void {
  return (sel) => {
    setters.setSelectedEdgeId(sel.edgeId ?? null);
    setters.setSelectedSlug(sel.slug ?? null);
    setters.setSelectedActionId(sel.actionId ?? null);
    setters.setInspectorOpen(true);
  };
}
