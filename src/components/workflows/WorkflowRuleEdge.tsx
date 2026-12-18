import { useState, type MouseEvent, type ReactElement } from "react";
import {
  BaseEdge,
  EdgeLabelRenderer,
  EdgeToolbar,
  getSmoothStepPath,
  type Edge,
  type EdgeProps,
} from "@xyflow/react";
import { PlusIcon, Trash2Icon, ZapIcon, RepeatIcon, ArrowRightIcon, Minimize2Icon } from "lucide-react";

import type { SessionHandoffMode } from "../../lib/tauri";
import { cn } from "../lib/utils";

export const RULE_EDGE_TYPE = "rule";

export interface WorkflowRuleEdgeData extends Record<string, unknown> {
  dbEdgeId?: string;
  auto?: boolean;
  sessionMode?: SessionHandoffMode;
  outcome?: string | null;
  sourcePort?: string;
  implicit?: boolean;
  loopBack?: boolean;
  onSelectEdge?: (edgeId: string) => void;
  onSpliceEdge?: (edgeId: string, anchor: { x: number; y: number }) => void;
  onDeleteEdge?: (edgeId: string) => void;
}

export type WorkflowRuleFlowEdge = Edge<WorkflowRuleEdgeData, typeof RULE_EDGE_TYPE>;

function modeLabel(mode: SessionHandoffMode): string {
  switch (mode) {
    case "keep":
      return "Keep";
    case "compact":
      return "Compact";
    default:
      return "New";
  }
}

export function WorkflowRuleEdge({
  id,
  sourceX,
  sourceY,
  targetX,
  targetY,
  sourcePosition,
  targetPosition,
  markerEnd,
  style,
  selected,
  data,
}: EdgeProps<WorkflowRuleFlowEdge>): ReactElement {
  const [hovered, setHovered] = useState(false);

  const [edgePath, labelX, labelY] = getSmoothStepPath({
    sourceX,
    sourceY,
    targetX,
    targetY,
    sourcePosition,
    targetPosition,
    borderRadius: 12,
  });

  const isLoopBack = data?.loopBack === true;
  const isAuto = data?.auto === true;
  const sessionMode: SessionHandoffMode = data?.sessionMode ?? "new";
  const outcome = data?.outcome ?? null;
  const port = data?.sourcePort && data.sourcePort !== "out" ? data.sourcePort : null;
  const editable = Boolean(data?.dbEdgeId) && !isLoopBack;

  const showPill =
    isLoopBack ||
    isAuto ||
    sessionMode !== "new" ||
    outcome !== null ||
    port !== null ||
    selected ||
    hovered;

  const handlePillClick = (e: MouseEvent) => {
    e.stopPropagation();
    if (!isLoopBack) {
      data?.onSelectEdge?.(id);
    }
  };

  const handleSplice = (e: MouseEvent) => {
    e.stopPropagation();
    data?.onSpliceEdge?.(id, { x: e.clientX, y: e.clientY });
  };

  const handleDelete = (e: MouseEvent) => {
    e.stopPropagation();
    data?.onDeleteEdge?.(id);
  };

  return (
    <g
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
    >
      <BaseEdge
        id={id}
        path={edgePath}
        markerEnd={markerEnd}
        interactionWidth={24}
        style={{
          ...style,
          stroke: selected
            ? "var(--color-brand)"
            : isLoopBack
              ? "var(--color-brand)"
              : isAuto
                ? "var(--color-brand)"
                : "var(--color-foreground-subtlest)",
          strokeWidth: selected ? 2.5 : isAuto || isLoopBack ? 2 : 1.5,
          strokeDasharray: isLoopBack
            ? "6 4"
            : data?.implicit || !isAuto
              ? "5 4"
              : undefined,
        }}
      />

      {showPill && (
        <EdgeLabelRenderer>
          <div
            style={{
              position: "absolute",
              transform: `translate(-50%, -50%) translate(${labelX}px,${labelY}px)`,
              pointerEvents: "all",
              zIndex: selected ? 20 : 10,
            }}
            className="nodrag nopan whitespace-nowrap"
            onMouseEnter={() => setHovered(true)}
            onMouseLeave={() => setHovered(false)}
          >
            <button
              type="button"
              onClick={handlePillClick}
              data-testid={`workflow-edge-pill-${id}`}
              className={cn(
                "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] font-medium shadow-xs transition-colors",
                selected
                  ? "border-brand bg-brand/15 text-foreground ring-2 ring-brand/25"
                  : isLoopBack
                    ? "border-brand/50 bg-card text-foreground"
                    : isAuto
                      ? "border-warning/60 bg-card text-foreground hover:border-brand"
                      : "border-card-border bg-card text-foreground-subtle hover:border-border-hover hover:text-foreground",
              )}
              title={
                isLoopBack
                  ? "Pulls next eligible Task from this Stage"
                  : "Click to edit transition rules"
              }
            >
              {isLoopBack ? (
                <>
                  <RepeatIcon className="size-3 text-brand" />
                  <span>Pull next</span>
                </>
              ) : (
                <>
                  {port && (
                    <span className="rounded bg-background px-1 font-mono text-[10px]">
                      {port}
                    </span>
                  )}
                  {isAuto && <ZapIcon className="size-3 text-warning" />}
                  {outcome && (
                    <span className="font-mono text-foreground">{outcome}</span>
                  )}
                  {sessionMode === "compact" && (
                    <Minimize2Icon className="size-3 text-brand" />
                  )}
                  {sessionMode === "keep" && (
                    <ArrowRightIcon className="size-3 text-brand" />
                  )}
                  <span>
                    {isAuto ? "Auto" : "Manual"}
                    {sessionMode !== "new" ? ` · ${modeLabel(sessionMode)}` : ""}
                  </span>
                </>
              )}
            </button>
          </div>
        </EdgeLabelRenderer>
      )}

      {editable && (
        <EdgeToolbar
          edgeId={id}
          x={labelX}
          y={labelY - 26}
          isVisible={hovered || selected}
        >
          <div
            className="nodrag nopan inline-flex items-center gap-1 rounded-full border border-card-border bg-card p-0.5 shadow-md"
            onMouseEnter={() => setHovered(true)}
            onMouseLeave={() => setHovered(false)}
          >
            <button
              type="button"
              onClick={handleSplice}
              aria-label="Insert step on this connection"
              title="Insert step between"
              className="inline-flex size-6 items-center justify-center rounded-full text-foreground-subtle transition-colors hover:bg-surface hover:text-foreground"
            >
              <PlusIcon className="size-3.5" />
            </button>
            <button
              type="button"
              onClick={handleDelete}
              aria-label="Delete this connection"
              title="Delete connection"
              className="inline-flex size-6 items-center justify-center rounded-full text-foreground-subtle transition-colors hover:bg-destructive/15 hover:text-destructive"
            >
              <Trash2Icon className="size-3.5" />
            </button>
          </div>
        </EdgeToolbar>
      )}
    </g>
  );
}

export const workflowEdgeTypes = {
  [RULE_EDGE_TYPE]: WorkflowRuleEdge,
};
