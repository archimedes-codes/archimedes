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
  /** Replace the card's tag set. An EMPTY string clears it — a tag set is replaced as
   *  a unit, so `""` says "this is the set now, and it is empty" rather than being a
   *  clear that means something else. Resolves → the editor closes; rejects → it stays
   *  open with the draft. The string is forwarded as typed: the split-and-trim and the
   *  grammar refusal both belong to `Db::set_task_tags`. */
  onSaveTags: (tags: string) => Promise<void>;
  /** Reports the tags editor's open state, for the same reason `onEditingChange`
   *  exists: the dialog's Escape handler must be able to tell "an editor is open" from
   *  "nothing is", and this component owns the state the handler cannot see. */
  onTagsEditingChange: (editing: boolean) => void;
  /** Cancel the tags editor from OUTSIDE — the dialog's Escape handler, which has to be
   *  able to discard a draft the row would otherwise COMMIT on the blur that follows an
   *  Escape. Called through a ref (see `TagRow`), and the row's own Escape path does not
   *  need it: the row owns that one. */
  onTagsCancel: (cancel: () => void) => void;
  /** The client-side grammar refusal — a bad tag was typed and NO write was attempted.
   *
   *  A CALLBACK and not a rejection on `onSaveTags`, because a REJECTED call is a call:
   *  `expect(setTaskTags).not.toHaveBeenCalled()` is the assertion that says "the
   *  client refused it before the wire", and routing the refusal through `onSaveTags`
   *  would make that assertion false for the very cases it exists to make. The dialog
   *  shows it in the same `tagsError` a storage refusal lands in, so there is still one
   *  error surface per field. */
  onTagsRejected: (message: string) => void;
  moveError: string | null;
  moveNote: string | null;
  specError: string | null;
  tagsError: string | null;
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
  onSaveTags,
  onTagsEditingChange,
  onTagsCancel,
  onTagsRejected,
  moveError,
  moveNote,
  specError,
  tagsError,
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

      <TagRow
        // READ DEFENSIVELY, on the fixture-hazard the mention work measured: a strict
        // `card.tags.split(…)` reddens tests on hand-written board fixtures that omit
        // the field, and a row that arrives without it must not throw in a component
        // that renders a Properties column. `""` is the honest reading of absent.
        tags={task.tags ?? ""}
        onSave={onSaveTags}
        onEditingChange={onTagsEditingChange}
        onTagsCancel={onTagsCancel}
        onRejected={onTagsRejected}
        error={tagsError}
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

/**
 * The tag set: inert text that click-to-edits, in the same shape as `SpecPathRow`
 * below (draft-in-parent, Enter/Escape/blur, refocus after a rejected save) because
 * inventing a second edit control for one more field is the divergence that row
 * exists to avoid.
 *
 * IT EDITS A COMMA-SEPARATED STRING and shows the set comma-joined. An UNCHANGED set
 * closes without a write — and "unchanged" compares the SET, not the text, so
 * `"bug, auth"` and `"auth,bug"` are the same answer and neither is a rewrite.
 *
 * THE CLIENT CHECK IS A FAST REFUSAL AND NOTHING MORE. `tagIsWellFormed` below mirrors
 * `Db::tag_is_well_formed` (`storage/db/tags.rs`), which is the TIGHTER of the two
 * shapes the design described: every hyphen-separated segment alphanumeric, ≤40 BYTES,
 * so `a--b`, `auth-`, `-auth` and `a_b` are all refused by storage too. THE SERVER IS
 * THE AUTHORITY: the client copy exists to save a round trip on a typo, and a client
 * check LOOSER than the server's would be worse than no check at all, because it would
 * green-light a write the database then refuses. The two can drift, which is why the
 * rejection path stays honest — a string this file accepts that storage refuses comes
 * back as an error, and the editor keeps the draft.
 */
function TagRow({
  tags,
  onSave,
  onEditingChange,
  onTagsCancel,
  onRejected,
  error,
}: {
  tags: string;
  onSave: (tags: string) => Promise<void>;
  onEditingChange: (editing: boolean) => void;
  onTagsCancel: (cancel: () => void) => void;
  onRejected: (message: string) => void;
  error: string | null;
}) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(tags);
  // Mirrors `editing` for the unmount cleanup, which must read the value as of now.
  const editingRef = useRef(false);
  const reportRef = useRef(onEditingChange);
  reportRef.current = onEditingChange;
  const rejectRef = useRef(onRejected);
  rejectRef.current = onRejected;
  const cancelledRef = useRef(false);
  // Set while a save is in flight, and `saving` is its rendered mirror that disables
  // the input so newer typing cannot be discarded when the old save resolves — the
  // same race `SpecPathRow` closes.
  const savingRef = useRef(false);
  const [saving, setSaving] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const refocusRef = useRef(false);
  useEffect(() => {
    if (!saving && refocusRef.current) {
      refocusRef.current = false;
      const input = inputRef.current;
      if (!input) return;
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
    setDraft(tags);
    setEditingState(true);
  };

  // THE PARENT'S CANCEL, and it is a REF and not an effect for a reason worth stating:
  // the dialog's Escape handler cancels the draft from OUTSIDE (`cancelTagsEdit` in
  // `TaskDetailDialog.tsx`) because this row's `onBlur` COMMITS, so an Escape the row
  // received would be undone by the blur that follows it. The row cannot be told through
  // a prop, though — the parent's flag and this row's own `editing` state move together,
  // so a derived "the parent says closed" prop is `false` in exactly the case it needs to
  // be `true`. A ref to the row's own cancel is what crosses that boundary, and it reads
  // the card's tags at the moment it runs rather than closing over a render's copy.
  const cancelRef = useRef<() => void>(() => {});
  cancelRef.current = () => {
    cancelledRef.current = true;
    setDraft(tags);
    setEditingState(false);
  };
  const cancelReportRef = useRef(onTagsCancel);
  cancelReportRef.current = onTagsCancel;
  useEffect(() => {
    cancelReportRef.current(() => cancelRef.current());
  }, []);

  /** The set a comma-separated string holds: split, trimmed, empties dropped. The
   *  SAME lenient parse `Db::parse_tags` does on read, so what the editor opens with
   *  is what storage would read back out of the cell.
   *
   *  A SEGMENT THAT IS NOTHING BUT COMMAS parses to the EMPTY list, which is a legal
   *  set — so `"auth,,bug"` must NOT sneak through as `["auth","bug"]` with a write.
   *  The emptiness test therefore counts the SEGMENTS the string has, not the tags it
   *  yields. */
  const parse = (raw: string): string[] =>
    raw.split(",").map((s) => s.trim()).filter((s) => s !== "");
  const hasEmptySegment = (raw: string): boolean =>
    raw.split(",").some((s) => s.trim() === "");

  const commit = () => {
    if (cancelledRef.current || savingRef.current) return;
    const before = parse(tags);
    const next = parse(draft);
    // COMPARE THE SET, NOT THE TEXT: a rewrite that changes nothing writes nothing,
    // and it stamps `updated_at`, so a no-op write is visible as a card that says it
    // was edited when it was not.
    if (
      next.length === before.length &&
      next.every((tag, i) => tag === before[i])
    ) {
      setEditingState(false);
      return;
    }
    // THE FAST REFUSAL, reported through `onRejected` and NOT through `onSaveTags`: a
    // rejected call to `onSaveTags` would still be a CALL, and "the client refused it
    // before the wire" is only provable if the command's own mock was never reached.
    // It is not thrown either — both commit paths call `commit` synchronously, so a
    // throw would escape into React's event handler with no error boundary in the
    // dialog. THE SENTENCE IS THIS FILE'S because nothing else can say it: `commit`
    // returns synchronously, so it cannot await the refusal `Db::tag_is_well_formed`
    // would have written. A string this file ACCEPTS that storage refuses comes back
    // through `onSaveTags`'s rejection instead, with storage's own sentence — the client
    // check is a fast no-round-trip refusal on a typo, not the authority.
    //
    // Emptying the field is NOT refused — `[]` is a legal set and it means "no tags" —
    // so the grammar is checked only over the tags that SURVIVE, and a stray empty
    // segment is refused on its own (it is a typo, not a clear).
    if (next.length > 0 && (hasEmptySegment(draft) || next.some((tag) => !tagIsWellFormed(tag)))) {
      rejectRef.current(TAG_REFUSAL_MESSAGE);
      return;
    }
    savingRef.current = true;
    setSaving(true);
    void onSave(draft).then(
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
    setDraft(tags);
    setEditingState(false);
  };

  return (
    <div data-testid="property-row" data-property="tags" className="flex min-w-0 flex-col gap-1">
      <MutedCaption>Tags</MutedCaption>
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
          data-testid="tags-value"
          title={tags === "" ? "Add tags…" : tags}
          onClick={open}
          className="min-w-0 cursor-pointer break-words text-left font-mono text-ui-xs text-foreground-subtle hover:text-foreground"
        >
          {tags === "" ? (
            <span className="italic text-foreground-subtlest">Add tags…</span>
          ) : (
            // THE STORED SPELLING, VERBATIM — not re-joined after a parse. A hand-edited
            // or host-written cell (`"a, b"`, `"a,,b"`) is shown exactly as stored, so
            // the resting control cannot silently disagree with the cell it names, and
            // the parse stays where it belongs: in the equality test and the seed.
            tags
          )}
        </button>
      )}
      <IpcErrorLine error={error} />
    </div>
  );
}

/** THE CLIENT-SIDE MIRRORED GRAMMAR: every hyphen-separated segment alphanumeric,
 *  ≤40 BYTES.
 *
 *  A mirror of `Db::tag_is_well_formed` (`src-tauri/src/storage/db/tags.rs`), which
 *  is the authority. It is deliberately the STRICTER of the two shapes the design
 *  described — a hyphen must SEPARATE two alphanumeric runs, never lead, trail or
 *  double, because a tag is resolved by a `#` Mention token and has to survive that
 *  tokenizer (`TASK_MENTION_RE`, `src/lib/skills.ts`). Byte length and not character
 *  length: the storage cap counts bytes, and a multi-byte character is outside the
 *  alphabet before the cap is ever reached, so the two cannot disagree about what a
 *  40-byte tag is.
 *
 *  WHY IT IS WRITTEN AS A SPLIT AND NOT AS ONE REGEX: the obvious one-liner,
 *  `/^[a-z0-9][a-z0-9-]*[a-z0-9]$|^[a-z0-9]$/`, ACCEPTS `a--b` — a leading `[a-z0-9]`,
 *  a run that may hold hyphens, then a trailing `[a-z0-9]`, with nothing between the
 *  two hyphens to forbid. Measured, not reasoned about: that regex returned `true` for
 *  `a--b`, which is exactly the case the storage predicate refuses and exactly the
 *  failure this mirror exists to prevent (a client check LOOSER than the server's
 *  green-lights a write the database then refuses). The split-and-check-each-segment
 *  shape is `Db::tag_is_well_formed`'s own, so the two agree by construction rather
 *  than by coincidence. */
const tagIsWellFormed = (raw: string): boolean => {
  const first = raw.codePointAt(0);
  // No first character at all (the empty tag), so "the first is [a-z0-9]" cannot hold.
  if (first === undefined) return false;
  const isAlnum = (ch: number): boolean =>
    (ch >= 0x61 && ch <= 0x7a) || (ch >= 0x30 && ch <= 0x39);
  if (!isAlnum(first)) return false;
  // EVERY hyphen-separated segment is alphanumeric — the tokenizer's
  // `(?:-[a-z0-9]+)*` arm. This one check covers the leading hyphen (`-auth` has an
  // empty first segment), the trailing hyphen (`auth-`) and the embedded double
  // (`a--b`), which is where the one-regex spelling above went wrong.
  if (!raw.split("-").every((segment) => segment.length > 0 &&
      [...segment].every((ch) => isAlnum(ch.codePointAt(0)!)))) {
    return false;
  }
  // BYTES, matching storage: `[...raw].length` would count code points and
  // under-count a surrogate pair, though the check above already refuses one.
  return new TextEncoder().encode(raw).length <= 40;
};

/** The client's own refusal sentence, and the only one in this file. See `commit` for
 *  why it cannot be storage's. */
const TAG_REFUSAL_MESSAGE =
  "a tag is lowercase a-z, digits and hyphens, 1-40 characters";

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
