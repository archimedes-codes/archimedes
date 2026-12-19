import type {
  CSSProperties,
  KeyboardEvent,
  MouseEvent,
  ReactElement,
} from "react";
import { Handle, Position, type Node, type NodeProps } from "@xyflow/react";
import { GitForkIcon, RepeatIcon, SettingsIcon, Trash2Icon } from "lucide-react";

import type { PullNextConfig, WorkflowActionKind } from "../../lib/tauri";
import { MutedCaption } from "../MutedCaption";
import { cn } from "../lib/utils";

export const ACTION_NODE_TYPE = "action";
export const ACTION_NODE_WIDTH = 224;
export const ACTION_NODE_HEIGHT = 104;

export interface WorkflowActionNodeData extends Record<string, unknown> {
  actionId: string;
  kind: WorkflowActionKind;
  label: string;
  configJson: string;
  /** Numbered output ports for `sequence` ("Then") nodes, e.g. `["1", "2"]`. */
  ports: string[];
  /** Human-readable summary (e.g. `"Backlog → Research"` for `pull_next`). */
  summary: string;
  onOpenSettings?: (actionId: string) => void;
  onDelete?: (actionId: string) => void;
}

export type WorkflowActionFlowNode = Node<WorkflowActionNodeData, typeof ACTION_NODE_TYPE>;

const ACTION_BOX_STYLE: CSSProperties = {
  width: ACTION_NODE_WIDTH,
  minHeight: ACTION_NODE_HEIGHT,
};

export function parsePullNextConfig(configJson: string): PullNextConfig {
  try {
    const parsed = JSON.parse(configJson) as Partial<PullNextConfig>;
    return {
      sourceStageSlug: parsed.sourceStageSlug ?? "backlog",
      targetStageSlug: parsed.targetStageSlug ?? null,
      tagFilter: parsed.tagFilter ?? null,
      maxTasks: parsed.maxTasks ?? 10,
      ceilingUsd: parsed.ceilingUsd ?? null,
      maxConsecutiveFailures: parsed.maxConsecutiveFailures ?? 2,
    };
  } catch {
    return {
      sourceStageSlug: "backlog",
      targetStageSlug: null,
      tagFilter: null,
      maxTasks: 10,
      ceilingUsd: null,
      maxConsecutiveFailures: 2,
    };
  }
}

export function WorkflowActionNode({
  data,
  isConnectable,
  selected,
}: NodeProps<WorkflowActionFlowNode>): ReactElement {
  const { actionId, kind, label, ports, summary, onOpenSettings, onDelete } = data;
  const isSequence = kind === "sequence";

  const handleCogClick = (e: MouseEvent<HTMLButtonElement>) => {
    e.stopPropagation();
    onOpenSettings?.(actionId);
  };
  const handleDeleteClick = (e: MouseEvent<HTMLButtonElement>) => {
    e.stopPropagation();
    onDelete?.(actionId);
  };
  // The SAME keyboard route `WorkflowStageNode` gives its column: Enter on an
  // already-selected node opens the settings panel. See that handler for why the cog
  // itself stays out of the tab order rather than costing a second stop per node.
  const handleNodeKeyDown = (e: KeyboardEvent<HTMLButtonElement>): void => {
    if (e.key !== "Enter" || !selected || !onOpenSettings) return;
    e.stopPropagation();
    onOpenSettings(actionId);
  };

  return (
    <div
      className="group relative"
      data-testid={`workflow-action-node-${actionId}`}
    >
      <Handle
        type="target"
        position={Position.Left}
        className="!size-2.5 !border-2 !border-brand !bg-card"
        isConnectable={isConnectable}
        isConnectableStart={isConnectable}
        isConnectableEnd={isConnectable}
      />

      <button
        type="button"
        style={ACTION_BOX_STYLE}
        className={cn(
          "flex flex-col justify-between rounded-2xl border border-dashed border-brand/60 bg-card/95 p-3 text-left shadow-sm transition-colors hover:border-brand",
          selected && "border-solid border-brand ring-2 ring-brand/25",
        )}
        onKeyDown={handleNodeKeyDown}
        aria-label={`Action ${label}. ${summary}`}
      >
        <span className="flex w-full items-center gap-2">
          <span className="inline-flex size-6 shrink-0 items-center justify-center rounded-lg bg-brand/15 text-brand">
            {isSequence ? (
              <GitForkIcon className="size-3.5" />
            ) : (
              <RepeatIcon className="size-3.5" />
            )}
          </span>
          <span className="min-w-0 flex-1 truncate text-ui-base font-medium text-foreground">
            {label}
          </span>
          <MutedCaption className="shrink-0 rounded-full bg-brand/10 px-2 py-0.5 text-[10px] font-medium text-brand">
            {isSequence ? "Then" : "Loop"}
          </MutedCaption>
        </span>

        <MutedCaption className="mt-2 line-clamp-2 text-[11px] text-foreground-subtle">
          {summary}
        </MutedCaption>
      </button>

      {(onOpenSettings || onDelete) && (
        <div
          className={cn(
            "nodrag nopan absolute -top-3 right-2 z-20 flex items-center gap-0.5 rounded-full border border-card-border bg-card/95 p-0.5 shadow-md transition-opacity",
            selected ? "opacity-100" : "opacity-0 group-hover:opacity-100 focus-within:opacity-100",
          )}
        >
          {onOpenSettings && (
            <button
              type="button"
              tabIndex={-1}
              onClick={handleCogClick}
              aria-label={`Configure ${label}`}
              title={`Configure ${label}`}
              data-testid={`workflow-action-cog-${actionId}`}
              className="inline-flex size-6 items-center justify-center rounded-full text-foreground-subtle transition-colors hover:bg-surface-hover hover:text-brand"
            >
              <SettingsIcon className="size-3.5" />
            </button>
          )}
          {onDelete && (
            <button
              type="button"
              tabIndex={-1}
              onClick={handleDeleteClick}
              aria-label={`Delete ${label}`}
              title={`Delete ${label}`}
              data-testid={`workflow-action-delete-${actionId}`}
              className="inline-flex size-6 items-center justify-center rounded-full text-foreground-subtle transition-colors hover:bg-destructive/15 hover:text-destructive"
            >
              <Trash2Icon className="size-3.5" />
            </button>
          )}
        </div>
      )}

      {/* THE `pull_next` SOURCE ANCHOR, and it is not decoration. The layout draws a
          dashed loop-back edge from every `pull_next` action back to its source Stage
          (`workflowGraphLayout.ts`'s `loopBackEdges`, with NO `sourceHandle`), and a
          node that renders no source `Handle` at all gives xyflow no anchor to resolve
          against — so that edge's geometry is dropped and the loop-back is invisible.
          The `isSequence` ports above render one `Handle` PER port; a `pull_next` has
          one unnamed output, so this is a single id-less source Handle, which is the
          one xyflow resolves an absent `sourceHandle` to.
          Not connectable: the loop-back is drawn BY the layout, and a user-drawn edge
          out of a Pull next node would be a second route the runtime does not read. */}
      {!isSequence && (
        <Handle
          type="source"
          position={Position.Right}
          className="!size-2.5 !border-2 !border-brand !bg-card"
          isConnectable={false}
          isConnectableStart={false}
          isConnectableEnd={false}
        />
      )}

      {isSequence &&
        ports.map((port, idx) => {
          const topPct = ((idx + 1) / (ports.length + 1)) * 100;
          return (
            <div
              key={port}
              style={{
                position: "absolute",
                right: 0,
                top: `${topPct}%`,
                transform: "translateY(-50%)",
              }}
              className="flex items-center"
            >
              <span className="pointer-events-none mr-2 rounded bg-background/90 px-1 font-mono text-[10px] text-foreground-subtle">
                {port}
              </span>
              <Handle
                id={port}
                type="source"
                position={Position.Right}
                style={{ position: "relative", right: -5, top: 0, transform: "none" }}
                className="!size-2.5 !border-2 !border-brand !bg-card"
                isConnectable={isConnectable}
                isConnectableStart={isConnectable}
                isConnectableEnd={isConnectable}
              />
            </div>
          );
        })}
    </div>
  );
}
