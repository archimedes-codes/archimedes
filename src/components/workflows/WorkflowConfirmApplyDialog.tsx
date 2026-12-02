import { useState, type ReactElement } from "react";
import { ArrowRightIcon, TriangleAlertIcon } from "lucide-react";
import type { StageWithTasks } from "../../lib/tauri";
import type { WorkflowDocument } from "../../lib/workflowFile";
import { applyWorkflowToSpace } from "../../store/workflows";
import { describeIpcError } from "../../lib/ipcError";
import { Button } from "../ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "../ui/dialog";
import { MutedCaption } from "../MutedCaption";
import { IpcErrorLine } from "../IpcErrorLine";

export function WorkflowConfirmApplyDialog({
  open,
  onOpenChange,
  spacePath,
  document,
  currentColumns,
  onApplied,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  spacePath: string;
  document: WorkflowDocument | null;
  currentColumns: readonly StageWithTasks[];
  onApplied?: () => void;
}): ReactElement | null {
  const [applying, setApplying] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!document) return null;

  const importedSlugs = new Set(document.nodes.map((n) => n.id));
  const removedColumns = currentColumns.filter(
    (c) => !importedSlugs.has(c.stage.slug),
  );
  const relocatedTaskCount = removedColumns.reduce(
    (sum, col) => sum + col.tasks.length,
    0,
  );
  const firstStageLabel = document.nodes[0]?.label ?? "the first column";

  const handleConfirm = async () => {
    setApplying(true);
    setError(null);
    try {
      await applyWorkflowToSpace(spacePath, document);
      onOpenChange(false);
      onApplied?.();
    } catch (err) {
      setError(describeIpcError(err));
    } finally {
      setApplying(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!applying) {
          setError(null);
          onOpenChange(next);
        }
      }}
    >
      <DialogContent className="sm:max-w-lg" data-testid="workflow-apply-dialog">
        <DialogHeader>
          <DialogTitle>Apply “{document.name}”?</DialogTitle>
          <DialogDescription>
            This replaces the current Space’s columns, transitions, and workflow settings
            with the imported workflow.
          </DialogDescription>
        </DialogHeader>

        <div className="flex flex-col gap-3">
          {document.description && (
            <p className="text-ui-sm text-foreground-subtle">{document.description}</p>
          )}

          <div className="rounded-lg border border-border bg-panel p-3">
            <div className="mb-2 flex flex-wrap items-center gap-2 text-ui-xs text-foreground-subtle">
              <span>
                {document.nodes.length}{" "}
                {document.nodes.length === 1 ? "stage" : "stages"}
              </span>
              <span>·</span>
              <span>
                {document.edges.length}{" "}
                {document.edges.length === 1 ? "edge" : "edges"}
              </span>
              <span>·</span>
              <span>
                Strict {document.settings.strict ? "on" : "off"}
              </span>
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              {document.nodes.map((node, idx) => (
                <span key={node.id} className="inline-flex items-center gap-1.5">
                  {idx > 0 && (
                    <ArrowRightIcon
                      className="size-3 text-foreground-subtlest"
                      aria-hidden="true"
                    />
                  )}
                  <span className="rounded-md border border-border bg-composer px-2 py-0.5 text-ui-xs font-medium text-foreground">
                    {node.label}
                  </span>
                </span>
              ))}
            </div>
          </div>

          {removedColumns.length > 0 && (
            <div className="flex items-start gap-2 rounded-lg border border-border bg-composer/60 px-3 py-2 text-ui-sm text-foreground-subtle">
              <TriangleAlertIcon
                className="mt-0.5 size-4 shrink-0 text-warning"
                aria-hidden="true"
              />
              <div className="min-w-0">
                <p>
                  {removedColumns.length}{" "}
                  {removedColumns.length === 1 ? "column" : "columns"} not in this
                  workflow will be removed (
                  {removedColumns.map((c) => c.stage.label).join(", ")}).
                </p>
                {relocatedTaskCount > 0 && (
                  <MutedCaption as="p" className="mt-0.5">
                    {relocatedTaskCount}{" "}
                    {relocatedTaskCount === 1 ? "task" : "tasks"} in removed columns will
                    be moved to “{firstStageLabel}”.
                  </MutedCaption>
                )}
              </div>
            </div>
          )}

          {error && <IpcErrorLine error={error} />}
        </div>

        <DialogFooter>
          <Button
            type="button"
            variant="ghost"
            disabled={applying}
            onClick={() => onOpenChange(false)}
          >
            Cancel
          </Button>
          <Button
            type="button"
            variant="default"
            disabled={applying}
            onClick={() => void handleConfirm()}
          >
            {applying ? "Applying…" : "Apply workflow"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
