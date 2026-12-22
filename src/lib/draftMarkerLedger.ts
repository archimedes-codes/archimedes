import { imageMarker } from "./chatAttachments";

/**
 * The DRAFT MARKER LEDGER — the memory that scopes a marker rewrite to what the
 * WRITER produced, instead of to every `image-<digit>` in the draft.
 *
 * WHY THIS MODULE EXISTS. `renumberImageMarkers(text, removedAt)` and
 * `shiftImageMarkers(text, by)` in `./chatAttachments` are whole-draft regexes
 * whose ENTIRE contract is `(text, number)`: they receive no offset, no span and
 * no attachment id, and nothing in the current call graph could carry one. That
 * was harmless while the spelling was `[image #N]` — the brackets made a marker
 * syntactically distinct from prose. It stopped being harmless the moment the
 * writer dropped them (D2): an un-delimited `image-3` makes `see image-3 above`
 * and `we used image-3 in the benchmark` the SAME STRING, and a whole-draft
 * rewrite deletes or decrements both. The writer today brackets its markers again
 * (`[image-N]`), which helps a HUMAN reader — but the reader still accepts every
 * un-delimited spelling forever (D3), so the ambiguity this module exists to
 * escape is still reachable from a draft, and the writer still knows better than
 * to guess.
 *
 *   "compare image-1; also we used image-3 in the benchmark"        remove #3
 *     -> "compare image-1; also we used in the benchmark"           prose DELETED
 *   "look image-1 and image-2, we used image-3 in the benchmark"    remove #2
 *     -> "look image-1 and, we used [image-2] in the benchmark"     the MARKER was
 *                                                                    decremented
 *
 * BOTH OUTPUTS ARE MEASURED, by running the shipped function on those two
 * inputs, and the second one's shape is the point rather than a typo: pass 2
 * re-emits every survivor as `imageMarker(n - 1)`, so the decremented marker comes
 * back BRACKETED while the prose around it does not. `image-3` was PROSE and is
 * gone; `image-2` was PROSE too and survives as itself; the `[image-2]` in the
 * output is the WRITER's marker, renamed — which is why the annotation cannot be
 * "prose shifted": what shifted is a marker, and what vanished is prose.
 *
 * The reader is necessarily generous about that spelling; the WRITER does not
 * have to be. It knows exactly where it put every marker, so it can say so —
 * this module is where it writes that down.
 *
 * A SPAN IS A NUMBER AND TWO OFFSETS, AND NEVER THE MARKER TEXT (D5). Storing the
 * text is a bug with a proven failure mode: if a span's `text` field is both its
 * IDENTITY and its VALUE, then renumbering a survivor (`image-2` -> `image-1`)
 * overwrites the very string `reconcile` checks against the draft, so the identity
 * test passes at a DIFFERENT marker's position and the re-anchor "rescues" the
 * poisoned span onto the wrong offset — a duplicate marker, i.e. the inverted
 * marker-to-image mapping the existing comment block in `chatAttachments.ts`
 * exists to prevent. A number is not text, cannot be poisoned, and makes
 * `removeMarker` / `shiftMarkers` total functions over spans.
 *
 * NOTHING HERE IMPORTS THE TAURI BARREL. A type-only import still leaves the
 * barrel in the module graph (`verbatimModuleSyntax` is set, so the spelling is
 * not even available as an accident), and this module is imported by the composer
 * hook on every render.
 */

/** One marker the app inserted into the draft. DELIBERATELY no `text` field — see D5. */
export interface MarkerSpan {
  /** The marker's 1-based number, i.e. the `N`. */
  n: number;
  /** Index of the marker's first character in the draft it was recorded against. */
  start: number;
  /** One PAST the marker's last character. */
  end: number;
}

/**
 * One splice over the draft. `end` is the range to REMOVE, already extended over
 * the seam (see `seamAwareRange`) — this type never computes one.
 */
export interface MarkerEdit {
  start: number;
  end: number;
  replacement: string;
}

/**
 * Append one span per marker of a batch just inserted at `batchStart` (marker
 * texts joined by `" "` — the shape `stageFiles` builds before handing it to
 * `insertAtCaret`).
 *
 * RULE 1. `count === 0` returns the input IDENTICAL, because
 * `addImageAttachments` can reject a WHOLE batch (an all-unsupported clipboard, a
 * file over the cap) and then `insertAtCaret` never runs — recording a span for a
 * marker that was never inserted would put a phantom marker in the ledger.
 *
 * THE OFFSETS ARE NOT ONE ANCHOR. Marker `i` starts at `batchStart` plus the
 * summed lengths of the first `i` marker texts PLUS ONE SEPARATOR SPACE EACH,
 * because the batch string is built with `.join(" ")`. The texts are therefore
 * WALKED, never assumed to share a stride: `image-9` is 7 characters and
 * `image-10` is 8, so a stride computed from the first marker desynchronises
 * every span after 9 -> 10 by one character, and a wrong `start` is invisible
 * until `reconcile` re-anchors or drops it.
 */
export function recordBatch(
  spans: readonly MarkerSpan[],
  batchStart: number,
  first: number,
  count: number,
): MarkerSpan[] {
  if (count === 0) return spans as MarkerSpan[];
  const out = spans.slice();
  let cursor = batchStart;
  for (let i = 0; i < count; i++) {
    const n = first + i;
    const marker = imageMarker(n);
    out.push({ n, start: cursor, end: cursor + marker.length });
    // The separator between consecutive markers is `join(" ")`'s — one space, and
    // only BETWEEN them (nothing is appended after the last one).
    cursor += marker.length + (i < count - 1 ? 1 : 0);
  }
  return out;
}

/**
 * Drop the span numbered `removedAt` and renumber the survivors above it.
 *
 * RULE 2. Spans below `removedAt` keep their number AND their offsets; spans above
 * it take `n - 1` and KEEP THEIR OFFSETS, because removing a marker from the LIST
 * does not move the text of the ones still in the draft — the offsets are
 * re-validated against the live draft by `reconcile` before anything is spliced.
 *
 * `removedAt < 1` returns the input IDENTICAL, mirroring the shipped
 * `renumberImageMarkers` guard: the caller computes `findIndex(...) + 1`, which is
 * 0 for an id no longer in the list, and "remove everything numbered above 0"
 * would shift EVERY marker.
 */
export function removeMarker(
  spans: readonly MarkerSpan[],
  removedAt: number,
): MarkerSpan[] {
  if (removedAt < 1) return spans as MarkerSpan[];
  // Identify the doomed span BEFORE anything is renumbered. Composing a renumber
  // with a `.filter((s) => s.n !== removedAt)` looks equivalent and is not: the
  // span sitting BELOW the removed one has `n === removedAt - 1` beforehand and
  // `removedAt` afterwards, so after the shift it is indistinguishable from the
  // span being removed and gets destroyed with it. Selecting by identity first
  // makes the shift total over the survivors.
  const survivors: MarkerSpan[] = [];
  for (const s of spans) {
    if (s.n === removedAt) continue;
    survivors.push(s.n > removedAt ? { ...s, n: s.n - 1 } : s);
  }
  return survivors;
}

/**
 * Renumber every span by `by`; a span that would fall below 1 is DROPPED.
 *
 * RULE 3. `by === 0` returns the input IDENTICAL, mirroring the shipped
 * `shiftImageMarkers` no-op: nothing was inserted, so nothing is ours to rewrite.
 * The drop mirrors that function's `n + by >= 1` guard — a shift driving a
 * marker to 0 or below invents a number no attachment holds, so leaving the span
 * in the ledger would let a later removal name a picture that does not exist.
 */
export function shiftMarkers(spans: readonly MarkerSpan[], by: number): MarkerSpan[] {
  if (by === 0) return spans as MarkerSpan[];
  return spans
    .map((s) => ({ ...s, n: s.n + by }))
    .filter((s) => s.n >= 1);
}

/**
 * Keep the spans whose marker text is still identifiable in `text`, re-anchored
 * where needed.
 *
 * RULE 4 (case 1) — a span is TRUSTED while the draft at its own offsets holds a
 * marker of ITS number. The comparison is against `imageMarker(span.n)`, NEVER
 * against a stored string (D5). Every spelling still READ (D3) is accepted here
 * too, because a span that has not moved keeps its offsets whatever it says.
 *
 * ⚠️ THE SPELLING COUPLING, NAMED HERE BECAUSE IT IS LOAD-BEARING AND INVISIBLE.
 * This function and `findSingleBoundedMarker` below each spell the LEGACY form
 * `[image #N]` by hand — the only form they cannot derive. `imageMarker(span.n)`
 * covers WHATEVER the writer emits today, so a future re-spelling of the WRITTEN
 * marker needs no change here; but a reader that stops accepting `[image #N]`
 * would have to change these two sites, and a reader that starts accepting a
 * FOURTH spelling would have to add it to BOTH. The rule is:
 *
 *   READ side (this file):  `imageMarker(n)` + `[image #${n}]` — every spelling
 *                           D3 keeps readable. Append, never replace.
 *   WRITE side:             `imageMarker(n)` alone. Never a literal here.
 *
 * Pinned by "rule 5: a LEGACY `[image #N]` marker the offsets still point at
 * survives" and by the two-candidate ambiguity test, so removing either hand-spelled
 * form reddens a test rather than silently dropping spans.
 *
 * RULE 5 (case 2) — otherwise the marker's text is SEARCHED for, under the same
 * boundaries `IMAGE_MARKER_RE` already enforces (D6): the left boundary is
 * `(^|[^\w-])`, so `gpt-image-1` and `hero-image-1.png` are one word and never a
 * marker, and the match must not be followed by a digit, so `image-1` never
 * matches inside `image-12`. Exactly ONE hit re-anchors; ZERO or TWO-OR-MORE
 * DROPS the span — never clamped, because pointing a marker at the wrong
 * occurrence is worse than leaving it alone.
 *
 * THE ACCEPTED CONSEQUENCE, stated because it is the point and not an oversight:
 * a user who types a second `image-3` beside a real one makes BOTH ambiguous, and
 * the real marker stops renumbering until the next staging action. That is the
 * lesser failure — today the same ✕ click silently DELETES the prose, and in the
 * queue path sends it.
 *
 * The enumeration is an `indexOf` loop and deliberately NOT a `g`-flagged
 * `RegExp` built from marker text: marker text is user-adjacent input, and a
 * pattern compiled from it is a pattern-injection shape this module has no reason
 * to carry.
 */
export function reconcile(spans: readonly MarkerSpan[], text: string): MarkerSpan[] {
  const out: MarkerSpan[] = [];
  for (const span of spans) {
    // CASE 1 — the offsets still hold a marker of this span's number. Trusted
    // verbatim: whatever the spelling, it has not moved, so its offsets are
    // already right. `[image #N]` is accepted here because it is still accepted
    // on read (D3), and a span that has never moved keeps the offsets it was
    // recorded with. THIS IS ONE OF THE TWO HAND-SPELLED READ-SIDE SPELLINGS —
    // see the coupling note at `reconcile`'s doc comment.
    const at = text.slice(span.start, span.end);
    if (at === imageMarker(span.n) || at === `[image #${span.n}]`) {
      out.push(span);
      continue;
    }
    // CASE 2 — a bounded re-anchor. The offsets moved, so search for this
    // number's marker under `IMAGE_MARKER_RE`'s boundaries (D6). The search
    // covers EVERY readable spelling: a draft that moved onto a legacy form (or
    // vice versa) still resolves, and a span whose number appears twice is
    // ambiguous under any of them.
    //
    // ⚠️ THE RANGE COMES FROM THE MATCHED CANDIDATE, NEVER FROM
    // `imageMarker(span.n).length`. Those two are the same length only for the
    // CURRENT spelling; `[image #N]` is one character LONGER than
    // `imageMarker(N)` for every `N` of one digit, so a re-anchor onto the
    // v0.19.0 form used to splice nine of its ten characters and leave a bare `]`
    // in the draft. Whether that shows depends entirely on the arm: a RENUMBER
    // replaces the range with `imageMarker(n)`, so the shortfall leaves a visible
    // tail, while a DELETION replaces it with `""` and the range length is the
    // WHOLE answer — one character short is one orphan character, one character
    // long is one character of the user's prose eaten. Every ✕ click is a
    // deletion, so the deletion arm is the one that shipped broken.
    const hit = findSingleBoundedMarkerSpan(text, span.n);
    if (hit !== null) out.push({ ...span, start: hit.start, end: hit.end });
  }
  return out;
}

/**
 * The ONE position at which a marker of number `n` appears in `text` under
 * `IMAGE_MARKER_RE`'s boundaries, or `null` when there are zero or two-or-more
 * such positions (D6's "exactly one hit, else drop").
 *
 * A PROJECTION of `findSingleBoundedMarkerSpan` below, which returns the matched
 * RANGE. The range is the load-bearing half — see why there — and this export keeps
 * its signature for the callers that only ever place a marker and throw the length
 * away. The ambiguity rule lives in the one function; the two exports cannot
 * disagree about which hit wins because there is only one walk.
 */
export function findSingleBoundedMarker(text: string, n: number): number | null {
  const hit = findSingleBoundedMarkerSpan(text, n);
  return hit === null ? null : hit.start;
}

/**
 * Where a marker of number `n` sits in `text`, AND HOW LONG IT IS — the position
 * `findSingleBoundedMarker` returns plus the length of the CANDIDATE that matched
 * there, or `null` when there are zero or two-or-more such positions (D6's
 * "exactly one hit, else drop").
 *
 * THE LENGTH IS THE POINT and not a convenience. The three readable spellings
 * measure 9, 7 and 10 characters, so a caller handed only a position has to guess
 * the length back, and guessing it as `imageMarker(n).length` is wrong for every
 * spelling but the current one — which is how a re-anchor onto the v0.19.0 form
 * used to leave a bare `]` behind. `reconcile` case 2 takes the RANGE;
 * `findSingleBoundedMarker` above projects it back to a position for callers that
 * only place a marker.
 *
 * The two shapes exist because their callers need different things: one answers
 * "may I place a marker here", this answers "what range does the marker I found
 * occupy". The ambiguity rule is stated ONCE, here, and the position-only export
 * delegates to it — a second walk would be a second thing to get wrong, which is
 * the reason this pair shares an implementation rather than each spelling out the
 * boundaries.
 *
 * EXPORTED, and the reason the position-only twin is exported at all is one caller
 * outside this module: the Edit rewind's `restorePersistedImages` re-derives the
 * ledger's spans from the draft text a rewind put there (see
 * `useChatAttachments.ts`). It needs THE SAME discipline `reconcile` applies in its
 * case 2 — left boundary `(^|[^\w-])`, not followed by a digit, both readable
 * spellings as candidates — and a second copy of that walk is a second thing to get
 * wrong, so there is one. Nothing about the rule changed: it is the same function
 * `reconcile` has always called, with the same "exactly one hit re-anchors, zero or
 * two-or-more DROP, never clamp" outcome, now reachable from a caller that has no
 * spans to re-anchor yet. `reconcile`'s own two-branch shape (case 1 trusts the
 * offsets, case 2 searches) is untouched — a spanless caller has no offsets, so it
 * uses the search arm and nothing else.
 *
 * The boundaries are read out of the ORIGINAL `text` for every candidate, which is
 * what makes two candidates independent of each other: a candidate's left neighbour
 * can sit before a previous span's `end` and be consumed by it, and reading the
 * boundary out of a partially-built result would misjudge it.
 *
 * Both accepted spellings are candidates for every span, so a draft holding
 * `image-3` and `[image #3]` is ambiguous rather than silently resolved to
 * whichever spelling the search happened to try first. READ THAT AGAINST the
 * bare-spelling row in `draftMarkerLedger.test.ts`'s range suite before widening
 * this list: the BARE `image-N` form is NOT a candidate and cannot be made one,
 * because `image-3` is a SUBSTRING of `[image-3]` and its own boundaries pass
 * inside those brackets (`[` precedes it, `]` follows it), so adding the bare form
 * turns every bracketed marker into TWO hits and drops every re-anchor in the file.
 * That substring collision is D2's ambiguity, and it is the reason a marker the
 * writer spelled bare is recoverable only through case 1, at the offsets it was
 * recorded with — once those move, "zero hits, drop" is the correct and safe
 * answer rather than a gap to paper over.
 *
 * ⚠️ `candidates` BELOW IS THE SECOND OF THE TWO HAND-SPELLED READ-SIDE SPELLINGS
 * (the first is case 1's identity test in `reconcile`). `imageMarker(n)` follows
 * the writer; `[image #${n}]` is the legacy form spelled here because nothing can
 * derive it. A future re-spelling of the WRITTEN marker changes `imageMarker`
 * alone and this list stays correct; retiring a READ spelling means editing this
 * list AND case 1. See the coupling note at `reconcile`.
 */
export function findSingleBoundedMarkerSpan(
  text: string,
  n: number,
): { start: number; end: number } | null {
  const candidates = [imageMarker(n), `[image #${n}]`];
  let found: { start: number; end: number } | null = null;
  for (const marker of candidates) {
    let from = 0;
    for (;;) {
      const at = text.indexOf(marker, from);
      if (at < 0) break;
      from = at + 1; // overlapping candidates are distinct positions; count them all
      if (!hasLeftBoundary(text, at)) continue;
      // "Not followed by a digit", the way the `doomed` pattern in
      // `renumberImageMarkers` and `IMAGE_MARKER_RE`'s digit run both enforce: a
      // longer number's marker is not this one's.
      const next = text.charAt(at + marker.length);
      if (next >= "0" && next <= "9") continue;
      if (found !== null) return null; // two hits: ambiguous, and never clamped
      found = { start: at, end: at + marker.length };
    }
  }
  return found;
}

/**
 * The `(^|[^\w-])` left boundary: start of the draft, or a character that is
 * NEITHER a word character NOR a hyphen.
 *
 * THE THREE ARMS ARE ALL LOAD-BEARING, and collapsing them is the bug this
 * spelling exists to prevent. `/[\w-]/.test(prev)` is NOT the negation of
 * `[^\w-]` in the way it reads: `\w` is `[A-Za-z0-9_]`, so `/[\w-]/` matches an
 * ordinary LETTER, and using it directly would reject every marker preceded by a
 * letter — `Ximage-1` would fail the boundary and never re-anchor, which is the
 * single most common shape a draft takes after an edit. The boundary therefore
 * has to be tested as three separate conditions, not one class.
 */
function hasLeftBoundary(text: string, at: number): boolean {
  if (at === 0) return true;
  const prev = text.charCodeAt(at - 1);
  // `\w` is `[A-Za-z0-9_]`, spelled here as ranges rather than as a regex: the
  // boundary is three independent conditions and a single class is the shape that
  // gets this wrong (see the comment above).
  const isLetter =
    (prev >= 65 && prev <= 90) || (prev >= 97 && prev <= 122);
  const isDigit = prev >= 48 && prev <= 57;
  const isUnderscore = prev === 95;
  const isHyphen = prev === 45;
  return !(isLetter || isDigit || isUnderscore || isHyphen);
}

/**
 * Splice `text` RIGHT-TO-LEFT; DROPS any edit overlapping its predecessor.
 *
 * RULE 6. Sorting by `start` DESCENDING is what keeps the earlier offsets valid
 * while later ones are consumed — a left-to-right splice would shift every
 * remaining offset under the reader.
 *
 * The overlap rule is a DROP and not "undefined": after sorting, any edit whose
 * `end` exceeds the `start` of the one already applied is skipped. A function
 * whose job is not to corrupt text must not have a silent character-dropping
 * path — splicing an overlapping range would eat the characters between the two
 * `start`s and the caller would never hear about it. (Sorting is by `start` only,
 * so equal starts keep their input order: `Array.prototype.sort` is stable as of
 * ES2019, which is why the tie-break needs no comparator arm.)
 *
 * An empty list returns `text` IDENTICAL — the same identity discipline the
 * no-op guards above follow, so a caller cannot tell a rewrite from a pass-through
 * by accident.
 *
 * ⚠️ THE ONE MALFORMED INPUT THIS FUNCTION DOES NOT DROP: a NEGATIVE `start`. The
 * overlap test is `edit.end > appliedStart` against the previous edit's `start`,
 * and a negative `start` is below every `appliedStart` seen so far, so it never
 * reads as an overlap — and the splice then writes at a clamped position instead
 * of removing a window: characters are DUPLICATED into the draft, not dropped.
 * Measured, both shapes:
 *
 *   applyMarkerEdits("hello world", [{0,5,"HELLO"}, {-2,3,"X"}])  -> "HELLO world"
 *   applyMarkerEdits("hello world", [{-2,3,"X"}])                 -> "hello worXlo world"
 *
 * The second is the honest one to remember: nothing is refused and the text comes
 * back with an insertion welded into the middle of it. It is unreachable today
 * because `reconcile` gates it — every span that reaches here has offsets taken
 * from a bounded search in the same text (case 1's slice, or case 2's `indexOf`
 * hit), so no `start` can be negative; measured, `reconcile` turns `{n:1,-5,999}`
 * into `{n:1,5,14}` against `"look [image-1] then [image-2]"` and never emits a
 * negative offset. THAT IS THE SAFETY'S OWNER. This function has no input
 * validation of its own and never did, so do not read the DROP sentence above as
 * total over malformed edits.
 */
export function applyMarkerEdits(text: string, edits: readonly MarkerEdit[]): string {
  if (edits.length === 0) return text;
  const sorted = edits.slice().sort((a, b) => b.start - a.start);
  let out = text;
  let appliedStart = Number.POSITIVE_INFINITY; // the `start` already spliced (smallest so far)
  for (const edit of sorted) {
    if (edit.end > appliedStart) continue; // overlaps its predecessor: DROPPED
    out = out.slice(0, edit.start) + edit.replacement + out.slice(edit.end);
    appliedStart = edit.start;
  }
  return out;
}

/**
 * The deletion range for `span`, extended over the surrounding SPACE run (D7).
 *
 * This carries `renumberImageMarkers` pass 1's documented seam repair over to a
 * range the caller splices itself. Dropping it would leave the strip and the draft
 * disagreeing — thumbnail gone, marker still in the text — which is the one thing
 * the repair exists to prevent.
 *
 * THREE RULES, all of them the shipped function's:
 *  - only SPACES are touched. A newline is the user's line structure, so a
 *    `\n` beside the marker is neither consumed nor counted as a separator.
 *  - exactly ONE space survives on each side when the marker sat BETWEEN words.
 *    A run the user typed is not ours to collapse beyond that: the extension stops
 *    at the first character that is not a space.
 *  - NO space at either boundary of the draft, or where there was no separator to
 *    begin with — otherwise the deletion leaves a leading or trailing blank behind.
 */
export function seamAwareRange(
  text: string,
  span: MarkerSpan,
  survivors: readonly MarkerSpan[] = [],
): { start: number; end: number } {
  // Carry pass 1 EXACTLY, which means covering both FULL space runs rather than
  // one space per side. The shipped function trims the left run entirely
  // (`left.replace(/ +$/, "")`) and consumes the right run entirely (`while
  // (text.charAt(right) === " ") right++`), then re-emits ONE seam space between
  // the two survivors. A range that covered only one space per side would leave
  // the rest of the runs behind and the strip and the draft would disagree.
  //
  // A NEWLINE is never a run: both walks compare against `" "` only, so a `\n`
  // beside the marker is left alone and does not count as a separator either.
  let start = span.start;
  while (start > 0 && text.charAt(start - 1) === " ") start--;
  const hadLeft = start !== span.start;
  let end = span.end;
  while (end < text.length && text.charAt(end) === " ") end++;
  const hadRight = end !== span.end;
  const atStart = start === 0;
  // Only a surviving marker immediately before the deletion's left space run
  // owns that separator. An earlier marker separated by prose does not: its
  // presence must not preserve a trailing staging space.
  const hasMarkerBefore = survivors.some((survivor) => survivor.end === start);
  const atEnd = end === text.length && (!hasMarkerBefore || !hadRight);
  const hadSeparator = hadLeft || hadRight;
  // One space survives the seam only when the marker sat BETWEEN words; at either
  // boundary of the draft the exposed blank goes with it, and where there was no
  // separator there is nothing to give back. Expressed as a range: the survivors
  // are `text.slice(0, start)` and `text.slice(end)`, so keeping one space means
  // NOT consuming the last space of the left run, or the first of the right.
  if (atStart || atEnd || !hadSeparator) return { start, end };
  return { start: hadLeft ? start + 1 : span.start, end };
}