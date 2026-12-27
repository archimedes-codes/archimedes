import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  changeSessionExecutionDirectory,
  type SessionExecutionDirectoryResult,
} from "../lib/tauri";
import { useAsyncAction } from "../hooks/useAsyncAction";
import { useAcceptedExecutionDirectory, isOutsideIdentity } from "../store/executionDirectory";
import { useRemoteTarget } from "../store/remoteTarget";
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
import { describeIpcError } from "../lib/ipcError";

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
  const [relativePath, setRelativePath] = useState("");
  const [approvedOutsideSpace, setApprovedOutsideSpace] = useState(false);
  const [approvalRequired, setApprovalRequired] = useState(false);
  const { busy, error, run, clearError } = useAsyncAction({ guard: true });
  const isRemote = useRemoteTarget((s) => s.activeTarget.kind === "remote");
  const outside = isRemote
    ? approvalRequired
    : approvalRequired || isOutsideIdentity(identityCwd, cwd);
  const remoteReference = isRemote ? relativePath.trim() : null;

  const pickDirectory = async () => {
    if (isRemote) return;
    try {
      const selected = await open({ directory: true, multiple: false });
      if (typeof selected === "string") {
        setCwd(selected);
        setApprovedOutsideSpace(false);
        setApprovalRequired(false);
        clearError();
      }
    } catch {
      // The picker is unavailable in jsdom/plain browser; typed paths work.
    }
  };

  const submit = () => {
    if ((!isRemote && !cwd.trim()) || (isRemote && remoteReference === null)) {
      return Promise.resolve();
    }
    let approvalRefusal = false;
    return run(async () => {
      try {
        const result = isRemote
          ? await changeSessionExecutionDirectory(
              sessionId,
              null,
              approvedOutsideSpace,
              remoteReference,
            )
          : await changeSessionExecutionDirectory(
              sessionId,
              cwd,
              approvedOutsideSpace,
            );
        onAccepted?.(result);
        onClose();
      } catch (error) {
        approvalRefusal = /outside the session Space/i.test(describeIpcError(error));
        throw error;
      }
    }).then(() => {
      // Only an outside-Space refusal exposes approval. Other failures keep
      // the dialog open without offering an irrelevant approval action.
      if (approvalRefusal) setApprovalRequired(true);
    });
  };

  const updatePath = (value: string) => {
    setCwd(value);
    setApprovedOutsideSpace(false);
    setApprovalRequired(false);
    clearError();
  };

  return (
    <Dialog open onOpenChange={(next) => !next && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Change execution directory</DialogTitle>
          <DialogDescription>
            {isRemote
              ? "Choose a target-local directory relative to the session's Space. The target validates and resolves the path."
              : "The session stays in its Space. Only its accepted execution directory changes."}
          </DialogDescription>
        </DialogHeader>
        {isRemote ? (
            <label className="flex flex-col gap-1 text-ui-base">
              Relative directory
              <Input
                value={relativePath}
                onChange={(event) => {
                  setRelativePath(event.target.value);
                  setApprovedOutsideSpace(false);
                  setApprovalRequired(false);
                  clearError();
                }}
                placeholder="nested/work"
              />
            </label>
          ) : (
          <label className="flex flex-col gap-1 text-ui-base">
            Directory
            <div className="flex gap-2">
              <Input
                value={cwd}
                onChange={(event) => updatePath(event.target.value)}
                placeholder="/path/to/project"
                className="flex-1"
              />
              <Button type="button" variant="outline" size="sm" onClick={() => void pickDirectory()}>
                Browse…
              </Button>
            </div>
          </label>
        )}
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
          <Button
            onClick={() => void submit()}
            disabled={
              busy ||
              (!isRemote && !cwd.trim()) ||
              (isRemote && remoteReference === null) ||
              (outside && !approvedOutsideSpace)
            }
          >
            {busy ? "Changing…" : "Change directory"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
