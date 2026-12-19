import { useEffect, useState, type ReactElement } from "react";
import {
  DownloadIcon,
  FolderGit2Icon,
  HomeIcon,
  PlayIcon,
  Trash2Icon,
} from "lucide-react";
import {
  downloadWorkflowFile,
  type SavedWorkflowPreset,
  type WorkflowDocument,
} from "../../lib/workflowFile";
import { useTasks } from "../../store/tasks";
import {
  useWorkflows,
  type DiscoveredWorkflowFile,
} from "../../store/workflows";
import { Button } from "../ui/button";
import { MutedCaption } from "../MutedCaption";
import { IpcErrorLine } from "../IpcErrorLine";
import { describeIpcError } from "../../lib/ipcError";
import { cn } from "../lib/utils";
import { PANEL_SECTION } from "./settingsStyles";
import { WorkflowConfirmApplyDialog } from "./WorkflowConfirmApplyDialog";

const EMPTY_COLUMNS: never[] = [];
const EMPTY_FILES: DiscoveredWorkflowFile[] = [];

export function WorkflowLibrarySection({
  spacePath,
}: {
  spacePath: string;
}): ReactElement {
  const fileWorkflows = useWorkflows(
    (s) => s.fileWorkflowsBySpace[spacePath] ?? EMPTY_FILES,
  );
  const loadFileWorkflows = useWorkflows((s) => s.loadFileWorkflows);
  const deleteWorkflowFromDisk = useWorkflows((s) => s.deleteWorkflowFromDisk);
  const presets = useWorkflows((s) => s.presets);
  const deletePreset = useWorkflows((s) => s.deletePreset);
  const currentColumns = useTasks(
    (s) => s.boardsBySpace[spacePath] ?? EMPTY_COLUMNS,
  );

  const [pendingApply, setPendingApply] = useState<WorkflowDocument | null>(null);
  // THE DISK-DELETION FAILURE, rendered here rather than discarded. This component's own
  // handler `void`ed the promise, so a refused unlink (a permissions error, a file that
  // moved) left the row on screen with no explanation — while the store had correctly
  // KEPT it. `WorkflowFileActions.handleDeleteDiscovered` is the handler to copy and the
  // one the reviewer named; the difference is that this section has no error line of its
  // own, so it gets one.
  const [actionError, setActionError] = useState<string | null>(null);

  const handleDeleteDiscovered = async (item: DiscoveredWorkflowFile) => {
    setActionError(null);
    try {
      await deleteWorkflowFromDisk({
        spacePath,
        scope: item.scope,
        slug: item.slug,
      });
    } catch (err) {
      setActionError(describeIpcError(err));
    }
  };

  useEffect(() => {
    void loadFileWorkflows(spacePath);
  }, [spacePath, loadFileWorkflows]);

  const handleExportDoc = (name: string, doc: WorkflowDocument) => {
    downloadWorkflowFile({
      ...doc,
      name,
      exportedAt: new Date().toISOString(),
    });
  };

  const handleExportPreset = (preset: SavedWorkflowPreset) => {
    handleExportDoc(preset.name, preset.document);
  };

  const totalCount = fileWorkflows.length + presets.length;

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
        {totalCount > 0 && <MutedCaption>{totalCount}</MutedCaption>}
      </div>

      {actionError !== null && (
        <IpcErrorLine error={actionError} className="text-ui-xs" />
      )}

      {totalCount === 0 ? (
        <MutedCaption as="p">
          No saved workflows yet. Use Save in the top toolbar to write a{" "}
          <code>workflow.json</code> to <code>~/.agents/workflows/</code> or{" "}
          <code>.agents/workflows/</code>.
        </MutedCaption>
      ) : (
        <ul className="flex flex-col gap-2">
          {fileWorkflows.map((item) => {
            const { nodes, edges, actions, settings } = item.document;
            const actionCount = actions?.length ?? 0;
            return (
              <li
                key={`${item.scope}:${item.slug}`}
                data-testid="saved-workflow-item"
                className="flex flex-col gap-2 rounded-lg border border-border bg-panel p-2.5"
              >
                <div className="flex min-w-0 items-start justify-between gap-2">
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5">
                      <p className="truncate text-ui-sm font-medium text-foreground">
                        {item.document.name}
                      </p>
                      <span
                        className="inline-flex shrink-0 items-center gap-1 rounded-full border border-border bg-composer px-1.5 py-0.5 text-[10px] text-foreground-subtle"
                        title={item.path}
                      >
                        {item.scope === "project" ? (
                          <FolderGit2Icon className="size-2.5" />
                        ) : (
                          <HomeIcon className="size-2.5" />
                        )}
                        {item.scope === "project" ? "Project" : "User"}
                      </span>
                    </div>
                    {item.document.description && (
                      <p className="mt-0.5 line-clamp-2 text-ui-xs text-foreground-subtle">
                        {item.document.description}
                      </p>
                    )}
                    <MutedCaption as="p" className="mt-0.5">
                      {nodes.length} {nodes.length === 1 ? "stage" : "stages"}
                      {actionCount > 0
                        ? ` · ${actionCount} ${actionCount === 1 ? "action" : "actions"}`
                        : ""}{" "}
                      · {edges.length} {edges.length === 1 ? "edge" : "edges"}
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
                    aria-label={`Apply ${item.document.name}`}
                    onClick={() => setPendingApply(item.document)}
                  >
                    <PlayIcon className="size-3" />
                    <span>Apply</span>
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    className="size-7 text-foreground-subtle hover:text-foreground"
                    aria-label={`Export ${item.document.name}`}
                    title={`Export ${item.document.name} (.workflow.json)`}
                    onClick={() => handleExportDoc(item.document.name, item.document)}
                  >
                    <DownloadIcon className="size-3.5" />
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    className="size-7 text-foreground-subtle hover:text-destructive"
                    aria-label={`Delete ${item.document.name}`}
                    title={`Delete ${item.path}`}
                    onClick={() => void handleDeleteDiscovered(item)}
                  >
                    <Trash2Icon className="size-3.5" />
                  </Button>
                </div>
              </li>
            );
          })}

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
