import { useRef, useState, type ChangeEvent, type ReactElement } from "react";
import {
  BookmarkPlusIcon,
  CheckIcon,
  DownloadIcon,
  UploadIcon,
} from "lucide-react";
import type { StageWithTasks } from "../../lib/tauri";
import { basenameOfPath } from "../../lib/paths";
import {
  downloadWorkflowFile,
  parseWorkflowDocument,
  type WorkflowDocument,
} from "../../lib/workflowFile";
import { snapshotSpaceWorkflow, useWorkflows } from "../../store/workflows";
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
import { WorkflowConfirmApplyDialog } from "./WorkflowConfirmApplyDialog";

const TOOLBAR_BTN =
  "h-7 gap-1.5 rounded-lg border border-card-border bg-chat px-2.5 text-ui-xs font-medium text-foreground-subtle shadow-sm hover:border-border-hover hover:bg-surface-hover hover:text-foreground";

export function WorkflowFileActions({
  spacePath,
  currentColumns,
}: {
  spacePath: string;
  currentColumns: readonly StageWithTasks[];
}): ReactElement {
  const savePreset = useWorkflows((s) => s.savePreset);
  const fileInputRef = useRef<HTMLInputElement>(null);

  const [saveOpen, setSaveOpen] = useState(false);
  const [saveName, setSaveName] = useState("");
  const [saveDescription, setSaveDescription] = useState("");
  const [saving, setSaving] = useState(false);
  const [exported, setExported] = useState(false);
  const [pendingImport, setPendingImport] = useState<WorkflowDocument | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  const defaultName = basenameOfPath(spacePath) || "Workflow";

  const handleOpenSave = () => {
    setActionError(null);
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
      savePreset(trimmed, doc);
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
      setPendingImport(parsed.document);
    } catch (err) {
      setActionError(describeIpcError(err));
    }
  };

  return (
    <div className="flex flex-col items-end gap-1.5" data-testid="workflow-file-actions">
      <div className="flex items-center gap-1.5">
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
        <div className="max-w-xs rounded-lg border border-border bg-popover px-2.5 py-1.5 shadow-md">
          <IpcErrorLine error={actionError} />
        </div>
      )}

      <Dialog open={saveOpen} onOpenChange={(next) => !saving && setSaveOpen(next)}>
        <DialogContent className="sm:max-w-md" data-testid="workflow-save-dialog">
          <DialogHeader>
            <DialogTitle>Save workflow preset</DialogTitle>
            <DialogDescription>
              Save this Space’s columns, transitions, positions, and guards to reuse in
              any Space or export as a <code>.workflow.json</code> file.
            </DialogDescription>
          </DialogHeader>
          <div className="flex flex-col gap-3">
            <label className="flex flex-col gap-1 text-ui-sm font-medium text-foreground">
              <span>Name</span>
              <Input
                value={saveName}
                onChange={(e) => setSaveName(e.target.value)}
                placeholder="e.g. Feature Delivery"
                onKeyDown={(e) => {
                  if (e.key === "Enter" && saveName.trim() !== "") {
                    e.preventDefault();
                    void handleSaveSubmit();
                  }
                }}
                autoFocus
              />
            </label>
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
              {saving ? "Saving…" : "Save preset"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <WorkflowConfirmApplyDialog
        open={pendingImport !== null}
        onOpenChange={(next) => {
          if (!next) setPendingImport(null);
        }}
        spacePath={spacePath}
        document={pendingImport}
        currentColumns={currentColumns}
      />
    </div>
  );
}
