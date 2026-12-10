import { useEffect, useRef, useState } from "react";
import type { ClipboardEvent, DragEvent, RefObject } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { readClipboardImage, readFileBytes } from "../lib/tauri";
import { basenameOfPath } from "../lib/paths";
import { describeIpcError } from "../lib/ipcError";
import {
  addImageAttachments,
  imageMarker,
  insertAtCaret,
  MAX_CHAT_ATTACHMENTS,
  releaseAttachment,
  type ChatComposerAttachment,
} from "../lib/chatAttachments";
import {
  applyMarkerEdits,
  findSingleBoundedMarker,
  reconcile,
  recordBatch,
  removeMarker,
  seamAwareRange,
  shiftMarkers,
  type MarkerSpan,
} from "../lib/draftMarkerLedger";
import {
  inferAttachmentMimeType,
  shouldPreferSpreadsheetClipboardText,
} from "../lib/chatAttachmentMetadata";

/**
 * The composer's **Attachment** lifecycle (issue #135 §1): the `attachments`
 * cell, the live `attachmentsRef` mirror, the held-for-send map, and the five
 * handlers `ChatStream` threads into `ComposerRow` (`stageFiles`, `handlePaste`,
 * `handleDrop`, `handleAttachClick`, `removeAttachment`) — all MOVED VERBATIM
 * out of `ChatStream.tsx`, comments and load-bearing details included. Nothing
 * here is improved: the WebKitGTK empty-paste clipboard fallback, the caret rule
 * ("CARET ONLY WHEN THE TEXTAREA ACTUALLY HAS FOCUS"), the whole-batch single
 * marker insert, `removeAttachment`'s revoke-outside-the-updater order and the
 * failed-send restore's marker shift are the code that shipped, re-pointed at
 * the hook's own state.
 *
 * The hook OWNS the attachments cell, `attachmentsRef` and `heldForSendRef`. It
 * OWNS NEITHER the draft NOR the composer ref: eleven sites in the caller write
 * the draft (`send` wipes it, the queue fork wipes it, `stageFiles` and
 * `removeAttachment` write the `[image #N]` markers into it), so no hook can own
 * it — the house precedent is `useMentionPicker`, whose header says the hook
 * never owns the draft. The draft is therefore read through the caller's
 * `draftRef` argument (never a render closure — the same reason `attachmentsRef`
 * exists) and written through its `setDraft`. `setError` is an argument for the
 * same reason: the composer's error line has one owner in `ChatStream` (send,
 * resume and the picker-read failure all write it), and `restoreHeldForSend`
 * takes it as a parameter for exactly that reason. `imageCapable` /
 * `composerEnabled` arrive as VALUES because both are derived inside
 * `useChatSessionDerivations` (wave 1) — this hook cannot recompute them and does
 * not read a store: the `lib` layer's no-`lib → store` rule and the "receive
 * what you gate on" boundary both hold here.
 *
 * THE HELD-MAP BOUNDARY CONTRACT (wave 3's seam — `send` / `flushHead` are the
 * only other callers): the map is keyed by **session id**; the sent subset LEAVES
 * `attachments` at send (`moveOutForSend`, held NOT released) and returns on
 * failure (`restoreHeldForSend`), which merges the held list IN FRONT of whatever
 * is staged now, de-dupes by `id`, respects `MAX_CHAT_ATTACHMENTS`, releases the
 * overflow, shifts the draft's markers by the number ACTUALLY restored, and lands
 * the error line in the SAME synchronous block (React 19 batching — an `await`
 * between the restore and `setError` lets a test observe the pre-restore DOM).
 * `releaseHeldForSend` is the success path and the session-switch / unmount
 * cleanup; `clearAll` is the session-switch staged clear; `clearStaged` is the
 * ADR-0069 queue fork's NON-revoking clear. The raw map and the raw
 * `setAttachments` are NOT returned: the "who may revoke an object URL" rule
 * lives inside this module, so no caller can grow a second path to the same
 * state.
 *
 * Called from `ChatStream`'s UNCONDITIONAL block, above the `!activeSessionId`
 * early return — the state, the ref and the unmount effect it replaces all ran
 * on the no-session path too.
 */
export interface UseChatAttachmentsArgs {
  setDraft: (value: string) => void;
  setError: (value: string | null) => void;
  draftRef: RefObject<string>;
  activeSessionIdRef: RefObject<string | null>;
  composerRef: RefObject<HTMLTextAreaElement | null>;
  imageCapable: boolean;
  composerEnabled: boolean;
}

export interface UseChatAttachmentsResult {
  /** The staged attachments — the strip renders from this state (moved verbatim). */
  attachments: ChatComposerAttachment[];
  /** The LIVE mirror of `attachments`, re-synced every render. Send's mid-async
   * reads (`liveIds` reconcile, the held move, the restore's merged list) use
   * this ref exactly as they did in `ChatStream`. */
  attachmentsRef: RefObject<ChatComposerAttachment[]>;
  stageFiles: (files: File[]) => void;
  handlePaste: (e: ClipboardEvent<HTMLTextAreaElement>) => void;
  handleDrop: (e: DragEvent) => void;
  handleAttachClick: () => Promise<void>;
  removeAttachment: (id: string) => void;
  /**
   * `send`'s `onCommitted`: move the SENT subset out of the live list into the
   * held map — the thumbnails leave the composer AT send, held not released
   * (a failed send puts them back). The caller already guards
   * `sentIds.size > 0 && activeSessionIdRef.current === targetSessionId`.
   */
  moveOutForSend: (targetSessionId: string, sentIds: Set<string>) => void;
  /**
   * `send`'s catch: restore the held list IN FRONT of whatever is staged now,
   * respecting `MAX_CHAT_ATTACHMENTS`, deduping by `id`, releasing the overflow,
   * shifting the draft's marker numbers by the number ACTUALLY restored, and
   * landing the error line in the SAME synchronous block (React 19 batching —
   * see the contract comment that moves verbatim with this block). The CALLER
   * calls this UNCONDITIONALLY after the catch's settle; the hook re-checks
   * `activeSessionIdRef.current === targetSessionId` internally for both the
   * restore and the error line, and always runs the map delete (a no-op once
   * the session-switch effect already released the entry).
   *
   * The `if (back.length > 0) { … }` guard moves VERBATIM: the marker shift runs
   * ONLY inside the same `held && held.length > 0 &&
   * activeSessionIdRef.current === targetSessionId` block, exactly as in
   * `send()`'s catch. This is a MOVE, not an improvement: do NOT hoist it out of
   * the guard. It used to be justified as "redundant against
   * `shiftImageMarkers`'s own `by === 0` no-op"; that reasoning no longer applies
   * because this file no longer imports `shiftImageMarkers` — the shift is now
   * `reconcile` + `applyMarkerEdits` over the marker ledger, which is NOT a no-op
   * on an empty ledger in the same way and would rewrite nothing but still cost
   * a pass over the draft. The guard stays for the batching reason: the whole
   * block lands in ONE synchronous React 19 batch with `setError` below.
   */
  restoreHeldForSend: (
    targetSessionId: string,
    errorMsg: string,
    setError: (value: string | null) => void,
    setDraft: (value: string) => void,
  ) => void;
  /**
   * Release the held list for a session and drop its map entry (the send
   * SUCCESS path, and the session-switch / unmount cleanups). Never touches the
   * live list — the success path's composer is already clean, and the
   * session-switch path clears the staged list through `clearAll()` separately.
   */
  releaseHeldForSend: (targetSessionId: string) => void;
  /** Session switch: clear + release the STAGED list (the fail-closed guard —
   * the images staged in the session being LEFT must not leak into the next). */
  clearAll: () => void;
  /**
   * The ADR-0069 queue-fork's staged clear: empty the staged list (ref + state)
   * WITHOUT releasing the object URLs — the URLs MOVE with the text into the
   * queue entry (`QueuedPrompt.attachments` owns them from there; revoking
   * here would blank the queue row's preview and the later send). The caller
   * (`send`'s locked fork) reads `attachmentsRef.current` into the entry FIRST,
   * then calls this. The "who may revoke" rule therefore stays inside the hook:
   * no caller is handed the raw `setAttachments`.
   */
  clearStaged: () => void;
  /**
   * THE MARKER LEDGER, read at the queue fork (card #102) and handed to the
   * **Prompt queue** entry as `QueuedPrompt.markerSpans`, so the queued row's
   * thumbnail ✕ can run the SAME scoped rewrite this hook's `removeAttachment`
   * does instead of falling back to `renumberImageMarkers` — the whole-draft regex
   * that deletes or decrements every `image-<N>` above the removed position, prose
   * included.
   *
   * A READER and not the ref itself, and it returns a COPY: the entry outlives the
   * composer, and a live ref would let the next staging event mutate the ledger a
   * queued row is still pointing at. The copy is the fork's snapshot, which is the
   * correct one — the spans were recorded against the draft that became the entry's
   * `text`.
   */
  readMarkerSpans: () => MarkerSpan[];
  /**
   * Edit's restore: stage the rewound message's persisted images (base64 → `File`
   * + object URL) in place of whatever is staged. See the function's comment.
   */
  restorePersistedImages: (
    images: ReadonlyArray<{ name: string; mimeType: string; sizeBytes: number; data: string }>,
  ) => void;
}

export function useChatAttachments(
  args: UseChatAttachmentsArgs,
): UseChatAttachmentsResult {
  const {
    draftRef,
    setDraft,
    setError,
    composerRef,
    imageCapable,
    composerEnabled,
    activeSessionIdRef,
  } = args;
  // Image attachments staged in the composer (CONTEXT.md: Attachment).
  const [attachments, setAttachments] = useState<ChatComposerAttachment[]>([]);
  const attachmentsRef = useRef(attachments);
  // ── The draft's marker ledger ────────────────────────────────────────────
  // Where the WRITER put each `image-<N>` it inserted, so a thumbnail ✕ rewrites
  // only those and not the prose that happens to say the same thing. See
  // `lib/draftMarkerLedger` for why the rewrite cannot be derived from the text.
  //
  // THE LIFECYCLE IS DELIBERATE, AND OWED BY THIS REF'S OWN DESIGN: it is NOT
  // cleared on send, on `clearAll`, on `clearStaged`, or on any caller-side draft
  // replacement. That is a decision, not an omission. A span that survives into a
  // draft no longer holding its marker re-anchors to zero hits and `reconcile`
  // DROPS it, so staleness is INERT — it cannot corrupt text, because the only
  // writer of the draft is `applyMarkerEdits` over spans that `reconcile` has
  // already validated against the live draft.
  //
  // Adding a clear would be a SECOND mechanism for the same safety property, and
  // a second mechanism needs its own test that fails without it (AGENTS.md). No
  // such test exists, so there is no clear. Do not "fix" the missing clear.
  const markerSpansRef = useRef<MarkerSpan[]>([]);
  /** Attachments handed to a send that has not settled yet, keyed by session id.
   * They are OUT of `attachments` (so their thumbnails leave the composer
   * immediately) but NOT released — a failed send puts them back. */
  const heldForSendRef = useRef<Map<string, ChatComposerAttachment[]>>(new Map());
  // Re-sync every render: the handlers read the CURRENT list from the ref
  // (a render closure would be stale for fast successive events — e.g.
  // pasting 8 files then a 9th in separate dispatches without a re-render
  // in between). Also read by the unmount-cleanup effect below (the effect
  // intentionally runs once, so the ref is the only live view it has).
  attachmentsRef.current = attachments;
  // Unmount cleanup: revoke the staged object URLs exactly once, on
  // unmount ONLY — revoking on every state change would leak/break live
  // previews (a revoked URL can no longer render the `img`). The held-for-send
  // map is walked too: an unmount while a turn is in flight leaves those
  // attachments in NO state the composer can reach again, so this is their
  // last chance to be released.
  useEffect(
    () => () => {
      attachmentsRef.current.forEach(releaseAttachment);
      heldForSendRef.current.forEach((held) => held.forEach(releaseAttachment));
    },
    [],
  );

  // --- Image-attachment handlers (plain functions, NOT hooks — their
  // placement is flexible; kept with the other handlers). ---
  const stageFiles = (files: File[]) => {
    // Read the CURRENT list from the ref — a render closure would be stale
    // for fast successive events (e.g. pasting 8 files then a 9th in
    // separate dispatches without a re-render in between).
    const stagedBefore = attachmentsRef.current;
    const { attachments: next, rejected } = addImageAttachments(
      stagedBefore,
      files,
    );
    if (next !== stagedBefore) {
      attachmentsRef.current = next;
      setAttachments(next);
      // ── The `[image-N]` markers, for EVERY staging path ──────────────────
      // `stageFiles` is the single funnel for all four of them (paste with
      // file items, the WebKitGTK empty-paste clipboard fallback, drag-and-drop
      // and the `+` picker), so one insert here covers all four. Doing it in
      // the callers instead would number a mixed batch `[image-1], [image-3]`
      // and the number would stop matching the strip.
      // `N` counts the attachments of THIS message (1-based, in staging
      // order) — see `imageMarker` for why a session-wide number would be
      // unresolvable by the model.
      // The count comes from the RETURNED list, never from `files.length`:
      // `addImageAttachments` can reject mid-batch (`continue` on a bad MIME
      // / an oversize file, `break` on the cap), so looping the input would
      // emit a marker for a rejected file and the numbers would then name the
      // wrong picture.
      // ONE string for the WHOLE batch, inserted ONCE (ascending `[image-k]
      // [image-k+1] …`): inserting one at a time at the same caret would emit
      // `[image-3] [image-2] [image-1]` and invert the marker→image mapping on
      // every multi-file paste.
      const markers = next
        .slice(stagedBefore.length)
        .map((_, i) => imageMarker(stagedBefore.length + 1 + i))
        .join(" ");
      // CARET ONLY WHEN THE TEXTAREA ACTUALLY HAS FOCUS. `selectionStart` is
      // `0` for a textarea that has never been focused, and two of these four
      // paths (a drop, and the `+` picker — the native dialog holds focus)
      // routinely run that way, so the naive read would drop every marker at
      // the START of the user's sentence. This is a deliberate divergence from
      // the `selectionStart ?? draft.length` idiom in `handleDrop`'s backstop
      // and `selectMention`, which is safe there only because both are
      // reachable solely after typing (so the field is focused).
      // `draftRef` — not the render closure — for the same reason
      // `attachmentsRef` exists: a 9th paste in a fast sequence would
      // otherwise revert the draft to a stale value and drop the earlier
      // markers.
      const el = composerRef.current;
      const len = draftRef.current.length;
      const caret =
        el && document.activeElement === el ? (el.selectionStart ?? len) : len;
      const inserted = insertAtCaret(draftRef.current, caret, markers);
      // ── Record the batch in the marker ledger ───────────────────────────
      // Count and first number are the SAME two expressions the `markers` line
      // above computes: the count comes from the RETURNED list (a rejected file
      // must not get a span) and the numbering continues from what was staged
      // before this event.
      const count = next.length - stagedBefore.length;
      const first = stagedBefore.length + 1;
      // WHY THE RETURNED CARET AND NOT A SEARCH: `insertAtCaret` returns
      // `caret = at + inserted.length`, the index JUST PAST the run it wrote, so
      // `caret - markers.length` is the batch's exact start by arithmetic — no
      // search, no assumption about what else the draft says. (It is one
      // character RIGHT of the caller's `caret` exactly when a space is
      // prepended, which is the case this expression absorbs for free.)
      //
      // THE OLD FORM WAS `indexOf(markers, caret - added)` off a length diff, on
      // the argument that a search from the insert point was safe. IT WAS NOT:
      // with the user's own `[image-1]` already on the page in front of the
      // caret, the search landed on THAT occurrence — a span recorded at index 6
      // against a run inserted at 17 — and the ✕ on the new thumbnail deleted the
      // user's quoted text instead. The search only ever finds the NEAREST
      // identical marker at or after the floor, and identical prose is precisely
      // what the user is expected to have.
      const batchStart = inserted.caret - markers.length;
      markerSpansRef.current = recordBatch(
        markerSpansRef.current,
        batchStart,
        first,
        count,
      );
      setDraft(inserted.text);
      // Restore focus + caret after the controlled `setDraft` (which would
      // otherwise drop both) — the same block `selectMention` uses.
      const pos = inserted.caret;
      requestAnimationFrame(() => {
        const area = composerRef.current;
        if (!area) return;
        area.focus();
        area.setSelectionRange(pos, pos);
      });
    }
    // A successful stage also CLEARS a stale rejection line (null when
    // nothing was rejected) — otherwise a rejection stays visible after the
    // user successfully stages a different image.
    setError(rejected.length > 0 ? rejected.join("; ") : null);
  };

  const handlePaste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    if (!imageCapable) return; // fall through: default text paste
    // Pasted images live in `clipboardData.items` (a `ClipboardItem` pulled via
    // `getAsFile()`); `clipboardData.files` is EMPTY in real webviews
    // (WebKit/WebKitGTK, WebView2/Chromium), so derive the file list from
    // `items` instead — keep only `kind === "file"` items, drop null results.
    const files: File[] = [];
    for (const item of e.clipboardData.items) {
      if (item.kind === "file") {
        const file = item.getAsFile();
        if (file) files.push(file);
      }
    }
    const text = e.clipboardData.getData("text/plain");
    const html = e.clipboardData.getData("text/html");
    // A spreadsheet paste carries TSV (or Excel HTML) alongside the
    // synthetic image — the TEXT wins, so the default paste is untouched.
    if (
      files.length > 0 &&
      !shouldPreferSpreadsheetClipboardText(text, html)
    ) {
      e.preventDefault();
      e.stopPropagation();
      stageFiles(files);
      return;
    }
    // WebKitGTK quirk: a pasted image produces a `paste` event with NO file
    // items and NO text (the DataTransfer is empty — verified on
    // webkit2gtk-4.1 2.52.5 on Wayland; the image IS inserted into a
    // contenteditable, just not exposed on the event). When the event has
    // no content at all, the likely cause is a clipboard image WebKit can't
    // surface — read it from the system clipboard (Rust/arboard) instead.
    // A text-only paste is a text paste: `getData("text/plain")` is
    // non-empty, so the fallback is skipped (no stale image staged).
    if (files.length === 0 && !text) {
      // The read can straddle a session switch (it is a slow IPC round
      // trip): capture the active session at PASTE time and abort if it
      // changed — without the guard, `stageFiles` would target the NEW
      // active session (staging session A's pasted image in session B's
      // composer; the same cross-session leak `send()`'s
      // `activeSessionIdRef` guard prevents for sends).
      const pastedInSession = activeSessionIdRef.current;
      void readClipboardImage()
        .then((bytes) => {
          if (!bytes) return; // no image on the clipboard — nothing to stage
          if (activeSessionIdRef.current !== pastedInSession) return; // switched
          const file = new File([new Uint8Array(bytes)], "screenshot.png", {
            type: "image/png",
          });
          stageFiles([file]);
        })
        .catch(() => {
          // Silent: clipboard access failed (or no image) — an empty-clipboard
          // paste is not an error condition.
        });
    }
  };

  // Staging attachments is allowed DURING A TURN on all three paths — paste,
  // drop and the `+` picker. The turn (`composerLocked`) is not a capability
  // check, and the three routes used to disagree about it: paste staged mid-turn
  // while drop and the picker refused, so a screenshot pasted mid-turn and a
  // prompt queued with Enter left the image stranded in the composer while the
  // words travelled to the queue row. `imageCapable` is the gate here and it is
  // fail-closed — an agent that does not advertise `promptCapabilities.image`
  // still takes no image on ANY route.
  // The invariant this keeps: a locked composer STAGES, it does not DISPATCH.
  // Enter while locked reaches `send()`, which moves the whole staged set (with
  // its object URLs) into the queue entry alongside the text — so a dropped file
  // never waits in the composer for the turn to end.
  const handleDrop = (e: DragEvent) => {
    if (!imageCapable) return;
    e.preventDefault();
    stageFiles(Array.from(e.dataTransfer.files));
  };

  // The `+` button (the native file picker): the dialog returns PATHS (a
  // webview `File` is not available for a picked file — no `fs` plugin),
  // so the bytes are read via `read_file_bytes` (the Rust command — the
  // image-extension allowlist + the 10 MiB cap re-validated server-side),
  // rebuilt into `File`s (the MIME inferred from the extension), and
  // staged through the SAME `stageFiles` path as a paste / drop (the
  // capability gate + the attachment caps apply identically).
  //
  // NO `composerLocked` term, on purpose: the picker stages, it does not
  // dispatch — see `handleDrop`'s comment for the invariant (staging is allowed
  // during a turn on all three paths; a locked Enter moves the staged set into
  // the queue row). `composerEnabled` DOES stay: a session that cannot be sent
  // to must not accumulate images.
  const handleAttachClick = async () => {
    if (!composerEnabled || !imageCapable) return;
    let raw: string | string[] | null;
    try {
      raw = await open({
        multiple: true,
        // The image allowlist (the SAME set as the backend command — the
        // dialog filters, the command re-validates, `stageFiles` re-validates
        // the MIME a third time).
        filters: [
          {
            name: "Images",
            extensions: ["png", "jpg", "jpeg", "gif", "webp"],
          },
        ],
      });
    } catch {
      return; // the dialog is unavailable (e.g. a non-Tauri context)
    }
    if (raw == null) return; // cancelled
    const paths = Array.isArray(raw) ? raw : [raw];
    const files: File[] = [];
    let readError: string | null = null;
    for (const path of paths) {
      try {
        const bytes = await readFileBytes(path);
        if (!bytes || bytes.length === 0) continue; // not an image (the backend allowlist)
        files.push(
          new File([new Uint8Array(bytes)], basenameOfPath(path), {
            type: inferAttachmentMimeType(path),
          }),
        );
      } catch (e) {
        // A read failure (e.g. the file over the 10 MiB cap — the command
        // rejects): keep the readable selections staged, surface the error
        // only when NOTHING was staged.
        readError = describeIpcError(e);
      }
    }
    if (files.length > 0) {
      stageFiles(files);
    } else if (readError) {
      setError(readError);
    }
  };

  const removeAttachment = (id: string) => {
    // Revoke OUTSIDE the state updater (updaters must be pure — StrictMode
    // runs them twice; a double revoke is harmless but the wrong pattern).
    const target = attachmentsRef.current.find((a) => a.id === id);
    if (target) releaseAttachment(target);
    // The 1-based position IN THE LIST BEING SHOWN, computed BEFORE the
    // filter (after it, the index would be the survivor's). This is the `N`
    // the draft's marker uses, so removing a thumbnail takes its marker with
    // it and shifts every marker above it down — the numbers keep naming the
    // right picture. `draftRef` (not the closure) for the same reason
    // `attachmentsRef` is read here: the composer is not locked, so a
    // same-tick draft edit must not be reverted by this rewrite.
    const position = attachmentsRef.current.findIndex((a) => a.id === id) + 1;
    // ── Rewrite ONLY the markers the app inserted ─────────────────────────
    // The old call was `setDraft(renumberImageMarkers(draftRef.current, position))`
    // — a whole-draft regex keyed on `(text, number)` alone, which under the
    // delimiter-free spelling deleted or decremented PROSE that says `image-<N>`
    // too. The ledger says where the writer actually put each marker, so the
    // rewrite is scoped to those spans and nothing else.
    //
    // `reconcile` runs FIRST: it validates every span against the LIVE draft and
    // drops the ones whose marker text is gone or ambiguous, so the edits below
    // can only ever name a position that really holds that marker.
    const before = draftRef.current;
    const reconciled = reconcile(markerSpansRef.current, before);
    const doomed = reconciled.find((s) => s.n === position);
    const survivors = removeMarker(reconciled, position);
    if (doomed) {
      const edits = [
        // The deleted marker's range, extended over its seam (D7) — dropping the
        // repair would leave the strip and the draft disagreeing.
        { ...seamAwareRange(before, doomed), replacement: "" },
        // Every survivor above the removed one, renumbered. Their ranges are the
        // MARKER ALONE: seam-extending them would walk into the separator the
        // doomed span's own extended range claims, the two would overlap, and the
        // overlap rule would drop the renumber.
        ...survivors
          .filter((s) => s.n > position - 1)
          .map((s) => ({
            start: s.start,
            end: s.end,
            replacement: imageMarker(s.n),
          })),
      ];
      setDraft(applyMarkerEdits(before, edits));
    } else {
      // The removed marker's text is gone from the draft (the user backspaced
      // it). Nothing to delete, but the survivors above it still shift — the
      // draft's numbers must keep naming the right picture.
      const shifted = reconciled
        .filter((s) => s.n > position)
        .map((s) => ({
          start: s.start,
          end: s.end,
          replacement: imageMarker(s.n - 1),
        }));
      if (shifted.length > 0) setDraft(applyMarkerEdits(before, shifted));
    }
    markerSpansRef.current = survivors;
    const next = attachmentsRef.current.filter((a) => a.id !== id);
    attachmentsRef.current = next;
    setAttachments(next);
  };

  // /// ── The held-for-send boundary (wave 3's seam) ─────────────────────────
  function moveOutForSend(targetSessionId: string, sentIds: Set<string>): void {
    const held = attachmentsRef.current.filter((a) => sentIds.has(a.id));
    heldForSendRef.current.set(targetSessionId, held);
    const staged = attachmentsRef.current.filter((a) => !sentIds.has(a.id));
    attachmentsRef.current = staged;
    setAttachments(staged);
  }

  // The failed-send restore. VERBATIM semantics of `send`'s catch block (the
  // comment block above it — the batching contract, the cap, the dedupe, the
  // release of the overflow, the marker shift — moves with it). `errorMsg` is
  // the ALREADY-formatted message; `setError`/`setDraft` are the CALLER's
  // setters, landed in this one synchronous call so the restore, the shift and
  // the error line stay in one React 19 batch, exactly as today.
  function restoreHeldForSend(
    targetSessionId: string,
    errorMsg: string,
    setError: (value: string | null) => void,
    setDraft: (value: string) => void,
  ): void {
    // Attachments deliberately survive a failed send (a re-pasted image is
    // costly, a re-typed draft is not). The thumbnails now leave the
    // composer AT send (see `heldForSendRef`), so this is where they come
    // back: the held list is merged in FRONT of whatever is staged now (the
    // user can stage during a turn), de-duplicated by `id` so a re-staged
    // item is not doubled. The RESTORED ones' object URLs are NOT revoked —
    // that is what makes the restored thumbnail render again (only the
    // overflow the cap forces out below is released).
    //
    // This block MUST stay in the same synchronous block as `setError`
    // below: the existing test waits on the error line, and it only passes
    // because both state updates land in one React 19 batch — an `await`
    // between them lets the test observe the pre-restore DOM (flaky).
    const held = heldForSendRef.current.get(targetSessionId);
    if (held && held.length > 0 && activeSessionIdRef.current === targetSessionId) {
      const live = attachmentsRef.current;
      const ids = new Set(live.map((a) => a.id));
      const fitting = held.filter((a) => !ids.has(a.id));
      // ── The restore respects MAX_CHAT_ATTACHMENTS ──────────────────────
      // The cap is enforced inside `addImageAttachments`, i.e. only at
      // STAGING time, and this path writes `attachments` directly — so
      // without a ceiling here a failed send can rebuild a list the cap
      // would never have admitted (send 8, paste a 9th during the turn,
      // fail: 9 staged). Nothing in the UI catches that, and the NEXT send
      // is then rejected server-side for a state this component built.
      // Dropping the overflow mirrors `addImageAttachments`'s silent cap
      // rejection at staging time: the same limit, the same non-error
      // treatment (the user sees a full strip, not an error line).
      const room = Math.max(0, MAX_CHAT_ATTACHMENTS - live.length);
      const back = fitting.slice(0, room);
      // The overflow's object URL has no owner left once it is dropped — no
      // state holds it, so no remove / session-switch / unmount path can
      // ever revoke it. Release it here or it leaks for the process lifetime.
      fitting.slice(room).forEach(releaseAttachment);
      const merged = [...back, ...live];
      attachmentsRef.current = merged;
      setAttachments(merged);
      // ── The draft's marker numbers move WITH the pictures ──────────────
      // The numbers are POSITIONAL (they count THIS message's attachments in
      // list order), and this restore inserts `back` IN FRONT of everything
      // staged during the turn. Anything staged mid-turn was numbered against
      // the SHORTER list — stage A, send (A held, list empty), paste B and
      // `stageFiles` numbers B `#1` — so after the merge slot 1 is A and the
      // draft's `#1` names the wrong picture: the next prompt asks about a
      // screenshot the user never meant. Shifting by the number ACTUALLY
      // restored (not the number that left the composer — the cap can make
      // those differ) is what keeps the marker→image mapping the whole
      // marker feature exists to guarantee.
      //
      // The live draft (`draftRef`, not the `send()` closure — the composer
      // stays editable across the awaits) is the text being rewritten, and
      // the write lands in this SAME synchronous block for the batching
      // reason above.
      if (back.length > 0) {
        // ── The draft's marker numbers move WITH the pictures ─────────────
        // Scoped to the ledger exactly as `removeAttachment` is: `reconcile`
        // validates every span against the live draft first, then ONE edit per
        // span whose new number is still a real position, and the rest are
        // DROPPED rather than clamped to 0. A DECREMENT never touches the seam
        // (D7 repairs a seam only where text was actually deleted), so every
        // range here is the MARKER ALONE.
        //
        // The `back.length > 0` guard stays: the shift runs ONLY inside this
        // `held && held.length > 0 && activeSessionIdRef.current === targetSessionId`
        // block, exactly as in `send()`'s catch. `shiftMarkers`'s own `by === 0`
        // no-op would make it harmless to hoist, but it is not hoisted.
        const before = draftRef.current;
        const reconciled = reconcile(markerSpansRef.current, before);
        // `shiftMarkers` owns the arithmetic AND the drop-below-1 guard, so the
        // filter here is not a second opinion about which spans survive.
        const shifted = shiftMarkers(reconciled, back.length);
        if (shifted.length > 0) {
          setDraft(
            applyMarkerEdits(
              before,
              shifted.map((s) => ({
                start: s.start,
                end: s.end,
                replacement: imageMarker(s.n),
              })),
            ),
          );
        }
        markerSpansRef.current = shifted;
      }
    }
    heldForSendRef.current.delete(targetSessionId);
    // The text the user had typed when they pressed Send is still lost on
    // failure (`setDraft("")` ran at send, pre-existing behaviour): what
    // survives is whatever was typed AFTER that, and the shift above keeps
    // ITS markers honest about the restored list.
    //
    // The setError guard mirrors send()'s catch EXACTLY: the error line only
    // when this is still the send's session. The caller calls this
    // UNCONDITIONALLY after the catch's settle — the delete must always run
    // (a no-op once the session-switch effect already released the entry) and
    // the restore + error line stay in this one synchronous call (the React 19
    // batching contract the comment block above documents).
    if (activeSessionIdRef.current === targetSessionId) {
      setError(errorMsg);
    }
  }

  function releaseHeldForSend(targetSessionId: string): void {
    const held = heldForSendRef.current.get(targetSessionId);
    if (held) {
      held.forEach(releaseAttachment);
      heldForSendRef.current.delete(targetSessionId);
    }
  }

  function clearAll(): void {
    attachmentsRef.current.forEach(releaseAttachment);
    attachmentsRef.current = [];
    setAttachments([]);
  }

  /**
   * Edit's restore: rebuild the message's persisted images as STAGED attachments,
   * so the thumbnails return and Send re-ships them (Greptile #255 P1: edit drops
   * attached images). The rewind deletes the original turn, so its images exist
   * nowhere else.
   *
   * Each image is base64 in `UserMessage.images`. It is decoded to bytes, wrapped in
   * a `File` with the original name and MIME type, and given a fresh object URL
   * (the thumbnail needs one). Anything already staged is cleared first and its URLs
   * released, so the restore replaces the composer's images rather than appending
   * to them.
   *
   * An image-only message (no prose) restores cleanly: the composer draft is empty,
   * the thumbnails are staged, and `send()` lets an image-only send through
   * (`hasImages` ignores an empty draft). The `setDraft` for the prose is the
   * caller's, not this function's.
   *
   * THE LEDGER IS REBUILT HERE, AND THAT IS THE POINT OF THIS BLOCK'S TAIL. A
   * thumbnail ✕ rewrites the draft through `reconcile` over `markerSpansRef`, whose
   * degrade on an EMPTY ledger is "rewrite nothing" (deliberate: a rewrite that
   * corrupts text is worse than none). A rewind's restore used to leave that ledger
   * whatever the PREVIOUS message's spans were, so the first ✕ after an Edit
   * reconciled against a draft it knew nothing about and left the restored text
   * holding a marker for an image that was no longer staged. The offsets are
   * therefore re-derived from `draftRef` — the caller has already set it to
   * `res.editableText` by the time this runs — under the ledger's own
   * `findSingleBoundedMarker` discipline, so a marker that is absent or ambiguous
   * is DROPPED rather than guessed at, and the ✕ degrades to rewriting nothing for
   * exactly that marker instead of for all of them.
   */
  function restorePersistedImages(
    images: ReadonlyArray<{ name: string; mimeType: string; sizeBytes: number; data: string }>,
  ): void {
    clearAll();
    if (images.length === 0) return;
    const restored: ChatComposerAttachment[] = images.map((img) => {
      const binary = atob(img.data);
      const bytes = new Uint8Array(binary.length);
      for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
      const file = new File([bytes], img.name, { type: img.mimeType });
      return {
        id: crypto.randomUUID(),
        file,
        filename: img.name,
        mimeType: img.mimeType,
        sizeBytes: img.sizeBytes,
        objectUrl: URL.createObjectURL(file),
      };
    });
    attachmentsRef.current = restored;
    setAttachments(restored);
    // ── Rebuild the marker ledger against the restored draft ──────────────
    // `recordBatch` cannot serve this: it knows where a batch it is about to
    // insert landed, and a rewind inserts nothing — the draft is already holding
    // the sent prompt's own `[image-1] [image-2]`, at offsets this hook has never
    // seen. So the numbers are LOCATED, one per restored image, under the same
    // bounded search `reconcile` uses.
    //
    // `draftRef` — not a render closure, for the reason `attachmentsRef` exists —
    // and read AFTER the `images.length === 0` early return, so the no-images
    // restore leaves the previous ledger alone exactly as it always did. The
    // ASSIGNMENT (not an append) is right for the same reason `clearAll()` above
    // is: this restore REPLACES the composer's images, so spans for the images it
    // replaced are stale by construction.
    //
    // A number whose marker is missing or appears twice yields `null` and is
    // SKIPPED, not clamped and not placed at the nearest occurrence: that marker
    // then simply has no span, which is the ledger's own degrade (its ✕ rewrites
    // nothing rather than something wrong).
    const restoredDraft = draftRef.current;
    const spans: MarkerSpan[] = [];
    for (let i = 0; i < restored.length; i++) {
      const at = findSingleBoundedMarker(restoredDraft, i + 1);
      if (at === null) continue;
      spans.push({ n: i + 1, start: at, end: at + imageMarker(i + 1).length });
    }
    markerSpansRef.current = spans;
  }


  function clearStaged(): void {
    // The ADR-0069 queue move: the URLs leave with the text, so NOTHING is
    // released here (releaseAttachment is deliberately NOT called). This is the
    // only surface name that can empty the staged list besides `clearAll`, and
    // it is the ONLY one that does so without revoking — a caller that needs
    // the revoke uses `clearAll`, never the raw setter.
    attachmentsRef.current = [];
    setAttachments([]);
  }

  return {
    attachments,
    attachmentsRef,
    stageFiles,
    handlePaste,
    handleDrop,
    handleAttachClick,
    removeAttachment,
    moveOutForSend,
    restoreHeldForSend,
    releaseHeldForSend,
    clearAll,
    clearStaged,
    readMarkerSpans: () => markerSpansRef.current.slice(),
    restorePersistedImages,
  };
}
