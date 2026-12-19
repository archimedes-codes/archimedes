import {
  useEffect,
  useRef,
  useState,
  type ChangeEvent,
  type ReactElement,
} from "react";
import {
  BookmarkPlusIcon,
  CheckIcon,
  ChevronDownIcon,
  DownloadIcon,
  FolderGit2Icon,
  FolderOpenIcon,
  HomeIcon,
  Trash2Icon,
  UploadIcon,
} from "lucide-react";
import type { StageWithTasks, WorkflowFileScope } from "../../lib/tauri";
import { basenameOfPath } from "../../lib/paths";
import {
  downloadWorkflowFile,
  normalizeWorkflowSlug,
  parseWorkflowDocument,
  type WorkflowDocument,
} from "../../lib/workflowFile";
import {
  snapshotSpaceWorkflow,
  useWorkflows,
  type DiscoveredWorkflowFile,
} from "../../store/workflows";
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
import { Input } from "../ui/input";
import { IpcErrorLine } from "../IpcErrorLine";
import { MutedCaption } from "../MutedCaption";
import { cn } from "../lib/utils";
import { WorkflowConfirmApplyDialog } from "./WorkflowConfirmApplyDialog";

const TOOLBAR_BTN_TOP =
  "h-8 gap-1.5 rounded-full border border-card-border bg-chat px-3 text-ui-xs font-medium text-foreground-subtle shadow-sm hover:border-border-hover hover:bg-surface-hover hover:text-foreground";
const TOOLBAR_BTN_DOCK =
  "h-8 gap-1.5 rounded-full px-2.5 text-ui-xs font-medium text-foreground-subtle hover:bg-surface-hover hover:text-foreground";

const EMPTY_FILES: DiscoveredWorkflowFile[] = [];

export function WorkflowFileActions({
  spacePath,
  currentColumns,
  placement = "bottom",
}: {
  spacePath: string;
  currentColumns: readonly StageWithTasks[];
  placement?: "top" | "bottom";
}): ReactElement {
  const isBottom = placement === "bottom";
  const TOOLBAR_BTN = isBottom ? TOOLBAR_BTN_DOCK : TOOLBAR_BTN_TOP;
  const fileWorkflows = useWorkflows(
    (s) => s.fileWorkflowsBySpace[spacePath] ?? EMPTY_FILES,
  );
  const loadFileWorkflows = useWorkflows((s) => s.loadFileWorkflows);
  const saveWorkflowToDisk = useWorkflows((s) => s.saveWorkflowToDisk);
  const deleteWorkflowFromDisk = useWorkflows((s) => s.deleteWorkflowFromDisk);

  const fileInputRef = useRef<HTMLInputElement>(null);
  const pickerRef = useRef<HTMLDivElement>(null);

  const [pickerOpen, setPickerOpen] = useState(false);
  const [saveOpen, setSaveOpen] = useState(false);
  const [saveName, setSaveName] = useState("");
  const [saveScope, setSaveScope] = useState<WorkflowFileScope>("user");
  const [saveDescription, setSaveDescription] = useState("");
  const [saving, setSaving] = useState(false);
  const [exported, setExported] = useState(false);
  const [pendingApply, setPendingApply] = useState<WorkflowDocument | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  useEffect(() => {
    void loadFileWorkflows(spacePath);
  }, [spacePath, loadFileWorkflows]);

  useEffect(() => {
    if (!pickerOpen) return;
    const onPointerDown = (e: MouseEvent) => {
      if (pickerRef.current && !pickerRef.current.contains(e.target as Node)) {
        setPickerOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setPickerOpen(false);
    };
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [pickerOpen]);

  const defaultName = basenameOfPath(spacePath) || "Workflow";
  const slugPreview = normalizeWorkflowSlug(saveName) || "workflow";
  const targetPathPreview =
    saveScope === "user"
      ? `~/.agents/workflows/${slugPreview}/workflow.json`
      : `.agents/workflows/${slugPreview}/workflow.json`;

  const projectWorkflows = fileWorkflows.filter((w) => w.scope === "project");
  const userWorkflows = fileWorkflows.filter((w) => w.scope === "user");

  const handleOpenSave = () => {
    setActionError(null);
    setPickerOpen(false);
    setSaveName(defaultName);
    setSaveDescription("");
    setSaveOpen(true);
  };

  const handleSaveSubmit = async () => {
    const trimmed = saveName.trim();
    if (!trimmed) return;
    setSaving(true);
    setActionError(null);
    try {
      const doc = await snapshotSpaceWorkflow(
        spacePath,
        trimmed,
        saveDescription.trim() || undefined,
      );
      await saveWorkflowToDisk({
        spacePath,
        scope: saveScope,
        name: trimmed,
        document: doc,
      });
      setSaveOpen(false);
    } catch (err) {
      setActionError(describeIpcError(err));
    } finally {
      setSaving(false);
    }
  };

  const handleExport = async () => {
    setActionError(null);
    try {
      const doc = await snapshotSpaceWorkflow(spacePath, defaultName);
      downloadWorkflowFile(doc);
      setExported(true);
      window.setTimeout(() => setExported(false), 1500);
    } catch (err) {
      setActionError(describeIpcError(err));
    }
  };

  const handleImportFileChange = async (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    setActionError(null);
    try {
      const text = await file.text();
      const parsed = parseWorkflowDocument(text);
      if (!parsed.ok) {
        setActionError(parsed.error);
        return;
      }
      setPendingApply(parsed.document);
    } catch (err) {
      setActionError(describeIpcError(err));
    }
  };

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

  const renderGroup = (
    title: string,
    icon: ReactElement,
    items: DiscoveredWorkflowFile[],
  ) => {
    if (items.length === 0) return null;
    return (
      <div className="flex flex-col gap-1">
        <div className="flex items-center gap-1.5 px-2 pt-1 text-[10px] font-semibold uppercase tracking-wide text-foreground-subtlest">
          {icon}
          <span>{title}</span>
        </div>
        {items.map((item) => {
          const { nodes, edges, actions } = item.document;
          const actionCount = actions?.length ?? 0;
          return (
            <div
              key={`${item.scope}:${item.slug}`}
              data-testid="workflow-file-option"
              className="group flex items-center gap-1 rounded-lg px-2 py-1.5 hover:bg-surface-hover"
            >
              <button
                type="button"
                className="flex min-w-0 flex-1 flex-col text-left"
                onClick={() => {
                  setPickerOpen(false);
                  setPendingApply(item.document);
                }}
              >
                <span className="truncate text-ui-xs font-medium text-foreground">
                  {item.document.name}
                </span>
                <span className="truncate text-[10px] text-foreground-subtlest">
                  {item.slug} · {nodes.length}{" "}
                  {nodes.length === 1 ? "stage" : "stages"}
                  {actionCount > 0
                    ? ` · ${actionCount} ${actionCount === 1 ? "action" : "actions"}`
                    : ""}{" "}
                  · {edges.length} {edges.length === 1 ? "edge" : "edges"}
                </span>
              </button>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                className="size-6 opacity-0 text-foreground-subtle transition-opacity hover:text-foreground group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100"
                aria-label={`Export ${item.document.name}`}
                title={`Export ${item.document.name}`}
                onClick={(e) => {
                  e.stopPropagation();
                  downloadWorkflowFile({
                    ...item.document,
                    exportedAt: new Date().toISOString(),
                  });
                }}
              >
                <DownloadIcon className="size-3" />
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                className="size-6 opacity-0 text-foreground-subtle transition-opacity hover:text-destructive group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100"
                aria-label={`Delete ${item.document.name}`}
                title={`Delete ${item.path}`}
                onClick={(e) => {
                  e.stopPropagation();
                  void handleDeleteDiscovered(item);
                }}
              >
                <Trash2Icon className="size-3" />
              </Button>
            </div>
          );
        })}
      </div>
    );
  };

  return (
    <div
      className={cn(
        "relative flex items-center gap-1",
        !isBottom && "flex-col items-end gap-1.5",
      )}
      data-testid="workflow-file-actions"
    >
      <div className="flex items-center gap-0.5">
        <div ref={pickerRef} className="relative">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            aria-label="Load workflow"
            aria-expanded={pickerOpen}
            className={cn(
              TOOLBAR_BTN,
              pickerOpen && "bg-brand/15 text-foreground",
            )}
            onClick={() => {
              const next = !pickerOpen;
              setPickerOpen(next);
              if (next) void loadFileWorkflows(spacePath);
            }}
          >
            <FolderOpenIcon className="size-3.5" />
            <span>Workflows</span>
            {fileWorkflows.length > 0 && (
              <span className="rounded-full bg-surface-hover px-1.5 py-0 text-[10px] text-foreground-subtle">
                {fileWorkflows.length}
              </span>
            )}
            <ChevronDownIcon
              className={cn(
                "size-3 opacity-70 transition-transform",
                isBottom && "rotate-180",
              )}
            />
          </Button>

          {pickerOpen && (
            <div
              data-testid="workflow-file-picker"
              className={cn(
                "absolute right-0 z-50 flex w-72 flex-col gap-2 rounded-xl border border-card-border bg-popover p-2 shadow-xl",
                isBottom ? "bottom-11" : "top-10",
              )}
            >
              {fileWorkflows.length === 0 ? (
                <div className="flex flex-col gap-2 px-2 py-2">
                  <MutedCaption as="p">
                    No workflows found in <code>.agents/workflows/</code> or{" "}
                    <code>~/.agents/workflows/</code> yet.
                  </MutedCaption>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="h-7 text-ui-xs"
                    onClick={handleOpenSave}
                  >
                    <BookmarkPlusIcon className="mr-1.5 size-3" />
                    Save current workflow…
                  </Button>
                </div>
              ) : (
                <div className="flex max-h-72 flex-col gap-2 overflow-y-auto">
                  {renderGroup(
                    "Project (.agents/workflows)",
                    <FolderGit2Icon className="size-3" />,
                    projectWorkflows,
                  )}
                  {renderGroup(
                    "User (~/.agents/workflows)",
                    <HomeIcon className="size-3" />,
                    userWorkflows,
                  )}
                </div>
              )}
            </div>
          )}
        </div>

        <Button
          type="button"
          variant="ghost"
          size="sm"
          aria-label="Save workflow"
          className={TOOLBAR_BTN}
          onClick={handleOpenSave}
        >
          <BookmarkPlusIcon className="size-3.5" />
          <span>Save</span>
        </Button>

        <Button
          type="button"
          variant="ghost"
          size="sm"
          aria-label="Export workflow"
          className={TOOLBAR_BTN}
          onClick={() => void handleExport()}
        >
          {exported ? (
            <CheckIcon className="size-3.5 text-success" />
          ) : (
            <DownloadIcon className="size-3.5" />
          )}
          <span>{exported ? "Exported" : "Export"}</span>
        </Button>

        <Button
          type="button"
          variant="ghost"
          size="sm"
          aria-label="Import workflow"
          className={TOOLBAR_BTN}
          onClick={() => fileInputRef.current?.click()}
        >
          <UploadIcon className="size-3.5" />
          <span>Import</span>
        </Button>

        <input
          ref={fileInputRef}
          type="file"
          accept=".json,.workflow.json,application/json"
          aria-label="Import workflow JSON file"
          data-testid="workflow-import-input"
          className="hidden"
          onChange={(e) => void handleImportFileChange(e)}
        />
      </div>

      {actionError && (
        <div
          className={cn(
            "max-w-xs rounded-lg border border-border bg-popover px-2.5 py-1.5 shadow-md",
            isBottom && "absolute right-0 bottom-11 z-50",
          )}
        >
          <IpcErrorLine error={actionError} />
        </div>
      )}

      <Dialog open={saveOpen} onOpenChange={(next) => !saving && setSaveOpen(next)}>
        <DialogContent className="sm:max-w-md" data-testid="workflow-save-dialog">
          <DialogHeader>
            <DialogTitle>Save workflow</DialogTitle>
            <DialogDescription>
              Saves this Space’s stages, rules, actions, and guards as a{" "}
              <code>workflow.json</code> under <code>.agents/workflows/</code> so you can
              load or share it anywhere.
            </DialogDescription>
          </DialogHeader>
          <div className="flex flex-col gap-3">
            <label className="flex flex-col gap-1 text-ui-sm font-medium text-foreground">
              <span>Name</span>
              <Input
                value={saveName}
                onChange={(e) => setSaveName(e.target.value)}
                placeholder="e.g. Ralph Loop"
                onKeyDown={(e) => {
                  if (e.key === "Enter" && saveName.trim() !== "") {
                    e.preventDefault();
                    void handleSaveSubmit();
                  }
                }}
                autoFocus
              />
            </label>

            <div className="flex flex-col gap-1.5">
              <span className="text-ui-sm font-medium text-foreground">Save to</span>
              <div className="grid grid-cols-2 gap-1.5">
                <button
                  type="button"
                  data-testid="save-scope-user"
                  onClick={() => setSaveScope("user")}
                  className={cn(
                    "flex items-center gap-2 rounded-lg border px-2.5 py-2 text-left text-ui-xs transition-colors",
                    saveScope === "user"
                      ? "border-accent bg-accent/15 text-foreground"
                      : "border-border bg-composer text-foreground-subtle hover:border-border-hover",
                  )}
                >
                  <HomeIcon className="size-3.5 shrink-0" />
                  <div className="min-w-0">
                    <div className="font-medium">User</div>
                    <div className="truncate text-[10px] opacity-75">
                      ~/.agents/workflows
                    </div>
                  </div>
                </button>
                <button
                  type="button"
                  data-testid="save-scope-project"
                  onClick={() => setSaveScope("project")}
                  className={cn(
                    "flex items-center gap-2 rounded-lg border px-2.5 py-2 text-left text-ui-xs transition-colors",
                    saveScope === "project"
                      ? "border-accent bg-accent/15 text-foreground"
                      : "border-border bg-composer text-foreground-subtle hover:border-border-hover",
                  )}
                >
                  <FolderGit2Icon className="size-3.5 shrink-0" />
                  <div className="min-w-0">
                    <div className="font-medium">Project</div>
                    <div className="truncate text-[10px] opacity-75">
                      .agents/workflows
                    </div>
                  </div>
                </button>
              </div>
              <MutedCaption as="p" className="truncate font-mono text-[11px]">
                {targetPathPreview}
              </MutedCaption>
            </div>

            <label className="flex flex-col gap-1 text-ui-sm font-medium text-foreground">
              <span>Description (optional)</span>
              <Input
                value={saveDescription}
                onChange={(e) => setSaveDescription(e.target.value)}
                placeholder="Short note on when to use this workflow"
              />
            </label>
            {actionError && <IpcErrorLine error={actionError} />}
          </div>
          <DialogFooter>
            <Button
              type="button"
              variant="ghost"
              disabled={saving}
              onClick={() => setSaveOpen(false)}
            >
              Cancel
            </Button>
            <Button
              type="button"
              variant="default"
              disabled={saving || saveName.trim() === ""}
              onClick={() => void handleSaveSubmit()}
            >
              {saving ? "Saving…" : "Save workflow"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <WorkflowConfirmApplyDialog
        open={pendingApply !== null}
        onOpenChange={(next) => {
          if (!next) setPendingApply(null);
        }}
        spacePath={spacePath}
        document={pendingApply}
        currentColumns={currentColumns}
      />
    </div>
  );
}
