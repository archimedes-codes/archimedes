import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  changeSessionExecutionDirectory,
  type SessionExecutionDirectoryResult,
} from "../lib/tauri";
import { useAsyncAction } from "../hooks/useAsyncAction";
import { useAcceptedExecutionDirectory, isOutsideIdentity } from "../store/executionDirectory";
import { useSessions } from "../store/sessions";
import { sessionFieldOf } from "../lib/sessionLookup";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";
import { Button } from "./ui/button";
import { Input } from "./ui/input";
import { IpcErrorLine } from "./IpcErrorLine";

export interface ChangeExecutionDirectoryDialogProps {
  sessionId: string;
  identityCwd?: string | null;
  onClose: () => void;
  onAccepted?: (result: SessionExecutionDirectoryResult) => void;
}

/** Change only the accepted execution directory. Identity cwd remains the
 *  Space grouping key; the backend validates and restarts the session. */
export default function ChangeExecutionDirectoryDialog({
  sessionId,
  identityCwd: identityCwdProp,
  onClose,
  onAccepted,
}: ChangeExecutionDirectoryDialogProps) {
  const accepted = useAcceptedExecutionDirectory(sessionId);
  const identityCwd = useSessions((s) =>
    identityCwdProp !== undefined
      ? identityCwdProp
      : sessionFieldOf(s, sessionId, "cwd") ?? null,
  );
  const [cwd, setCwd] = useState(accepted?.cwd ?? identityCwd ?? "");
  const [approvedOutsideSpace, setApprovedOutsideSpace] = useState(false);
  const { busy, error, run } = useAsyncAction({ guard: true });
  const outside = isOutsideIdentity(identityCwd, cwd);

  const pickDirectory = async () => {
    try {
      const selected = await open({ directory: true, multiple: false });
      if (typeof selected === "string") {
        setCwd(selected);
        setApprovedOutsideSpace(false);
      }
    } catch {
      // The picker is unavailable in jsdom/plain browser; typed paths work.
    }
  };

  const submit = () => {
    if (!cwd.trim()) return Promise.resolve();
    return run(async () => {
      const result = await changeSessionExecutionDirectory(
        sessionId,
        cwd,
        approvedOutsideSpace,
      );
      onAccepted?.(result);
      onClose();
    });
  };

  return (
    <Dialog open onOpenChange={(next) => !next && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Change execution directory</DialogTitle>
          <DialogDescription>
            The session stays in its Space. Only its accepted execution directory changes.
          </DialogDescription>
        </DialogHeader>
        <label className="flex flex-col gap-1 text-ui-base">
          Directory
          <div className="flex gap-2">
            <Input
              value={cwd}
              onChange={(event) => {
                setCwd(event.target.value);
                setApprovedOutsideSpace(false);
              }}
              placeholder="/path/to/project"
              className="flex-1"
            />
            <Button type="button" variant="outline" size="sm" onClick={() => void pickDirectory()}>
              Browse…
            </Button>
          </div>
        </label>
        {outside && (
          <label className="flex items-start gap-2 text-ui-sm">
            <input
              type="checkbox"
              checked={approvedOutsideSpace}
              onChange={(event) => setApprovedOutsideSpace(event.target.checked)}
            />
            Approve execution outside the session Space
          </label>
        )}
        <IpcErrorLine error={error} />
        <DialogFooter>
          <Button variant="outline" onClick={onClose} disabled={busy}>
            Cancel
          </Button>
          <Button onClick={() => void submit()} disabled={busy || !cwd.trim() || (outside && !approvedOutsideSpace)}>
            {busy ? "Changing…" : "Change directory"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
