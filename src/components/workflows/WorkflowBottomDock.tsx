import type { DragEvent, MouseEvent, ReactElement } from "react";
import {
  GitForkIcon,
  GripVerticalIcon,
  RepeatIcon,
  SlidersHorizontalIcon,
  Wand2Icon,
} from "lucide-react";

import type { StageWithTasks } from "../../lib/tauri";
import { Button } from "../ui/button";
import { cn } from "../lib/utils";
import { WorkflowFileActions } from "./WorkflowFileActions";

export const DOCK_DRAG_MIME = "application/x-archimedes-workflow-node";
export type DockNodeKind = "stage" | "sequence" | "pull_next";

export interface WorkflowBottomDockProps {
  spacePath: string;
  currentColumns: readonly StageWithTasks[];
  canTidyUp: boolean;
  workflowSettingsOpen: boolean;
  onAddStageClick: (anchor: { x: number; y: number }) => void;
  onAddActionClick: (kind: "sequence" | "pull_next") => void;
  onTidyUp: () => void;
  onToggleWorkflowSettings: () => void;
}

const DRAG_CARD_BASE =
  "group inline-flex h-9 shrink-0 cursor-grab items-center gap-1.5 whitespace-nowrap rounded-xl bg-card px-2.5 text-ui-xs font-medium text-foreground shadow-sm transition-all hover:-translate-y-0.5 hover:shadow-md active:translate-y-0 active:cursor-grabbing";

export function WorkflowBottomDock({
  spacePath,
  currentColumns,
  canTidyUp,
  workflowSettingsOpen,
  onAddStageClick,
  onAddActionClick,
  onTidyUp,
  onToggleWorkflowSettings,
}: WorkflowBottomDockProps): ReactElement {
  const handleDragStart = (kind: DockNodeKind) => (e: DragEvent<HTMLButtonElement>) => {
    e.dataTransfer.setData(DOCK_DRAG_MIME, kind);
    e.dataTransfer.effectAllowed = "copy";
  };

  const handleStageClick = (e: MouseEvent<HTMLButtonElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    onAddStageClick({ x: rect.left, y: Math.max(16, rect.top - 260) });
  };

  return (
    <div
      className="flex items-center gap-1.5 rounded-2xl border border-card-border bg-inspector/95 p-1.5 shadow-xl backdrop-blur-sm"
      data-testid="workflow-bottom-dock"
      role="toolbar"
      aria-label="Workflow controls"
    >
      {/* Draggable mini-node cards — visually distinct from the toolbar buttons */}
      <div className="flex items-center gap-1.5 pr-0.5" aria-label="Draggable nodes">
        <button
          type="button"
          draggable
          onDragStart={handleDragStart("stage")}
          onClick={handleStageClick}
          aria-label="Add Stage"
          title="Drag onto canvas or click to add a Stage"
          className={cn(
            DRAG_CARD_BASE,
            "border border-card-border hover:border-brand/70",
          )}
        >
          <GripVerticalIcon className="size-3 text-foreground-subtlest group-hover:text-foreground-subtle" />
          <span className="size-2 shrink-0 rounded-full bg-brand" aria-hidden />
          <span>Stage</span>
        </button>

        <button
          type="button"
          draggable
          onDragStart={handleDragStart("sequence")}
          onClick={() => onAddActionClick("sequence")}
          aria-label="Add Then action"
          title="Drag onto canvas or click to add a Then (Sequence) action"
          className={cn(
            DRAG_CARD_BASE,
            "border border-dashed border-brand/55 hover:border-brand",
          )}
        >
          <GripVerticalIcon className="size-3 text-foreground-subtlest group-hover:text-foreground-subtle" />
          <GitForkIcon className="size-3.5 text-brand" />
          <span>Then</span>
        </button>

        <button
          type="button"
          draggable
          onDragStart={handleDragStart("pull_next")}
          onClick={() => onAddActionClick("pull_next")}
          aria-label="Add Pull next action"
          title="Drag onto canvas or click to add a Pull next (Ralph loop) action"
          className={cn(
            DRAG_CARD_BASE,
            "border border-dashed border-brand/55 hover:border-brand",
          )}
        >
          <GripVerticalIcon className="size-3 text-foreground-subtlest group-hover:text-foreground-subtle" />
          <RepeatIcon className="size-3.5 text-brand" />
          <span>Pull next</span>
        </button>
      </div>

      <span className="mx-0.5 h-5 w-px bg-card-border" aria-hidden />

      {/* Action buttons */}
      <div className="flex items-center gap-0.5">
        <Button
          type="button"
          variant="ghost"
          size="sm"
          aria-label="Tidy up"
          title="Auto-arrange all nodes"
          aria-disabled={!canTidyUp || undefined}
          onClick={onTidyUp}
          className="h-8 gap-1.5 rounded-full px-2.5 text-ui-xs font-medium text-foreground-subtle hover:bg-surface-hover hover:text-foreground"
        >
          <Wand2Icon className="size-3.5" />
          <span>Tidy up</span>
        </Button>

        <WorkflowFileActions
          spacePath={spacePath}
          currentColumns={currentColumns}
          placement="bottom"
        />

        <Button
          type="button"
          variant="ghost"
          size="sm"
          aria-label="Workflow settings"
          title="Workflow settings (strict mode, limits, saved workflows)"
          aria-pressed={workflowSettingsOpen}
          onClick={onToggleWorkflowSettings}
          className={cn(
            "h-8 gap-1.5 rounded-full px-2.5 text-ui-xs font-medium hover:bg-surface-hover",
            workflowSettingsOpen
              ? "bg-brand/15 text-foreground"
              : "text-foreground-subtle hover:text-foreground",
          )}
        >
          <SlidersHorizontalIcon className="size-3.5" />
          <span>Settings</span>
        </Button>
      </div>
    </div>
  );
}
