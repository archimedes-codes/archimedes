import { useState, type FormEvent, type ReactElement } from "react";
import { PlusIcon, SparklesIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { IpcErrorLine } from "@/components/IpcErrorLine";
import { Field } from "./controls";
import { OFFICIAL_KIT_NAME, OFFICIAL_KIT_URL } from "./sourceHelpers";

interface AddSourceDialogProps {
  open: boolean;
  installing: boolean;
  showOfficialQuickInstall: boolean;
  error: string | null;
  onInstall: (url: string, branch?: string) => Promise<boolean>;
  onClose: () => void;
}

/**
 * On-demand Git source installation dialog (opened only when the user clicks
 * "+ Add source" in Settings → Sources, replacing permanently open forms).
 */
export function AddSourceDialog({
  open,
  installing,
  showOfficialQuickInstall,
  error,
  onInstall,
  onClose,
}: AddSourceDialogProps): ReactElement {
  const [url, setUrl] = useState("");
  const [branch, setBranch] = useState("");

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const ok = await onInstall(url, branch);
    if (ok) {
      setUrl("");
      setBranch("");
      onClose();
    }
  };

  const handleOfficial = async () => {
    const ok = await onInstall(OFFICIAL_KIT_URL);
    if (ok) {
      setUrl("");
      setBranch("");
      onClose();
    }
  };

  return (
    <Dialog open={open} onOpenChange={(nextOpen) => !nextOpen && onClose()}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>Add Git source</DialogTitle>
          <DialogDescription>
            Sync skills, agents, and workflows from any Git repository into your
            global Archimedes directories.
          </DialogDescription>
        </DialogHeader>

        {showOfficialQuickInstall ? (
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-m3-outline-variant bg-m3-surface-low px-3.5 py-2.5">
            <div className="flex min-w-0 items-center gap-2 text-ui-sm text-foreground">
              <SparklesIcon
                className="size-4 shrink-0 text-primary"
                aria-hidden="true"
              />
              <span className="truncate">
                Official starter kit (
                <span className="font-mono">{OFFICIAL_KIT_NAME}</span>)
              </span>
            </div>
            <Button
              type="button"
              variant="tonal"
              size="sm"
              disabled={installing}
              onClick={() => void handleOfficial()}
            >
              Install starter kit
            </Button>
          </div>
        ) : null}

        <form onSubmit={(e) => void handleSubmit(e)} className="space-y-3">
          <Field label="Repository URL">
            <Input
              value={url}
              onChange={(e) => setUrl(e.currentTarget.value)}
              placeholder="owner/repo or https://github.com/owner/repo.git"
              aria-label="Git remote URL"
            />
          </Field>
          <Field label="Branch (optional)">
            <Input
              value={branch}
              onChange={(e) => setBranch(e.currentTarget.value)}
              placeholder="Default branch"
              aria-label="Branch"
            />
          </Field>

          {error ? <IpcErrorLine error={error} /> : null}

          <DialogFooter>
            <Button type="button" variant="ghost" onClick={onClose}>
              Cancel
            </Button>
            <Button
              type="submit"
              disabled={installing || url.trim() === ""}
            >
              <PlusIcon className="size-4" aria-hidden="true" />
              {installing ? "Installing…" : "Install"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
