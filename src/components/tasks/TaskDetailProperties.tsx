import { useEffect, useRef, useState } from "react";
import { BellRingIcon, CheckIcon, CopyIcon, MailIcon } from "lucide-react";
import { IpcErrorLine } from "../IpcErrorLine";
import { MutedCaption } from "../MutedCaption";
import { SessionStatusMark } from "../SessionStatusMark";
import { moneyOf } from "../SessionCostLine";
import { Button } from "../ui/button";
import { Input } from "../ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../ui/select";
import { absoluteTimeFromInstant, relativeTimeFromInstant } from "../../lib/sessionTime";
import { cardMarkOf } from "../../lib/sessionStatusRollup";
import { cn } from "../lib/utils";
import { useCopyButton } from "../../hooks/useCopyButton";
import type { SessionStatus } from "../../hooks/useSessionStatus";
import type { MailSpaceLink, StageWithTasks, TaskRow } from "../../lib/tauri";

export interface TaskDetailPropertiesProps {
  task: TaskRow;
  /** Stage `<Select>` options, in the given order. */
  columns: readonly StageWithTasks[] | undefined;
  /** `spacePath === null` disables the Stage control. */
  stageDisabled: boolean;
  /** The session rollup. Fed to `cardMarkOf`, which refuses anything but waiting/running. */
  status: SessionStatus | null;
  ready: boolean;
  sessionCount: number;
  /** `null` prints no money; `0` prints `$0.00` (ADR 0082). */
  costUsd: number | null;
  /** Fired with the NEW slug only when it differs from `task.stageSlug`. */
  onMoveStage: (toStageSlug: string) => Promise<void>;
  /** `null` clears. Resolves → the editor closes; rejects → it stays open. */
  onSaveSpecPath: (specPath: string | null) => Promise<void>;
  onEditingChange: (editing: boolean) => void;
  moveError: string | null;
  moveNote: string | null;
  specError: string | null;
  linkedMail?: readonly MailSpaceLink[];
  /** False when Mail Mode is switched off in Settings: the chips stay VISIBLE (a
   *  link the person created is not deleted by hiding a mode) but are inert and
   *  say why, so the control is not a silent no-op. */
  mailOpenable?: boolean;
  onOpenMailThread?: (accountId: string, threadId: string) => void;
}

/**
 * The Properties column: Stage, Status, Activity, spec path, Updated/Created and the id.
 *
 * Props-only. It reads no store and calls no IPC. The dialog wires every outward effect.
 * It is an `<aside>` with NO `overflow-*`: the one scroller in the modal is `detail-scroll`.
 */
export function TaskDetailProperties({
  task,
  columns,
  stageDisabled,
  status,
  ready,
  sessionCount,
  costUsd,
  onMoveStage,
  onSaveSpecPath,
  onEditingChange,
  moveError,
  moveNote,
  specError,
  linkedMail,
  mailOpenable = true,
  onOpenMailThread,
}: TaskDetailPropertiesProps) {
  const mark = cardMarkOf({ sessionStatus: status, ready });
  const money = moneyOf(costUsd);
  // A slug with no column still needs an option, so `SelectValue` shows the slug.
  const hasColumn = columns?.some((c) => c.stage.slug === task.stageSlug) ?? false;
  const activeLinkedMail =
    linkedMail?.filter((link) => link.state !== "dismissed") ?? [];

  return (
    <aside
      data-testid="task-properties"
      className="flex min-w-0 shrink-0 flex-col gap-3.5 break-words border-t border-border pt-3 md:w-64 md:shrink-0 md:border-t-0 md:border-l md:pt-0 md:pl-5"
    >
      <div data-testid="property-row" data-property="stage" className="flex min-w-0 flex-col gap-1">
        <MutedCaption>Stage</MutedCaption>
        <Select
          value={task.stageSlug}
          onValueChange={(next) => {
            if (next !== task.stageSlug) void onMoveStage(next);
          }}
          disabled={stageDisabled}
        >
          <SelectTrigger aria-label="Stage" className="w-full min-w-0" size="sm">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {columns?.map((c) => (
              <SelectItem key={c.stage.slug} value={c.stage.slug}>
                {c.stage.label}
              </SelectItem>
            ))}
            {!hasColumn && (
              <SelectItem value={task.stageSlug}>{task.stageSlug}</SelectItem>
            )}
          </SelectContent>
        </Select>
        <IpcErrorLine error={moveError} />
        {moveNote !== null && (
          <div role="status" data-testid="move-note" className="text-ui-sm text-foreground">
            {moveNote}
          </div>
        )}
      </div>

      {mark !== null && (
        <div data-testid="property-row" data-property="status" className="flex min-w-0 flex-col gap-1">
          <MutedCaption>Status</MutedCaption>
          {mark === "ready" ? (
            <span className="flex items-center gap-1.5 text-ui-sm text-foreground">
              <BellRingIcon
                aria-hidden
                data-testid="property-ready-glyph"
                className="size-3.5 shrink-0 text-warning"
              />
              Ready
            </span>
          ) : (
            <span className="flex items-center gap-1.5 text-ui-sm text-foreground">
              <SessionStatusMark
                status={mark}
                size={16}
                dotSize={8}
                testId="property-status-mark"
              />
              {mark === "waiting" ? "Waiting for you" : "Running"}
            </span>
          )}
        </div>
      )}

      <div data-testid="property-row" data-property="activity" className="flex min-w-0 flex-col gap-1">
        <MutedCaption>Activity</MutedCaption>
        <span className="text-ui-sm text-foreground-subtle">
          {sessionCount} {sessionCount === 1 ? "session" : "sessions"}
          {money !== null && <> · {money}</>}
        </span>
      </div>

      <SpecPathRow
        specPath={task.specPath}
        onSave={onSaveSpecPath}
        onEditingChange={onEditingChange}
        error={specError}
      />

      {activeLinkedMail.length > 0 && (
        <div
          data-testid="property-row"
          data-property="linked-mail"
          className="flex min-w-0 flex-col gap-1"
        >
          <MutedCaption>Linked mail</MutedCaption>
          <div className="flex min-w-0 flex-col gap-1">
            {activeLinkedMail.map((link) => (
              <button
                key={link.id}
                type="button"
                data-testid="linked-mail-chip"
                // DISABLED, NOT HIDDEN, AND NOT SILENT. The link is a thing the
                // person created, so hiding the row would read as data loss when
                // the cause is a switch in Settings; and leaving it clickable
                // would be worse, because `openThreadFromDeepLink` refuses the
                // handoff while Mail is off and the click would do nothing at
                // all. `disabled` removes it from the tab order, and the title
                // says WHY. Both the `disabled` attribute and the guard are
                // kept: the guard is the backstop for any other caller.
                disabled={!mailOpenable}
                title={
                  mailOpenable
                    ? link.reason || `Open mail thread ${link.threadId}`
                    : "Mail is switched off in Settings"
                }
                onClick={() => {
                  if (mailOpenable) onOpenMailThread?.(link.accountId, link.threadId);
                }}
                className={cn(
                  "flex min-w-0 items-center gap-1.5 rounded-md border border-border bg-surface px-2 py-1 text-left text-ui-xs text-foreground-subtle transition-colors",
                  // `cursor-pointer` and the hover ink only when it can be used:
                  // an affordance must not promise what the control will not do.
                  mailOpenable
                    ? "cursor-pointer hover:bg-surface-hover hover:text-foreground"
                    : "cursor-not-allowed opacity-60",
                )}
              >
                <MailIcon aria-hidden className="size-3 shrink-0" />
                <span className="min-w-0 flex-1 truncate">
                  {link.reason || link.threadId}
                </span>
              </button>
            ))}
          </div>
        </div>
      )}

      <div className="grid grid-cols-2 gap-3 border-t border-border pt-3">
        <div data-testid="property-row" data-property="updated" className="flex min-w-0 flex-col gap-1">
          <MutedCaption>Updated</MutedCaption>
          <span
            className="text-ui-sm tabular-nums text-foreground-subtle"
            title={absoluteTimeFromInstant(task.updatedAt)}
          >
            {relativeTimeFromInstant(task.updatedAt)}
          </span>
        </div>

        <div data-testid="property-row" data-property="created" className="flex min-w-0 flex-col gap-1">
          <MutedCaption>Created</MutedCaption>
          <span
            className="text-ui-sm tabular-nums text-foreground-subtle"
            title={absoluteTimeFromInstant(task.createdAt)}
          >
            {relativeTimeFromInstant(task.createdAt)}
          </span>
        </div>
      </div>

      <IdRow id={task.id} />
    </aside>
  );
}

/** The spec path: inert text that click-to-edits. Not a `FileChip` (ADR 0101). */
function SpecPathRow({
  specPath,
  onSave,
  onEditingChange,
  error,
}: {
  specPath: string | null;
  onSave: (specPath: string | null) => Promise<void>;
  onEditingChange: (editing: boolean) => void;
  error: string | null;
}) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(specPath ?? "");
  // Mirrors `editing` for the unmount cleanup, which must read the value as of now.
  const editingRef = useRef(false);
  const reportRef = useRef(onEditingChange);
  reportRef.current = onEditingChange;
  const cancelledRef = useRef(false);
  // Set while a save is in flight. `saving` is the rendered mirror that disables the
  // input, so newer typing cannot be discarded when the old save resolves (Greptile P2).
  const savingRef = useRef(false);
  const [saving, setSaving] = useState(false);
  // The input, and a one-shot request to refocus it after a rejected save (see TaskDetailHeader:
  // a disabled input drops its focus, and it must be handed back once enabled again).
  const inputRef = useRef<HTMLInputElement>(null);
  const refocusRef = useRef(false);
  useEffect(() => {
    if (!saving && refocusRef.current) {
      refocusRef.current = false;
      const input = inputRef.current;
      if (!input) return;
      // Only take focus back when the user has NOT moved it to another control while the save
      // was pending. A disabled input drops focus to <body>, and the dialog wrapper is the
      // other "nothing chosen" landing. Anything else is a deliberate choice; keep it.
      const active = document.activeElement;
      const dialog = input.closest('[role="dialog"]');
      if (!active || active === document.body || active === dialog) input.focus();
    }
  }, [saving]);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const setEditingState = (next: boolean) => {
    if (editingRef.current === next) return;
    editingRef.current = next;
    setEditing(next);
    reportRef.current(next);
  };

  useEffect(
    () => () => {
      if (editingRef.current) reportRef.current(false);
    },
    [],
  );

  const open = () => {
    cancelledRef.current = false;
    setDraft(specPath ?? "");
    setEditingState(true);
  };

  const commit = () => {
    if (cancelledRef.current || savingRef.current) return;
    const trimmed = draft.trim();
    const next = trimmed === "" ? null : trimmed;
    if (next === (specPath ?? null)) {
      setEditingState(false);
      return;
    }
    savingRef.current = true;
    setSaving(true);
    void onSave(next).then(
      () => {
        savingRef.current = false;
        if (mounted.current) setSaving(false);
        setEditingState(false);
      },
      () => {
        savingRef.current = false;
        refocusRef.current = true;
        if (mounted.current) setSaving(false);
      },
    );
  };

  const cancel = () => {
    cancelledRef.current = true;
    setDraft(specPath ?? "");
    setEditingState(false);
  };

  return (
    <div data-testid="property-row" data-property="spec" className="flex min-w-0 flex-col gap-1">
      <MutedCaption>Spec path</MutedCaption>
      {editing ? (
        <Input
          ref={inputRef}
          size="sm"
          autoFocus
          className="font-mono"
          value={draft}
          disabled={saving}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === "Enter") {
              e.preventDefault();
              commit();
            } else if (e.key === "Escape") {
              cancel();
            }
          }}
          onBlur={commit}
        />
      ) : (
        <button
          type="button"
          data-testid="spec-path-value"
          title={specPath ?? "Add spec path…"}
          onClick={open}
          className="min-w-0 cursor-pointer break-all text-left font-mono text-ui-xs text-foreground-subtle hover:text-foreground"
        >
          {specPath || <span className="italic text-foreground-subtlest">Add spec path…</span>}
        </button>
      )}
      <IpcErrorLine error={error} />
    </div>
  );
}

/** The task id, as text, with a copy control. The id is the key; the number is the label. */
function IdRow({ id }: { id: string }) {
  const { copied, copy } = useCopyButton(id);
  return (
    <div data-testid="property-row" data-property="id" className="flex min-w-0 flex-col gap-1">
      <MutedCaption>ID</MutedCaption>
      <div className="flex min-w-0 items-center gap-1">
        <span
          data-testid="task-id-value"
          title={id}
          className="min-w-0 truncate font-mono text-ui-xs text-foreground-subtle"
        >
          {id}
        </span>
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          title="Copy task ID"
          onClick={copy}
        >
          {copied ? <CheckIcon /> : <CopyIcon />}
          <span className="sr-only">{copied ? "Copied" : "Copy task ID"}</span>
        </Button>
      </div>
    </div>
  );
}
