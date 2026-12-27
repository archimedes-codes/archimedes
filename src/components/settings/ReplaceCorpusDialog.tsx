import { useEffect, useRef, useState } from "react";
import type { ReactElement } from "react";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { leverReplaceCorpus } from "@/lib/tauri";
import type {
  LeverReplaceErrorKind,
  LeverReplaceOutcome,
} from "@/lib/tauri";
import { describeIpcError } from "@/lib/ipcError";

/** The Replace-specific advice shown in addition to Rust's own sentence. */
const REPLACE_ADVICE: Record<LeverReplaceErrorKind, string> = {
  lever_not_enrolled:
    "Enrol an encryption password or unlock the vault, then retry Replace.",
  lever_not_paired: "Pair this device with a Lever deployment first.",
  lever_ownerless: "Re-pair this device with an owned Lever account.",
  lever_enrol_unauthenticated: "Lever rejected this credential; pair again.",
  lever_enrol_forbidden: "This device has no user on the Lever deployment.",
  lever_enrol_seal: "The stored vault row cannot be read by this build.",
  lever_snapshot_unsupported:
    "Update lever to a version that serves the sync snapshot endpoint, then retry Replace.",
  lever_snapshot_incomplete:
    "Retry Replace to create a fresh snapshot; no local changes were made.",
  lever_snapshot_invalid:
    "The snapshot was not valid; no local changes were made. Check the vault enrolment, Lever deployment, and any required local Space links.",
  lever_replace_conflict:
    "A dependent local record would be orphaned; no local changes were made. Resolve the dependency before retrying.",
  lever_cursor_ahead:
    "Create a fresh snapshot whose boundary is at or beyond the stored cursor, then retry Replace; the cursor is not rewound.",
  lever_unreachable: "The deployment could not be reached; no local changes were made.",
};

interface IpcRefusal {
  kind: string | null;
  message: string;
}

/** Read Rust's `{kind, message}` envelope without losing its sentence. */
function readRefusal(error: unknown): IpcRefusal {
  if (error !== null && typeof error === "object") {
    const record = error as Record<string, unknown>;
    const kind = record["kind"];
    const message = record["message"];
    return {
      kind: typeof kind === "string" ? kind : null,
      message:
        typeof message === "string" && message.length > 0
          ? message
          : describeIpcError(error),
    };
  }
  return { kind: null, message: describeIpcError(error) };
}

export interface ReplaceCorpusDialogProps {
  open: boolean;
  onClose: () => void;
  onReplaced?: (outcome: LeverReplaceOutcome) => void;
}

/**
 * The explicit confirmation for the destructive whole-corpus Replace.
 *
 * Opening this dialog performs no IPC. Only the destructive footer button calls
 * `leverReplaceCorpus`; Cancel, Escape, and the overlay are idle exits. While the
 * request is busy, all of those exits and the confirm button are closed to the
 * user, and a ref guards against a double click before React's busy render.
 */
export default function ReplaceCorpusDialog({
  open,
  onClose,
  onReplaced,
}: ReplaceCorpusDialogProps): ReactElement {
  const [busy, setBusy] = useState(false);
  const [refusal, setRefusal] = useState<IpcRefusal | null>(null);
  const busyRef = useRef(false);

  useEffect(() => {
    if (open) setRefusal(null);
  }, [open]);

  const confirm = async () => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setRefusal(null);
    try {
      const outcome = await leverReplaceCorpus();
      onReplaced?.(outcome);
      onClose();
    } catch (error) {
      // Keep Rust's message verbatim. The advice is additional context, not a
      // replacement for the refusal the backend actually returned.
      setRefusal(readRefusal(error));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const advice =
    refusal?.kind === null || refusal === null
      ? undefined
      : REPLACE_ADVICE[refusal.kind as LeverReplaceErrorKind];

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen && !busyRef.current) onClose();
      }}
    >
      <DialogContent
        showCloseButton={false}
        className="sm:max-w-md"
        onEscapeKeyDown={(event) => {
          if (busyRef.current) event.preventDefault();
        }}
        onPointerDownOutside={(event) => {
          if (busyRef.current) event.preventDefault();
        }}
      >
        <DialogHeader>
          <DialogTitle>Replace local corpus?</DialogTitle>
        </DialogHeader>
        <DialogDescription>
          Replace the synced corpus for the current Lever user. This covers
          SpaceConfig, Stage, WorkflowAction, WorkflowEdge, Task, TaskArtifact,
          and RemoteTaskSession. In-scope unsynced edits and local-only synced
          rows will be discarded.{" "}
          <strong>No backup is created. This cannot be undone.</strong>
        </DialogDescription>
        {refusal !== null && (
          <div
            role="alert"
            data-testid="replace-corpus-error"
            data-kind={advice === undefined ? undefined : refusal.kind ?? undefined}
            className="mt-2"
          >
            <p className="text-ui-sm text-destructive">{refusal.message}</p>
            {advice !== undefined && (
              <p className="mt-1 text-ui-sm text-foreground-subtle">{advice}</p>
            )}
          </div>
        )}
        <DialogFooter>
          <Button
            type="button"
            variant="ghost"
            disabled={busy}
            onClick={onClose}
          >
            Cancel
          </Button>
          <Button
            type="button"
            variant="destructive"
            disabled={busy}
            onClick={() => void confirm()}
          >
            {busy ? "Replacing…" : "Replace corpus"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
