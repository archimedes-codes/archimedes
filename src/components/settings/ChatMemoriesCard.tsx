import { useEffect, useState, type ReactElement } from "react";
import { TrashIcon } from "lucide-react";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { IpcErrorLine } from "@/components/IpcErrorLine";
import { MutedCaption } from "@/components/MutedCaption";
import { useChatMemories } from "@/store/chatMemories";
import { SettingsGroupCard, SettingsRow } from "./primitives";

/**
 * Settings → Chat's MEMORY panel (ADR 0148) — the SEE / EDIT / DELETE half of that
 * decision, mounted as the fourth card in the Chat section.
 *
 * THE SUBJECT. A memory is a short fact the model was asked to keep through the
 * `remember` host verb. The model is the only door that WRITES one; this card is the
 * only door that REMOVES one, which is why its two destructive actions are here and
 * a "Add memory" button is not: an add here would be a second door into the table
 * with no escaper and no digest behind it (`commands/chat_memories.rs`'s header says
 * exactly that of its own four commands).
 *
 * THE ROW SHAPE is `ExternalHarnessesPanel`'s: a card of rows, each row a text field
 * committed on blur, with a ghost icon button per row carrying an
 * `aria-label` that names the thing it deletes. The one difference is the commit
 * trigger — that panel's fields go through `controls.tsx`'s `TextField`, which owns
 * its own draft state; a memory is ONE body that can be long enough to want a
 * growing box, so this row uses `ui/textarea` and keeps the draft in a keyed child
 * component instead. Keyed on `row.id`, so a re-read that changes a body cannot make
 * another row's uncommitted draft follow it.
 *
 * CLEAR ALL GETS A DIALOG, NOT A SECOND CLICK. It is unrecoverable — every memory of
 * this installation's Chat workspace, at once — and `DeleteSessionDialog` /
 * `ClearDetachedSessionsDialog` are the in-repo ruling on that: the confirm names
 * the blast radius in its own title and carries a `destructive` button. It is
 * declared inline here rather than as a sibling file because it has one caller and no
 * props of its own beyond the count and the two callbacks; `ClearDetachedSessionsDialog`
 * is a separate FILE because `SessionsSection` and its test both reach for it.
 *
 * THE SINGLE DELETE IS TWO STEPS AND NOT A DIALOG (`MemoryRow`). Same ruling, smaller
 * blast radius: one memory, no undo anywhere, and a ghost trash icon that sits
 * immediately right of a `<Textarea>` — a click meant to place the caret can land on
 * it. The first click arms a `destructive` "Delete?" affordance in that row and
 * deletes nothing; the second click deletes. A dialog for one row would be more
 * ceremony than the action, and the two-step still means the click alone deletes
 * nothing, which is what `ChatMemoriesCard.test.tsx` pins of both.
 *
 * THE MOUNT READ. `useEffect(() => { void load(); }, [load])` is `ChatWorkspace`'s
 * rail idiom verbatim: nothing pushes when the model writes a new memory, so the
 * surface re-reads on mount. `load` is a stable zustand action, so the dependency
 * array cannot loop.
 *
 * The three `data-testid`s (`-row`, `-empty`, `-error`) exist so `ChatSection`'s
 * suite and this card's can find the states without reaching into a class name.
 */
export default function ChatMemoriesCard(): ReactElement {
  const memories = useChatMemories((state) => state.memories);
  const loading = useChatMemories((state) => state.loading);
  const error = useChatMemories((state) => state.error);
  const load = useChatMemories((state) => state.load);
  const remove = useChatMemories((state) => state.remove);
  const clearAll = useChatMemories((state) => state.clearAll);

  const [confirmingClear, setConfirmingClear] = useState(false);

  useEffect(() => {
    void load();
  }, [load]);

  return (
    <div data-testid="chat-memories-card">
      <SettingsGroupCard>
        <SettingsRow
          label="Chat memory"
          description={
            <>
              Short facts a chat was asked to keep — it writes them itself, with
              its remember tool, and they are injected into its later prompts. Edit
              a line to correct what it kept; nothing is sent back to any model when
              you edit or delete one here.
            </>
          }
          control={
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={memories.length === 0}
              aria-label="Clear all memories"
              onClick={() => setConfirmingClear(true)}
            >
              Clear all
            </Button>
          }
        />

        {error !== null && (
          <div data-testid="chat-memories-error" className="px-5 pb-2">
            <IpcErrorLine error={error} />
          </div>
        )}

        {loading && memories.length === 0 ? (
          <div className="border-t border-border px-5 py-3 text-ui-sm text-foreground-subtle">
            Loading memories…
          </div>
        ) : memories.length === 0 ? (
          <div
            data-testid="chat-memories-empty"
            className="border-t border-border px-5 py-3"
          >
            <MutedCaption as="p">
              No memories yet — tell a chat something worth keeping.
            </MutedCaption>
          </div>
        ) : (
          memories.map((memory) => (
            <MemoryRow
              key={memory.id}
              id={memory.id}
              body={memory.body}
              onDelete={() => void remove(memory.id)}
            />
          ))
        )}
      </SettingsGroupCard>

      {confirmingClear && (
        <ClearMemoriesDialog
          count={memories.length}
          onConfirm={() => {
            // Closes on success AND on failure (a stuck-open dialog is worse —
            // `SessionsSection`'s clear states the same rule), and the refusal is
            // already in `error` for the card above to show.
            clearAll()
              .then(() => setConfirmingClear(false))
              .catch((err) => {
                console.error("Failed to clear Chat memories:", err);
                setConfirmingClear(false);
              });
          }}
          onClose={() => setConfirmingClear(false)}
        />
      )}
    </div>
  );
}

/**
 * One memory: a `Textarea` committed on blur or Enter, and a delete that takes two
 * clicks.
 *
 * KEYED ON `memory.id` BY ITS PARENT, and that is load-bearing rather than tidiness:
 * the draft below is this component's own state, so a row's draft has to live with
 * its row. A parent that keyed on the index instead would move an uncommitted edit
 * onto whatever memory a re-read happened to sort into that slot.
 *
 * COMMITTED ON BLUR AND ON ENTER, NOT ON EVERY KEYSTROKE. A write per keystroke would
 * be a `chat_update_memory` per character and would fight the optimistic paint in
 * `store/chatMemories` (which exists precisely so a row shows what was typed before
 * the command answers). Enter commits and blurs; Shift+Enter is left to the textarea,
 * because a memory can be two lines and swallowing the newline would be a lie about
 * what was typed. An UNCHANGED body commits nothing — no round-trip that cannot
 * change anything, and no error line from a write the store would refuse for being
 * identical rather than for being wrong.
 *
 * THE DELETE IS TWO STEPS, AND NOT A DIALOG. The ghost trash icon sits immediately
 * right of a `<Textarea>`, so a click meant to place the caret can land on it — and a
 * deleted memory is unrecoverable (the store has no restore and the Rust side has no
 * `add`), which is the in-repo ruling this card's header cites for giving clear-all a
 * dialog. So the first click swaps the icon for a small `destructive` "Delete?"
 * affordance and deletes NOTHING; the second click is the delete. A one-row dialog
 * would be more ceremony than the action, and the confirm still names its own row.
 */
function MemoryRow({
  id,
  body,
  onDelete,
}: {
  id: number;
  body: string;
  onDelete: () => void;
}): ReactElement {
  const update = useChatMemories((state) => state.update);
  const [draft, setDraft] = useState(body);
  const [confirming, setConfirming] = useState(false);

  const commit = (): void => {
    if (draft === body) return;
    void update(id, draft).catch(() => {
      // Swallowed HERE on purpose: `update` rethrows so a caller that has to keep an
      // editor open can, and the refusal's sentence is in the store's `error`,
      // rendered above the rows — re-throwing out of an event handler would only
      // produce an unhandled rejection next to a line the user can already read.
    });
  };

  return (
    <div
      data-testid="chat-memories-row"
      className="flex items-start gap-2 border-t border-border px-5 py-3"
      // THE CONFIRM DOES NOT OUTLIVE ITS ROW, and the listener is on the ROW rather
      // than on the textarea's blur because React does not deliver a `blur` to a node
      // that never had focus. A mousedown anywhere else in the row — the gap beside
      // the box, a second click on the trash icon, anywhere that is not the confirm —
      // is how a person shows they have moved on, so the armed affordance goes back
      // to a ghost icon. The confirm's own click is the second step and is exempt.
      onMouseDown={(event) => {
        const target = event.target;
        if (
          target instanceof Element &&
          target.closest("button[data-confirm-delete]")
        ) {
          return;
        }
        setConfirming(false);
      }}
    >
      <Textarea
        value={draft}
        aria-label={`Memory ${id}`}
        className="min-h-0"
        onChange={(event) => setDraft(event.currentTarget.value)}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === "Enter" && !event.shiftKey) {
            event.preventDefault();
            event.currentTarget.blur();
          }
        }}
      />
      {confirming ? (
        <Button
          type="button"
          variant="destructive"
          size="sm"
          // THE ROW KEEPS ITS OWN LABEL even in the armed state: the icon it replaces
          // was the thing a screen reader reads, and a control that becomes
          // "Delete?" loses the id that said WHICH row it belongs to.
          aria-label={`Delete memory ${id}`}
          title="Delete this memory — click again to confirm"
          data-confirm-delete=""
          onClick={onDelete}
        >
          Delete?
        </Button>
      ) : (
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          aria-label={`Delete memory ${id}`}
          title="Delete this memory"
          onClick={() => setConfirming(true)}
        >
          <TrashIcon className="size-3.5" aria-hidden="true" />
        </Button>
      )}
    </div>
  );
}

/**
 * The confirm for "clear all" — the widest destructive action in Settings → Chat, and
 * unrecoverable, so it takes a dialog rather than the two-click a reversible action
 * can settle for.
 *
 * Same shape as `DeleteSessionDialog`: `ui/dialog` with `showCloseButton={false}` (no
 * ✕ — Cancel and Escape are the only exits) and a `destructive` confirm button. The
 * COUNT is in the title, because a confirm that says "clear memories?" without saying
 * how many is the one `ClearDetachedSessionsDialog` was written to avoid.
 *
 * Presentational only: no store, no IPC. The card owns the clearing.
 */
function ClearMemoriesDialog({
  count,
  onConfirm,
  onClose,
}: {
  /** How many memories are about to be deleted. */
  count: number;
  onConfirm: () => void;
  onClose: () => void;
}): ReactElement {
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        // Escape / overlay click: the same exit as Cancel.
        if (!open) onClose();
      }}
    >
      <DialogContent showCloseButton={false} className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>
            Delete {count} memor{count === 1 ? "y" : "ies"}?
          </DialogTitle>
        </DialogHeader>
        <DialogDescription>
          This permanently removes every memory your chats have kept in this
          installation — including the ones the Chat memory switch is currently
          holding back. This can't be undone.
        </DialogDescription>
        <DialogFooter>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="destructive" onClick={onConfirm}>
            Delete {count} memor{count === 1 ? "y" : "ies"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}