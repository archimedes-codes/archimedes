import { useState } from "react";
import {
  changeSessionExecutionDirectory,
  createSessionWorktree,
  type SessionExecutionDirectoryResult,
  type SessionWorktreeResult,
} from "../lib/tauri";
import { useAsyncAction } from "../hooks/useAsyncAction";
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

export interface EnterWorktreeDialogProps {
  sessionId: string;
  identityCwd?: string | null;
  onClose: () => void;
  onAccepted?: (result: SessionExecutionDirectoryResult) => void;
}

/**
 * Create or reuse a worktree, then explicitly enter it. The first action never
 * relocates the session; the second uses the existing local execution-directory
 * command and therefore keeps identity cwd, Space membership and transcript.
 */
export default function EnterWorktreeDialog({
  sessionId,
  identityCwd: identityCwdProp,
  onClose,
  onAccepted,
}: EnterWorktreeDialogProps) {
  const identityCwd = useSessions((s) =>
    identityCwdProp !== undefined
      ? identityCwdProp
      : sessionFieldOf(s, sessionId, "cwd") ?? null,
  );
  const isRemote = useRemoteTarget((s) => s.activeTarget.kind === "remote");
  const [name, setName] = useState("session-worktree");
  const [branch, setBranch] = useState("feature/session-worktree");
  const [worktree, setWorktree] = useState<SessionWorktreeResult | null>(null);
  const [approvedOutsideSpace, setApprovedOutsideSpace] = useState(false);
  const { busy, error, run, clearError } = useAsyncAction({ guard: true });

  const updateName = (value: string) => {
    setName(value);
    setWorktree(null);
    setApprovedOutsideSpace(false);
    clearError();
  };
  const updateBranch = (value: string) => {
    setBranch(value);
    setWorktree(null);
    setApprovedOutsideSpace(false);
    clearError();
  };

  const createOrReuse = () => {
    if (isRemote || !name.trim() || !branch.trim()) return Promise.resolve();
    return run(async () => {
      const result = await createSessionWorktree(sessionId, name.trim(), branch.trim());
      if (result.sessionId !== sessionId || !result.cwd) {
        throw new Error("the worktree command returned a different session or no directory");
      }
      setWorktree(result);
      setApprovedOutsideSpace(false);
    });
  };

  const enter = () => {
    if (isRemote || !worktree) return Promise.resolve();
    if (worktree.outsideSpace && !approvedOutsideSpace) return Promise.resolve();
    return run(async () => {
      const result = await changeSessionExecutionDirectory(
        sessionId,
        worktree.cwd,
        worktree.outsideSpace,
      );
      onAccepted?.(result);
      onClose();
    });
  };

  return (
    <Dialog open onOpenChange={(next) => !next && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Enter a Git worktree</DialogTitle>
          <DialogDescription>
            {isRemote
              ? "Worktree creation is local only. Disconnect from the remote target to use this device's Git repository."
              : "Create or reuse a worktree in the app data directory. The session ID, Space identity and transcript stay unchanged; trust and cleanup are not changed."}
          </DialogDescription>
        </DialogHeader>
        {identityCwd && (
          <p className="text-ui-sm text-muted-foreground">
            Identity directory: {identityCwd}
          </p>
        )}
        <label className="flex flex-col gap-1 text-ui-base">
          Worktree name
          <Input
            value={name}
            onChange={(event) => updateName(event.target.value)}
            placeholder="session-one"
            disabled={isRemote || busy || worktree !== null}
          />
        </label>
        <label className="flex flex-col gap-1 text-ui-base">
          Branch
          <Input
            value={branch}
            onChange={(event) => updateBranch(event.target.value)}
            placeholder="feature/session-one"
            disabled={isRemote || busy || worktree !== null}
          />
        </label>
        {worktree && (
          <div className="flex flex-col gap-2 rounded-md border p-3 text-ui-sm">
            <p>
              {worktree.created ? "Created" : "Reused"} worktree on {worktree.branch}:
            </p>
            <p className="break-all font-mono text-ui-sm">{worktree.cwd}</p>
            {worktree.outsideSpace && (
              <label className="flex items-start gap-2">
                <input
                  type="checkbox"
                  checked={approvedOutsideSpace}
                  onChange={(event) => setApprovedOutsideSpace(event.target.checked)}
                />
                Approve execution outside the session Space
              </label>
            )}
          </div>
        )}
        <IpcErrorLine error={error} />
        <DialogFooter>
          <Button variant="outline" onClick={onClose} disabled={busy}>
            Cancel
          </Button>
          {worktree ? (
            <Button
              onClick={() => void enter()}
              disabled={
                busy ||
                isRemote ||
                (worktree.outsideSpace && !approvedOutsideSpace)
              }
            >
              {busy ? "Entering…" : "Enter worktree"}
            </Button>
          ) : (
            <Button
              onClick={() => void createOrReuse()}
              disabled={busy || isRemote || !name.trim() || !branch.trim()}
            >
              {busy ? "Creating…" : "Create or reuse worktree"}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
