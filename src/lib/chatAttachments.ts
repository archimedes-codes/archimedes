import { inferAttachmentMimeType } from "./chatAttachmentMetadata";

export const MAX_CHAT_ATTACHMENTS = 8;
/**
 * Deliberately LOWER than ZCode's 20 MiB: the desktop persists attachments
 * inline (base64) in SQLite (ADR 0008), so the cap bounds DB growth.
 */
export const INLINE_IMAGE_ATTACHMENT_MAX_BYTES = 10 * 1024 * 1024;
/**
 * Deliberately NARROWER than `image/*` (ZCode accepts all image types — it
 * uploads to its own backend): the destination is LLM vision APIs, which
 * only accept png/jpeg/gif/webp. An SVG would pass `image/*` and fail the
 * whole turn at the provider, so the allowlist is enforced here AND in the
 * Rust `build_prompt_blocks` validation.
 */
export const SUPPORTED_IMAGE_TYPES = [
  "image/png",
  "image/jpeg",
  "image/gif",
  "image/webp",
];

/** A persisted / in-memory image (one `images` entry of a user message). */
export interface ImageRef {
  name: string;
  mimeType: string;
  sizeBytes: number;
  /** base64, WITHOUT a `data:` prefix. */
  data: string;
}

export type ComposerAttachmentKind = "image" | "file";

/** An attachment staged in the composer (vision image or smart file attachment). */
export interface ChatComposerAttachment {
  id: string;
  /** `"image"` (default when omitted) = vision `ImageRef`; `"file"` = smart non-image file. */
  kind?: ComposerAttachmentKind;
  file?: File;
  filename: string;
  mimeType: string;
  sizeBytes: number;
  objectUrl: string;
  /** Local filesystem path when picked via the native dialog. */
  localPath?: string;
  /** For `"file"` attachments: whether text content/preview was extracted or binary metadata only. */
  contentKind?: "text" | "binary";
  /** For `"file"` attachments with `contentKind === "text"`: full text or bounded head preview. */
  textContent?: string;
  /** True when `textContent` is a truncated preview of a larger text file. */
  truncated?: boolean;
}

function normalizeComposerMimeType(mimeType: string): string {
  return mimeType.split(";", 1)[0]?.trim().toLowerCase() ?? "";
}

/**
 * Ported from ZCode's `createChatComposerAttachment` (images-only: no `localPath`,
 * no text-file fields). `id` uses `crypto.randomUUID()` instead of `nanoid`
 * (no new dependency).
 */
export function createChatComposerAttachment(file: File): ChatComposerAttachment {
  const mimeType = normalizeComposerMimeType(file.type || inferAttachmentMimeType(file.name));
  return {
    id: crypto.randomUUID(),
    kind: "image",
    file,
    filename: file.name,
    mimeType,
    objectUrl: URL.createObjectURL(file),
    sizeBytes: file.size,
  };
}

/** Release the object URL (call on remove / clear / unmount — prevents leaks). */
export function releaseAttachment(attachment: ChatComposerAttachment): void {
  if (attachment.objectUrl) {
    URL.revokeObjectURL(attachment.objectUrl);
  }
}

/**
 * Read the attachment as base64 (no `data:` prefix). Ported from ZCode's
 * `readAttachmentBase64` (Chinese error strings → English). Call ONLY at send
 * time — the UI preview uses the object URL (ZCode's pattern).
 */
export async function readAttachmentAsBase64(
  attachment: ChatComposerAttachment,
): Promise<string> {
  if (!attachment.file) {
    throw new Error("attachment has no binary image payload");
  }
  const file = attachment.file;
  const dataUrl = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () =>
      typeof reader.result === "string"
        ? resolve(reader.result)
        : reject(new Error("failed to read attachment"));
    reader.onerror = () => reject(reader.error ?? new Error("failed to read attachment"));
    reader.readAsDataURL(file);
  });
  const commaIndex = dataUrl.indexOf(",");
  if (commaIndex === -1) throw new Error("malformed data URL");
  return dataUrl.slice(commaIndex + 1);
}

/**
 * Apply the caps (PURE — a later task wires the state):
 * - only `SUPPORTED_IMAGE_TYPES` files (an empty `type` is inferred from the
 *   extension; `image/*` types outside the allowlist — e.g. `image/svg+xml` —
 *   are REJECTED, see the constant's comment);
 * - at most `MAX_CHAT_ATTACHMENTS` staged in total;
 * - each file ≤ `INLINE_IMAGE_ATTACHMENT_MAX_BYTES`.
 * Returns the new attachment list plus human-readable rejection reasons
 * (the composer shows them in its error line).
 */
export function addImageAttachments(
  existing: ChatComposerAttachment[],
  files: File[],
): { attachments: ChatComposerAttachment[]; rejected: string[] } {
  const rejected: string[] = [];
  let attachments = existing;
  for (const file of files) {
    const mimeType = normalizeComposerMimeType(file.type || inferAttachmentMimeType(file.name));
    if (!SUPPORTED_IMAGE_TYPES.includes(mimeType)) {
      rejected.push(
        `"${file.name || "pasted file"}" is not a supported image format (png, jpeg, gif, webp)`,
      );
      continue;
    }
    if (file.size > INLINE_IMAGE_ATTACHMENT_MAX_BYTES) {
      rejected.push(`"${file.name || "pasted image"}" exceeds the 10 MiB limit`);
      continue;
    }
    if (attachments.length >= MAX_CHAT_ATTACHMENTS) {
      rejected.push(`at most ${MAX_CHAT_ATTACHMENTS} images per message`);
      break;
    }
    attachments = [...attachments, createChatComposerAttachment(file)];
  }
  return { attachments, rejected };
}

/**
 * Capability gate (FAIL-CLOSED): true only when the agent advertises
 * `promptCapabilities.image === true` in its initialize response.
 * `capabilities` is the raw camelCase wire record from `SessionInfo`
 * (`src/lib/tauri.ts`) — a missing field or missing `promptCapabilities`
 * means "not supported" (same posture as the suite's macOS fail-closed).
 */
export function agentSupportsImages(
  capabilities: Record<string, unknown> | undefined,
): boolean {
  const prompt = capabilities?.promptCapabilities as Record<string, unknown> | undefined;
  return prompt?.image === true;
}

// ── The `[image-N]` draft markers ────────────────────────────────────────
//
// A staged screenshot leaves a marker in the draft, and the marker is SENT
// with the prompt so a prompt can name a specific attachment. `N` counts the
// attachments of THAT MESSAGE, never the session — that is the only reading
// true on the wire: `src-tauri/src/agent/harness/loop.rs` (the
// `MessageContent::Blocks` build) pushes the text block FIRST and then the
// images in send order as OpenAI `image_url` parts, so "the Nth image of this
// prompt" is the one thing a model can resolve. A session-wide number would
// read well to the user and be unresolvable by the model.

/**
 * The draft marker naming the Nth attachment of THIS message (1-based):
 * `[image-3]`, delimited by square brackets and holding NO `#`.
 *
 * WHAT IS STILL TRUE FROM THE OLD ARGUMENT. `N` is per-message and not
 * per-session, for the reason above. The `#` stays OUT, and that part of the old
 * argument is untouched by the brackets coming back: a `#` inside the marker is
 * what made the last spelling dangerous — `TASK_MENTION_RE` (`src/lib/skills.ts`)
 * is `(^|\s)#([a-z0-9-]+)`, so a `#`-bearing marker is a syntactically valid card
 * token, and `activeMentionToken` answers `{prefix: "#", …}` for an OPEN one, so a
 * marker could both become a picker trigger and expand into a `<taskmention>`
 * block for whichever card carried that number. Filenames and model names are
 * safe under any spelling — `gpt-image-1` and `hero-image-1.png` are single words
 * and the tokenizer chips a word whole.
 *
 * THE COST, STATED PLAINLY. The brackets are BACK because a human reader needs a
 * delimiter: `see [image-3] above` and `[image-3]` are no longer the same string
 * as prose, and the marker can be spotted in a sent bubble by eye. The `#` stays
 * out because `TASK_MENTION_RE`'s left boundary is a SPACE — its `#` would be
 * claimed by the card grammar, and no space may appear inside the marker either,
 * or the whole-word walk would split it (`[image` and `#3]`) and the `#3` would
 * read as a card, which is the original defect.
 *
 * THE RESIDUAL, WHICH THE BRACKETS DO NOT FIX: a model can still read a bare
 * prose `image-3` as a reference. `we used image-3 in the benchmark` is unchanged
 * by this spelling and still matches `IMAGE_MARKER_RE`'s bare arm, so the READER
 * remains generous about un-delimited text (D2). What the brackets fix is the
 * HUMAN's reading, not the regex's.
 *
 * ALL THREE SPELLINGS ARE ACCEPTED ON READ (D3): `[image #N]` (v0.19.0),
 * `image-N` (v0.19.1) and `[image-N]` (this change). Only what this function
 * WRITES changed — old rows keep their spelling permanently, because there is no
 * migration machinery in this repo and a re-spelling is "add an arm forever",
 * never "replace". `IMAGE_MARKER_RE` here and `lib/inlineMentions.ts`'s chip both
 * handle all three.
 */
export function imageMarker(n: number): string {
  return `[image-${n}]`;
}

/**
 * Insert already-built marker TEXT at the caret (one call per staging EVENT —
 * never one per file, or a batch inserted at the same caret comes out
 * `#3 #2 #1` and the marker→image mapping inverts).
 *
 * A single space is prepended when the character BEFORE the caret is not
 * already whitespace, so a marker never welds itself to a word; when the marker
 * is inserted before existing text, a second space is appended and the caret is
 * restored before it. Typing there therefore stays separated from both the marker
 * and the existing suffix. At the end of a draft, one trailing space is appended
 * after the markers. Only HORIZONTAL whitespace counts as a reusable separator —
 * a suffix that starts with a line break gets one added space so the restored
 * caret stays BEFORE the break. Returns the caret and the index where the inserted
 * markers start.
 */
export function insertAtCaret(
  text: string,
  caret: number,
  markers: string,
): { text: string; caret: number; markerStart: number } {
  // Clamp: a stale caret (a draft edited between the read and the insert) must
  // not splice outside the string.
  const at = Math.min(Math.max(caret, 0), text.length);
  const before = text.slice(0, at);
  const after = text.slice(at);
  const needsLeadingSpace =
    before !== "" && !/\s/.test(before.charAt(before.length - 1));
  const markerEnd = at + markers.length + (needsLeadingSpace ? 1 : 0);
  // The restored caret is one character past the marker. When a suffix exists,
  // ensure whitespace on BOTH sides of it: reuse a run of at least two existing
  // HORIZONTAL whitespace characters, add one beside a one-space run, or add two
  // before a non-whitespace suffix. At end-of-draft, the one trailing space
  // precedes it.
  //
  // NEWLINES ARE NEVER SEPARATOR MATERIAL. `\s` would count a line break as a
  // reusable blank, and a suffix of two or more newlines then yields an EMPTY
  // separator — the restored caret lands one character INTO the suffix, i.e.
  // after the first line break, so the next typed character lands on the
  // following line. Measured: `"ab\n\ncd"` with the caret after `"ab"` used to
  // produce caret 13, the position of the SECOND newline; typing there moved
  // the user to the next line. Only `[ \t]` may be reused, and a suffix that
  // STARTS with a line break gets exactly one added space, which puts the
  // restored caret BEFORE the break — typing continues on the marker's line.
  const suffixHorizontal = after.match(/^[ \t]*/)?.[0].length ?? 0;
  const startsWithLineBreak = /^[\r\n]/.test(after);
  const separator = after === ""
    ? " "
    : startsWithLineBreak
      ? " "
      : suffixHorizontal === 0
        ? "  "
        : suffixHorizontal === 1
          ? " "
          : "";
  const inserted = (needsLeadingSpace ? " " : "") + markers + separator;
  return {
    text: before + inserted + after,
    caret: markerEnd + 1,
    markerStart: at + (needsLeadingSpace ? 1 : 0),
  };
}

/**
 * The marker pattern — ALL THREE spellings, and nothing looser:
 *   `\[image-(\d+)\]`   what `imageMarker()` writes today
 *   `image-(\d+)`       what v0.19.1 wrote, still accepted on read
 *   `\[image #(\d+)\]`  what v0.19.0 wrote, still accepted on read
 *
 * "Nothing looser" is the point: ordinary prose mentioning `#3`, or the words
 * `image 3`, must be untouched by the renumber. The BARE arm is bounded by a
 * non-word, non-hyphen character on each side, so `gpt-image-1` and
 * `hero-image-1.png` are not markers (they are one word each), and the bracketed
 * arms are self-delimiting — their `[`/`]` are the boundary.
 *
 * ⚠️ THE ORDER RULE (D4): THE BRACKETED ARM MUST PRECEDE THE BARE ARM. This is
 * load-bearing and not tidy. Reversed, on `"[image-1][image-2]"`, the bare arm's
 * left boundary `(^|[^\w-])` is SATISFIED by the `[` before `image-1`, so the
 * match starts AT the bracket and the number lands in a capture group no caller
 * reads — the loss is the CAPTURE, not the index. Pass 2 of
 * `renumberImageMarkers` then re-emits `boundary + imageMarker(n - 1)` for the
 * survivor and re-emits it from the WRONG arm: a half-chipped marker with an
 * orphaned `]`. Measured both ways; pinned by the "D4:" tests in
 * `chatAttachments.test.ts`. A fourth spelling APPENDS an arm — it does not get
 * inserted in the middle of the alternation.
 */
const IMAGE_MARKER_RE = /(^|[^\w-])(?:\[image-(\d+)\]|image-(\d+)|\[image #(\d+)\])/g;

/**
 * The marker's number out of a `replace` callback's capture list.
 *
 * The pattern is an ALTERNATION of THREE spellings, so the digits land in one of
 * three groups — 2, 3 or 4 — and which one depends on which arm matched. Taking
 * the first DEFINED capture is the whole job; a lone `digits: string` parameter
 * would read the boundary group instead and produce `NaN`, which every caller's
 * arithmetic would then silently pass through.
 *
 * THE ORDER OF `rest` MIRRORS THE ALTERNATION, exactly as the arm order does: the
 * first capture group after the boundary is the first element of `rest`, and so
 * on down. `find(c => c !== undefined)` is order-insensitive and stays correct
 * however the arms are ordered, but a future FOURTH arm must be APPENDED to the
 * alternation and not inserted before an existing one — see the order rule on
 * `IMAGE_MARKER_RE` for what inserting does.
 */
function markerNumberOf(captures: string[]): string {
  return captures.find((c) => c !== undefined) ?? "";
}

/**
 * True when the draft says NOTHING except "here are images" — one or more
 * markers and no prose (the surrounding blanks the insert adds don't count).
 *
 * This is what `send()`'s fail-closed capability guards need: the marker is
 * draft TEXT, so a bare screenshot paste is no longer an "empty prompt" and a
 * `rawText === ""` test alone would let a text-only send through to an agent
 * that cannot take images at all — sending `[image-1]` to a model that receives
 * no image, which is worse than the empty prompt those guards exist to block.
 * `""` is FALSE here on purpose ("nothing but markers" is the question, not
 * "nothing"), so a caller keeps its own emptiness check.
 *
 * UNTOUCHED BY THE SPELLING CHANGE: it reads `IMAGE_MARKER_RE`, so the bracketed
 * arm landing in the pattern is all it took. It accepts all three readable
 * spellings and nothing else, which is why a draft of `[image-1]` is TRUE and a
 * bare `image-1` in prose is not.
 */
export function draftIsMarkerOnly(text: string): boolean {
  const t = text.trim();
  if (t === "") return false;
  return t.replace(IMAGE_MARKER_RE, "").trim() === "";
}

/**
 * Rewrite the draft after the attachment at 1-based position `removedAt` was
 * removed: drop the marker numbered `removedAt`, and decrement every marker ABOVE it.
 *
 * Keyed on the NUMBER, not on the order the markers appear in the text — a
 * marker lands at the caret, so text order and staging order can differ, and a
 * positional rescan would then delete the wrong marker.
 *
 * TWO PASSES, and the whitespace contract is part of the spec (without it the
 * deletion leaves orphan blanks):
 *  1. delete the named marker, THEN repair the SEAM it leaves: drop the blanks
 *     the marker was wrapped in and keep exactly one space when the marker sat
 *     BETWEEN words (none at either boundary of the draft). The repair is
 *     seam-local on purpose — a global "collapse every run of 2+ spaces" would
 *     rewrite blanks the user typed themselves, far from the deletion. And the
 *     space is deliberately NOT part of the marker match: a match that consumed
 *     a trailing space would swallow the separator following the LAST marker of
 *     a mid-sentence draft (`"see [image-1] and [image-2] now"` would lose the
 *     space before `and`).
 *  2. decrement every marker whose number is above `removedAt`.
 * The repair runs only where a marker was actually deleted, so a draft the user
 * hand-edited keeps its own spacing.
 *
 * THE ARM ORDER HERE IS D4's, and pass 1's three-arm pattern is written out by
 * hand rather than derived from `IMAGE_MARKER_RE` (the number is interpolated, so
 * it cannot be the same pattern). Bracketed first, bare second, and the bare arm
 * is the one that still deletes PROSE — see the note at its declaration, which
 * names that trade-off and the test that pins it.
 *
 * ⚠️ NO PRODUCTION CALLER ANY MORE — RETAINED DELIBERATELY, do not delete it and
 * do not resurrect a caller. Measured on this tree: `grep -rn renumberImageMarkers
 * src src-tauri --include=*.ts --include=*.tsx` outside `*.test.*` names this
 * definition and these prose references — in this file, in `lib/queuedPromptMarkers.ts`,
 * `lib/draftMarkerLedger.ts`, `store/queuedPrompts.ts` and
 * `hooks/useChatAttachments.ts` ("The old call was …"), and no call. The live
 * rewrite is the marker LEDGER (`recordBatch` → `reconcile` → `removeMarker` →
 * `applyMarkerEdits`), on both the composer and the queued-row paths; this
 * function is what it replaced, and its tests are the record of the destructive
 * shape the ledger exists to prevent (card #102). It stays exported as the
 * read-side contract for the whole-draft spelling: a caller that has no ledger —
 * a restored draft, a migration, an ad-hoc rewrite — has this, and nothing else.
 */
export function renumberImageMarkers(text: string, removedAt: number): string {
  // Position 0 means "this id is no longer in the list" (`findIndex` + 1 in the
  // caller). Decrementing "everything above 0" would shift EVERY marker, so an
  // unknown position rewrites nothing.
  if (removedAt < 1) return text;
  // Pass 1 — delete the named marker and repair the SEAM it leaves. The repair
  // is local on purpose: a global "collapse every 2+ space run" would rewrite
  // blanks the user typed themselves, far from the deletion.
  // ALL THREE spellings, so a marker written today is deleted like one written by
  // v0.19.0 or v0.19.1. The `(?![\d])` sits on the BARE arm ONLY: the bracketed
  // arms are self-delimiting (the `]` IS their right boundary), while a bare
  // `image-1` must not match inside `image-12`, and `gpt-image-1` is excluded by
  // the bare arm's `(^|[^\w-])` left boundary (`e` is a word character).
  //
  // ⚠️ THE ASYMMETRY BELOW IS DELIBERATE, AND IT IS D2'S HARM STILL LIVE IN THIS
  // FUNCTION — pinned, not reachable: it has no production caller any more (the
  // list below measures that). Pass 1 deletes a BARE `image-<N>` sitting in
  // prose with NO guard, while a BRACKETED marker of the same number is protected
  // by its own brackets.
  // Measured, this exact string:
  //
  //   "[image-1] we used image-1 in the benchmark"  remove 1
  //     -> "we used in the benchmark"               the PROSE's copy deleted
  //
  // A guard that suppressed the bare arm whenever a bracketed marker of that
  // number was present would be a second, subtler version of the very
  // guess-the-meaning regex the marker ledger (`lib/draftMarkerLedger`) was built
  // to retire — it would decide, from text alone, which occurrence was "really"
  // the marker. So the guess is NOT written and the asymmetry is accepted
  // instead. WHAT IT COSTS TODAY IS MEASURED, NOT ASSUMED:
  //
  //   - The composer stopped calling this at Task 1, onto the ledger
  //     (`useChatAttachments.removeAttachment`: `reconcile` → `removeMarker` →
  //     `applyMarkerEdits`), which knows WHERE the writer put each marker.
  //   - `bcab7321` moved the queue-row editor's thumbnail ✕ off it too —
  //     `src/components/chat/QueueRow.tsx` now runs `renumberQueuedPromptText`
  //     (`lib/queuedPromptMarkers.ts`), the same ledger-scoped rewrite over the
  //     spans the queue fork carried on `QueuedPrompt.markerSpans`. That helper
  //     degrades to REWRITING NOTHING when the spans are absent or do not match,
  //     and says so; it does NOT fall back to this function. Card #102 is that
  //     queue path, and it is headline work on this branch.
  //   - So the exposure above is PINNED, NOT LIVE: `grep -rn renumberImageMarkers
  //     src src-tauri --include=*.ts --include=*.tsx` outside `*.test.*` names
  //     this definition and prose references, and no call — the function has zero
  //     production callers. Nothing in the shipped app reaches this arm any more.
  //   - That is why the guess is still not written: it would buy no safety on a
  //     path no production caller takes, and it would re-import exactly the
  //     guess-the-meaning regex the ledger exists to retire. The shape stays
  //     pinned by tests, which is what makes deleting a caller safe.
  //   - And the composer-side behaviour this asymmetry used to corrupt stays
  //     pinned on the LIVE path:
  //     `useChatAttachments.test.tsx`'s "removing a thumbnail leaves prose that
  //     says image-<digit> ALONE".
  //
  // Pinned rather than discovered: `chatAttachments.test.ts`'s "the bare arm still
  // deletes PROSE (D2's harm …)" — whose title still says "live in the queue path",
  // stale since `bcab7321`; that block's comment carries the retraction — asserts
  // the outcome above exactly.
  const doomed = new RegExp(
    `(^|[^\\w-])(?:\\[image-${removedAt}\\]|image-${removedAt}(?![\\d])|\\[image #${removedAt}\\])`,
    "g",
  );
  let out = "";
  let from = 0;
  let m: RegExpExecArray | null;
  while ((m = doomed.exec(text)) !== null) {
    const left = out + text.slice(from, m.index);
    const after = m.index + m[0].length;
    // Only the SPACE run at the seam is ours to touch — a newline is the
    // user's line structure, not a marker separator.
    const leftCut = left.replace(/ +$/, "");
    let right = after;
    while (text.charAt(right) === " ") right++;
    const atStart = leftCut.trim() === ""; // nothing but blanks precedes the seam
    const atEnd = text.slice(after).trim() === ""; // nothing follows it
    const hadSeparator = leftCut.length !== left.length || right !== after;
    // One space survives the seam only when the marker sat BETWEEN words; at
    // either boundary of the draft the exposed blank goes with it (otherwise
    // the deletion leaves a leading / trailing space behind).
    const seam = atStart || atEnd || !hadSeparator ? "" : " ";
    out = leftCut + seam;
    from = right;
  }
  out += text.slice(from);
  // Pass 2 — decrement every marker ABOVE the removed one (keyed on the
  // number, so text order is irrelevant).
  return out.replace(
    IMAGE_MARKER_RE,
    (whole, boundary: string, ...rest: string[]) => {
      const n = Number(markerNumberOf(rest));
      // `boundary` is the pattern's LEADING capture and it is INSIDE `whole`, so
      // a replacement emitting only the marker would eat the separator before it
      // and weld the marker to the previous word. Re-emit it.
      if (n > removedAt) return `${boundary ?? ""}${imageMarker(n - 1)}`;
      return whole;
    },
  );
}

/**
 * Bump every marker's number by `by` (used when attachments are re-prepended
 * ahead of ones the user staged meanwhile).
 *
 * `renumberImageMarkers` answers "an attachment LEFT the list"; this answers
 * the mirror image, "N attachments joined the FRONT of it". The numbers are
 * POSITIONAL (see `imageMarker`), so inserting ahead of a picture moves that
 * picture — and every marker naming it — down by `N`. Skipping the shift is
 * the inverted-mapping bug: the draft says `[image-1]`, the list's slot 1 now
 * holds a different picture, and the prompt names the wrong image.
 *
 * The SAME no-looser-pattern discipline as the renumber: the match is the
 * exact literal via `IMAGE_MARKER_RE`, so prose like `issue #3` never moves.
 * `by === 0` returns the text untouched (nothing was inserted, so nothing is
 * ours to rewrite — and a `replace` would still re-emit every marker).
 *
 * A marker it rewrites comes back in the CURRENT spelling (`imageMarker(n + by)`),
 * whatever spelling the draft held — D3 keeps all three READABLE, and only what is
 * written is new. So a legacy `image-1` in a draft is shifted to `[image-2]`, not
 * to `image-2`.
 *
 * ⚠️ NO PRODUCTION CALLER ANY MORE — RETAINED DELIBERATELY, do not delete it and
 * do not resurrect a caller. Measured on this tree: `grep -rn shiftImageMarkers
 * src src-tauri --include=*.ts --include=*.tsx` outside `*.test.*` and outside
 * comments names this definition and nothing else — `hooks/useChatAttachments.ts`
 * records that it stopped importing this function when staging moved onto
 * `shiftMarkers` (the ledger's span shift), and `lib/draftMarkerLedger.ts` cites
 * it as the contract `shiftMarkers` mirrors. It stays exported as the read-side
 * contract for the whole-draft spelling, alongside `renumberImageMarkers`; its
 * tests are what pins the `n + by >= 1` guard and the no-looser-pattern rule the
 * ledger's own guards were written against.
 */
export function shiftImageMarkers(text: string, by: number): string {
  if (by === 0) return text;
  return text.replace(
    IMAGE_MARKER_RE,
    (whole, boundary: string, ...rest: string[]) => {
      const n = Number(markerNumberOf(rest));
      // Guard the one case the arithmetic cannot express: a shift that would
      // drive a marker to 0 or below invents a number no attachment holds, so
      // leaving it alone is the only honest answer. Unreachable from the current
      // caller (`by` is a list length), pinned rather than assumed.
      //
      // The boundary is re-emitted for the same reason as in
      // `renumberImageMarkers`: it sits inside `whole`, so dropping it welds the
      // shifted marker to the word before it.
      return n + by >= 1
        ? `${boundary ?? ""}${imageMarker(n + by)}`
        : whole;
    },
  );
}
