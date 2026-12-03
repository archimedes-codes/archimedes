import { useState, type ReactElement } from "react";
import { DownloadIcon, PlayIcon, Trash2Icon } from "lucide-react";
import {
  downloadWorkflowFile,
  type SavedWorkflowPreset,
  type WorkflowDocument,
} from "../../lib/workflowFile";
import { useTasks } from "../../store/tasks";
import { useWorkflows } from "../../store/workflows";
import { Button } from "../ui/button";
import { MutedCaption } from "../MutedCaption";
import { cn } from "../lib/utils";
import { PANEL_SECTION } from "./settingsStyles";
import { WorkflowConfirmApplyDialog } from "./WorkflowConfirmApplyDialog";

const EMPTY_COLUMNS: never[] = [];

export function WorkflowLibrarySection({
  spacePath,
}: {
  spacePath: string;
}): ReactElement {
  const presets = useWorkflows((s) => s.presets);
  const deletePreset = useWorkflows((s) => s.deletePreset);
  const currentColumns = useTasks(
    (s) => s.boardsBySpace[spacePath] ?? EMPTY_COLUMNS,
  );

  const [pendingApply, setPendingApply] = useState<WorkflowDocument | null>(null);

  const handleExportPreset = (preset: SavedWorkflowPreset) => {
    downloadWorkflowFile({
      ...preset.document,
      name: preset.name,
      exportedAt: new Date().toISOString(),
    });
  };

  return (
    <section
      className={cn(PANEL_SECTION, "border-t border-border pt-4")}
      data-testid="workflow-library-section"
      aria-label="Saved workflows"
    >
      <div className="flex items-center justify-between gap-2">
        <span className="text-ui-sm font-medium text-foreground">
          Saved workflows
        </span>
        {presets.length > 0 && (
          <MutedCaption>{presets.length}</MutedCaption>
        )}
      </div>

      {presets.length === 0 ? (
        <MutedCaption as="p">
          No saved workflows yet. Use Save in the canvas toolbar to keep a reusable
          preset.
        </MutedCaption>
      ) : (
        <ul className="flex flex-col gap-2">
          {presets.map((preset) => {
            const { nodes, edges, settings } = preset.document;
            return (
              <li
                key={preset.id}
                data-testid="saved-workflow-item"
                className="flex flex-col gap-2 rounded-lg border border-border bg-panel p-2.5"
              >
                <div className="flex min-w-0 items-start justify-between gap-2">
                  <div className="min-w-0 flex-1">
                    <p className="truncate text-ui-sm font-medium text-foreground">
                      {preset.name}
                    </p>
                    {preset.document.description && (
                      <p className="mt-0.5 line-clamp-2 text-ui-xs text-foreground-subtle">
                        {preset.document.description}
                      </p>
                    )}
                    <MutedCaption as="p" className="mt-0.5">
                      {nodes.length} {nodes.length === 1 ? "stage" : "stages"} ·{" "}
                      {edges.length} {edges.length === 1 ? "edge" : "edges"}
                      {settings.strict ? " · Strict" : ""}
                    </MutedCaption>
                  </div>
                </div>

                <div className="flex items-center gap-1.5">
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="h-7 flex-1 gap-1.5 text-ui-xs"
                    aria-label={`Apply ${preset.name}`}
                    onClick={() => setPendingApply(preset.document)}
                  >
                    <PlayIcon className="size-3" />
                    <span>Apply</span>
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    className="size-7 text-foreground-subtle hover:text-foreground"
                    aria-label={`Export ${preset.name}`}
                    title={`Export ${preset.name} (.workflow.json)`}
                    onClick={() => handleExportPreset(preset)}
                  >
                    <DownloadIcon className="size-3.5" />
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    className="size-7 text-foreground-subtle hover:text-destructive"
                    aria-label={`Delete ${preset.name}`}
                    title={`Delete ${preset.name}`}
                    onClick={() => deletePreset(preset.id)}
                  >
                    <Trash2Icon className="size-3.5" />
                  </Button>
                </div>
              </li>
            );
          })}
        </ul>
      )}

      <WorkflowConfirmApplyDialog
        open={pendingApply !== null}
        onOpenChange={(next) => {
          if (!next) setPendingApply(null);
        }}
        spacePath={spacePath}
        document={pendingApply}
        currentColumns={currentColumns}
      />
    </section>
  );
}
