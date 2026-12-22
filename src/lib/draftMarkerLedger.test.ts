import { describe, expect, test } from "vitest";
import { imageMarker } from "./chatAttachments";
import {
  applyMarkerEdits,
  findSingleBoundedMarker,
  reconcile,
  recordBatch,
  removeMarker,
  seamAwareRange,
  shiftMarkers,
  type MarkerEdit,
  type MarkerSpan,
} from "./draftMarkerLedger";

/**
 * `draftMarkerLedger` — the memory that stops a thumbnail ✕ from rewriting prose.
 *
 * WHY THIS MODULE EXISTS. `renumberImageMarkers(text, n)` and
 * `shiftImageMarkers(text, by)` are whole-draft regexes whose entire contract is
 * `(text, number)`: no offset, no span, no attachment id, and nothing in the
 * current call graph could carry one. Under the delimiter-free spelling
 * (`image-3`, no brackets — the one v0.19.1 wrote) there is NO WAY to tell a marker
 * the app inserted from prose that happens to say the same thing, so a whole-draft
 * regex deletes both:
 *
 *   "compare image-1; also we used image-3 in the benchmark"   remove #3
 *     -> "compare image-1; also we used in the benchmark"      (prose DELETED)
 *   "look image-1 and image-2, we used image-3 in the benchmark" remove #2
 *     -> "look image-1 and, we used [image-2] in the benchmark"  (a MARKER was
 *                                                                  decremented)
 *
 * BOTH OUTPUTS ARE MEASURED by running `renumberImageMarkers` on those two inputs,
 * and the second one's brackets are not a typo: pass 2 re-emits every survivor as
 * `imageMarker(n - 1)`, so the decremented marker comes back BRACKETED while the
 * prose around it does not. In that input `image-2` was PROSE and survives as
 * itself; the `[image-2]` in the output is the WRITER's marker, renamed. The
 * annotation therefore cannot read "prose shifted" — what shifted is a marker, and
 * what vanished is prose.
 *
 * The fix is to stop guessing from the text and start REMEMBERING where the
 * writer put each marker. A span is a NUMBER and two OFFSETS (D5) — never the
 * marker text — because a stored `text` field is both a span's identity and its
 * value, and renumbering a survivor then overwrites the very string `reconcile`
 * checks against the draft.
 *
 * THE SPELLINGS IN THIS FILE. The writer emits `[image-N]` (the current spelling),
 * so every fixture draft here holds bracketed markers and every span's `end -
 * start` is 9 for a single-digit number. The bare `image-N` literals that remain —
 * in the boundary tests, the digit-boundary test and the `applyMarkerEdits`
 * splice fixtures — are PROSE or a legacy spelling on purpose, and each says so
 * where it appears. D3 keeps all three spellings readable, so a ledger may meet
 * any of them in a draft it re-validates.
 *
 * THESE TESTS CARRY THE EIGHT RULES, each with the mutation that reddens it:
 *   1. `recordBatch` numbering, walked per marker (no fixed stride)  -> "walks"
 *   2. `removeMarker` + the `removedAt < 1` no-op                    -> "the guard"
 *   3. `shiftMarkers` + the `by === 0` no-op + the drop-below-1 guard
 *   4. `reconcile` case 1 (offsets still hold the marker's text)
 *   5. `reconcile` case 2 (bounded re-anchor: exactly one hit or drop)
 *   6. `applyMarkerEdits` (right-to-left, overlaps DROPPED)
 *   7. `seamAwareRange` (the four branches)
 *   8. the stride invariant across 9 -> 10
 */

/** The draft a batch of markers is recorded against — the shapes `insertAtCaret` produces. */
const THREE_AT_ZERO = "[image-1] [image-2] [image-3]";

/** Record one batch of three at 0 (the unfocused-append shape: empty draft, no seam). */
function threeSpans(): MarkerSpan[] {
  return recordBatch([], 0, 1, 3);
}

/**
 * The edit set `removeAttachment` builds: the doomed span's SEAM-EXTENDED range
 * replaced by `""`, and one per survivor whose MARKER-ONLY range is replaced by
 * its new number.
 *
 * THE TWO RANGE KINDS ARE NOT INTERCHANGEABLE, and getting this wrong is the
 * difference between a renumber and a corruption. A survivor's range has to be
 * the marker itself: seam-EXTENDING it walks into the separator that the doomed
 * span's own extended range also claims, the two then overlap, and the overlap
 * rule drops the survivor's edit — which is exactly how `image-2image-2` gets
 * produced. The doomed span owns the seam (D7 repairs it once, at the deletion);
 * a survivor only ever changes its NUMBER, so it splices its own marker alone.
 */
function removeEdits(
  draft: string,
  doomed: MarkerSpan,
  survivors: readonly MarkerSpan[],
): MarkerEdit[] {
  return [
    { ...seamAwareRange(draft, doomed, survivors), replacement: "" },
    ...survivors.map((s) => ({
      start: s.start,
      end: s.end,
      replacement: imageMarker(s.n),
    })),
  ];
}

describe("recordBatch", () => {
  test("rule 1: count 0 returns the input IDENTICAL (a wholly rejected batch records nothing)", () => {
    // `addImageAttachments` can reject a whole batch, and then `insertAtCaret`
    // never runs — recording a span for a marker that was never inserted would
    // put a phantom marker in the ledger. `toBe` (not `toEqual`) because the
    // identity is the rule: no new array, no re-allocated spans.
    const spans = threeSpans();
    expect(recordBatch(spans, 0, 1, 0)).toBe(spans);
  });

  test("rule 1: a batch of three appends one span per marker, numbered ascending", () => {
    // `[image-N]` is NINE characters for a single-digit N, so the spans step by
    // ten (nine of marker, one of the `join(" ")` separator).
    expect(threeSpans()).toEqual([
      { n: 1, start: 0, end: 9 },
      { n: 2, start: 10, end: 19 },
      { n: 3, start: 20, end: 29 },
    ]);
  });

  test("rule 1: a batch appended to a NON-EMPTY draft starts at batchStart, not 0", () => {
    // The `+` picker and a drop onto an unfocused composer append after prose,
    // so `batchStart` is non-zero and every span must carry it.
    const spans = recordBatch([], "explain this".length + 1, 1, 2);
    expect(spans).toEqual([
      { n: 1, start: 13, end: 22 },
      { n: 2, start: 23, end: 32 },
    ]);
    expect("explain this [image-1] [image-2]".slice(spans[0]!.start, spans[0]!.end)).toBe(
      "[image-1]",
    );
    expect("explain this [image-1] [image-2]".slice(spans[1]!.start, spans[1]!.end)).toBe(
      "[image-2]",
    );
  });

  test("rule 1: the numbering is appended, not overwritten, when spans already exist", () => {
    // A second staging event in the same draft: the earlier spans survive and
    // the new ones continue the count (the numbers name THIS message's list).
    const first = threeSpans();
    const both = recordBatch(first, 30, 4, 1);
    expect(both).toHaveLength(4);
    expect(both[0]).toEqual({ n: 1, start: 0, end: 9 });
    expect(both[3]).toEqual({ n: 4, start: 30, end: 39 });
  });

  test("rule 1: marker offsets are WALKED per text, not computed from a fixed stride", () => {
    // `[image-9]` is 9 characters and `[image-10]` is 10, so a stride of
    // "length of the first marker + one separator" desynchronises every span
    // after 9 -> 10 by one character. Walk `imageMarker(first + i)`.
    const spans = recordBatch([], 0, 9, 4);
    const draft = [9, 10, 11, 12].map((n) => imageMarker(n)).join(" ");
    expect(spans.map((s) => draft.slice(s.start, s.end))).toEqual([
      "[image-9]",
      "[image-10]",
      "[image-11]",
      "[image-12]",
    ]);
  });

  test("rule 8: twelve spans from 1..12 slice out of their own joined text exactly", () => {
    // THE STRIDE INVARIANT. `[start, end)` sliced out of
    // `[1..12].map(imageMarker).join(" ")` must be EXACTLY the span's own
    // marker text — crossing 9 -> 10 is the case a fixed stride gets wrong.
    const draft = Array.from({ length: 12 }, (_, i) => imageMarker(i + 1)).join(" ");
    const spans = recordBatch([], 0, 1, 12);
    expect(spans).toHaveLength(12);
    expect(spans.map((s) => draft.slice(s.start, s.end))).toEqual(
      Array.from({ length: 12 }, (_, i) => imageMarker(i + 1)),
    );
    // Spelled out, so a stride bug that happens to round-trip cannot hide: the
    // tenth span starts one character later than a stride-of-10 would put it
    // (`[image-1]`..`[image-9]` are 9 markers x 9 chars + 9 separators = 90).
    expect(spans[9]).toEqual({ n: 10, start: 90, end: 100 });
  });
});

describe("removeMarker", () => {
  test("rule 2: removes the named span and renumbers the survivors above it", () => {
    expect(removeMarker(threeSpans(), 2)).toEqual([
      { n: 1, start: 0, end: 9 },
      { n: 2, start: 20, end: 29 },
    ]);
  });

  test("rule 2: a span BELOW the removed one keeps its number AND its offsets", () => {
    expect(removeMarker(threeSpans(), 3)).toEqual([
      { n: 1, start: 0, end: 9 },
      { n: 2, start: 10, end: 19 },
    ]);
  });

  test("rule 2: removedAt < 1 returns the input IDENTICAL (an unknown position rewrites nothing)", () => {
    // `findIndex` + 1 in the caller yields 0 for an id that is no longer in the
    // list; "remove everything numbered above 0" would shift EVERY marker.
    // Mirrors the shipped `renumberImageMarkers` guard. `toBe`, not `toEqual`.
    const spans = threeSpans();
    expect(removeMarker(spans, 0)).toBe(spans);
    expect(removeMarker(spans, -1)).toBe(spans);
  });

  test("rule 2: removing a number no span holds is a no-op that still renumbers nothing", () => {
    const spans = threeSpans();
    expect(removeMarker(spans, 9)).toEqual(spans);
    expect(removeMarker(spans, 9)).not.toBe(spans); // a NEW array, equal contents
  });
});

describe("shiftMarkers", () => {
  test("rule 3: by 0 returns the input IDENTICAL", () => {
    const spans = threeSpans();
    expect(shiftMarkers(spans, 0)).toBe(spans);
  });

  test("rule 3: every span's number moves by `by`, offsets untouched", () => {
    expect(shiftMarkers(threeSpans(), 7)).toEqual([
      { n: 8, start: 0, end: 9 },
      { n: 9, start: 10, end: 19 },
      { n: 10, start: 20, end: 29 },
    ]);
  });

  test("rule 3: a span that would fall BELOW 1 is DROPPED (a number no attachment holds)", () => {
    // Mirrors `shiftImageMarkers`'s `n + by >= 1` guard: a negative number names
    // no picture, so the honest answer is to drop the span rather than emit it.
    // `[image-1]` is 9 characters, so shifting by -1 puts the third span's number
    // at 2 while its offsets stay where `[image-3]` was — offsets are only ever
    // re-validated by `reconcile`, never by an arithmetic shift.
    expect(shiftMarkers(threeSpans(), -1)).toEqual([
      { n: 1, start: 10, end: 19 },
      { n: 2, start: 20, end: 29 },
    ]);
    expect(shiftMarkers(threeSpans(), -2)).toEqual([{ n: 1, start: 20, end: 29 }]);
    expect(shiftMarkers(threeSpans(), -3)).toEqual([]);
  });
});

describe("reconcile", () => {
  test("rule 4: an UNEDITED draft keeps every span's offsets unchanged", () => {
    // Case 1: the text at the recorded offsets IS the marker of that number, so
    // the span is trusted verbatim — compared against `imageMarker(span.n)`,
    // never against a stored string (D5).
    const spans = threeSpans();
    expect(reconcile(spans, THREE_AT_ZERO)).toEqual(spans);
  });

  test("rule 4: an untouched span is returned as the SAME object (nothing to rewrite)", () => {
    const spans = threeSpans();
    const out = reconcile(spans, THREE_AT_ZERO);
    expect(out[0]).toBe(spans[0]);
  });

  test("rule 5: a span re-anchors when the draft GREW before it", () => {
    // Case 2: the offsets moved, so case 1 fails — but the marker's text is
    // still uniquely identifiable, so the span survives with new offsets.
    //
    // The growth is a SPACE, which is the shape `insertAtCaret` produces (it
    // prepends one when the character before the caret is not already
    // whitespace) and the shape a user's own typing produces at a word boundary.
    // A LETTER would not do: `X[image-1]` still fails the boundary for the BARE
    // spelling (`Ximage-1`), and the bracketed spelling's boundary is satisfied by
    // the `[` — which is why the DROPPED case below is the bare one.
    const spans = threeSpans();
    const draft = " " + THREE_AT_ZERO; // " [image-1] [image-2] [image-3]"
    expect(reconcile(spans, draft)).toEqual([
      { n: 1, start: 1, end: 10 },
      { n: 2, start: 11, end: 20 },
      { n: 3, start: 21, end: 30 },
    ]);
  });

  test("rule 5: a span whose text moved PAST inserted prose re-anchors onto it", () => {
    // The same re-anchor reached the other way: prose was typed BEFORE the
    // markers, so the offsets are wrong by the length of the prose and the
    // markers have to be found again.
    const spans = threeSpans();
    const draft = "hello " + THREE_AT_ZERO;
    expect(reconcile(spans, draft)).toEqual([
      { n: 1, start: 6, end: 15 },
      { n: 2, start: 16, end: 25 },
      { n: 3, start: 26, end: 35 },
    ]);
  });

  test("rule 5: a span whose marker text is GONE is dropped, not clamped", () => {
    // The user backspaced `[image-2]` out; there is nothing to re-anchor onto.
    expect(reconcile(threeSpans(), "[image-1] [image-3]")).toEqual([
      { n: 1, start: 0, end: 9 },
      { n: 3, start: 10, end: 19 },
    ]);
  });

  test("rule 5: a span for n:3 whose offsets moved, against a draft holding image-3 TWICE, is AMBIGUOUS and dropped", () => {
    // D6's accepted consequence: exactly ONE hit re-anchors, ZERO or TWO-OR-MORE
    // drops. Clamping to the first hit would silently point the marker at the
    // wrong occurrence.
    //
    // THE OFFSETS HAVE TO HAVE MOVED for this to test case 2 at all. A span
    // recorded at a position that still holds its own marker never reaches the
    // re-anchor — case 1 trusts it — so an ambiguous draft with an UNMOVED span
    // is correctly kept, and asserting `[]` there would be testing the wrong
    // branch. Here the draft grew, so every offset is stale and the search runs.
    //
    // THE TWO COPIES ARE THE WRITER'S SPELLING on purpose: the harm is the reader
    // finding a marker's text where the writer did not put it, and that is exactly
    // what a second `[image-3]` typed by hand does now. (A bare `image-3` beside a
    // bracketed one is ALSO two candidates — `findSingleBoundedMarker` searches
    // every readable spelling — but the bracketed pair is the shape the current
    // writer can produce twice.)
    const spans = [{ n: 3, start: 0, end: 9 }];
    const draft = "moved [image-3] and again [image-3]";
    expect(reconcile(spans, draft)).toEqual([]);
    // The same draft with the span's offsets pointing AT one of the two hits is
    // case 1 and is kept — which is the difference between "ambiguous" and
    // "unmoved", and why the two above are different assertions.
    expect(reconcile([{ n: 3, start: 6, end: 15 }], draft)).toEqual([
      { n: 3, start: 6, end: 15 },
    ]);
  });

  test("rule 5: the re-anchor respects the digit boundary — n:1 does NOT match inside image-12", () => {
    // `IMAGE_MARKER_RE`'s discipline: the match is not followed by a digit, so a
    // span for `image-1` must not re-anchor onto the `image-1` prefix of
    // `image-12`. Zero hits -> dropped. The draft's `image-12` is the BARE
    // spelling here on purpose — a BRACKETED `[image-12]` is self-delimiting and
    // could never satisfy this arm's `(?![\d])` test in the first place.
    const spans = [{ n: 1, start: 0, end: 9 }];
    expect(reconcile(spans, "only image-12 here")).toEqual([]);
  });

  test("rule 5: the re-anchor respects the LEFT boundary — n:1 does NOT match inside gpt-image-1", () => {
    // The left arm is `(^|[^\w-])`: a word character or a hyphen before the
    // marker means the run is one word (`gpt-image-1`, `hero-image-1.png`), not
    // a marker. Zero hits -> dropped. The BARE spelling is the one this test is
    // about: a bracketed candidate's `[` IS a boundary character, so
    // `gpt-[image-1]` would re-anchor — and should, because those brackets are the
    // writer's delimiter and no prose produces that shape by accident.
    const spans = [{ n: 1, start: 0, end: 9 }];
    expect(reconcile(spans, "gpt-image-1")).toEqual([]);
  });

  test("rule 5: the re-anchor reads the boundary from the ORIGINAL draft, not from `out`", () => {
    // The left-boundary character can sit BEFORE the previous span's `end` and be
    // consumed by it (`"a [image-1] b [image-2]"`): reading the boundary out of the
    // partially-built result would misjudge the second span.
    //
    // ⚠️ WHAT THIS TEST DOES AND DOES NOT PROVE, measured against the implementation
    // rather than reasoned about: it is GREEN ON A STUB. `reconcile(spans, "")`
    // returns `[]` here too, and so does the original two-span fixture's sibling
    // case — the property it names (a boundary read out of `out` rather than the
    // original) is not something this fixture can falsify, because the failure mode
    // it describes needs a span whose re-anchor SUCCEEDS while an earlier span's
    // consumed boundary would have vetoed it. It is kept as a regression pin, not
    // as evidence.
    //
    // THE FIXTURE IS BRACKETED because a bare `image-1` cannot be WELDED to a word
    // and still be findable: `bimage-1` has a letter before it, so the boundary
    // fails and the span is dropped for the right reason instead. The bracketed
    // form is the one where `[` satisfies the boundary, which is the shape a
    // re-spelled draft actually takes.
    const spans = [
      { n: 1, start: 2, end: 11 },
      { n: 2, start: 14, end: 23 },
    ];
    const draft = "a [image-1] b [image-2]";
    const out = reconcile(spans, draft);
    expect(out).toEqual([
      { n: 1, start: 2, end: 11 },
      { n: 2, start: 14, end: 23 },
    ]);
    // Every surviving span points at its OWN marker text in the ORIGINAL draft —
    // the property that matters, checked against the text rather than the offsets.
    for (const s of out) {
      expect(draft.slice(s.start, s.end)).toBe(imageMarker(s.n));
    }
    // And the negative half of the same rule: a WELDED bare run is dropped.
    expect(reconcile([{ n: 2, start: 10, end: 17 }], "a image-1 bimage-1")).toEqual([]);
  });

  test("rule 5: a LEGACY `[image #N]` marker the offsets still point at survives", () => {
    // v0.19.0 wrote `[image #3]`, which is still accepted on read. Case 1 is
    // about the marker being IDENTIFIABLE at the recorded offsets, so a span
    // that has not moved keeps its offsets even though the spelling differs.
    const spans = [{ n: 3, start: 0, end: 10 }];
    expect(reconcile(spans, "[image #3] tail")).toEqual([{ n: 3, start: 0, end: 10 }]);
  });

  test("rule 5 / D5: a renumbered survivor re-anchors onto the marker it became, never onto a deleted one", () => {
    // THE POISONED-IDENTITY REGRESSION — the test that fails on a ledger storing
    // `text`. Record three markers, remove #2, so #3's span is renumbered to
    // `n: 2` while its OFFSETS still point at where `[image-3]` was (20..29).
    //
    // A ledger storing `text` would have overwritten that span's text with
    // `[image-2]`... and `[image-2]` is ALSO the text of the marker sitting at
    // 10..19 in the original draft, whose span was doomed. The identity test would
    // then be satisfied by the WRONG occurrence, and the re-anchor would "rescue"
    // the span onto an offset belonging to a marker that the rewrite has already
    // replaced — producing a duplicate marker, which is the inverted
    // marker-to-image mapping the existing comment block exists to prevent.
    //
    // Here the identity is the NUMBER, so the span is matched by what it IS and
    // re-anchored by where its text actually is.
    const original = "[image-1] [image-2] [image-3]";
    const spans = recordBatch([], 0, 1, 3);
    const after = removeMarker(spans, 2);
    // The survivor is #2 with the offsets #3 had.
    expect(after).toEqual([
      { n: 1, start: 0, end: 9 },
      { n: 2, start: 20, end: 29 },
    ]);
    // The rewrite produces `[image-1] [image-2]` — never a duplicate.
    const rewritten = applyMarkerEdits(
      original,
      removeEdits(original, spans[1]!, after),
    );
    expect(rewritten).toBe("[image-1] [image-2]");
    // Reconciling against the REWRITTEN draft moves the survivor from #3's old
    // slot (20..29, now past the end) onto the `[image-2]` that is really there.
    expect(reconcile(after, rewritten)).toEqual([
      { n: 1, start: 0, end: 9 },
      { n: 2, start: 10, end: 19 },
    ]);
    // And against the ORIGINAL draft it lands on the same place: the one
    // `[image-2]` in that text is at 10..19, which is the marker the doomed span
    // occupied — the survivor genuinely is that picture now.
    expect(reconcile(after, original)).toEqual([
      { n: 1, start: 0, end: 9 },
      { n: 2, start: 10, end: 19 },
    ]);
    // The invariant that matters: no span anywhere in the ledger points at a
    // position whose text is a marker of a DIFFERENT number. `imageMarker(s.n)`
    // rather than a hand-written `image-${s.n}` — the assertion is about the
    // CURRENT spelling, and a template here would keep passing after the next
    // re-spelling while the thing it checks had moved.
    for (const s of reconcile(after, rewritten)) {
      expect(rewritten.slice(s.start, s.end)).toBe(imageMarker(s.n));
    }
  });
});

/**
 * RULE 5, CASE 2's RANGE. A re-anchor returns a POSITION; the SPAN's `end` has to
 * come from the text that was actually matched, because the three readable
 * spellings are three different LENGTHS — `[image-1]` is 9 characters, `image-1`
 * is 7, `[image #1]` is 10 — and a range built from `imageMarker(n).length` is
 * only ever right for the middle of those.
 *
 * WHY THIS IS A DELETION BUG AND NOT A RENUMBER BUG. Both arms of a removal
 * replace `text[start..end)` and only one of them cares how long the range is:
 *  - a RENUMBER replaces the range with `imageMarker(n)`, so a range too short
 *    leaves the tail of the OLD spelling behind and a range too long eats prose
    — visible either way, but the range is never the whole answer;
 *  - a DELETION replaces it with `""`, so the range length is the ENTIRE
 *    replacement. A range one character short leaves one orphan character in the
 *    draft; one character long eats a character of the user's prose. There is no
 *    replacement to hide behind.
 * So the "applyMarkerEdits rewrites the range with `imageMarker(n)`" defence
 * covers the renumber arm only, and the deletion arm — the one that runs on every
 * ✕ click — was measuring the wrong length.
 *
 * THE THREE SPELLINGS, measured rather than reasoned about. `[image #N]` is 10
 * characters and `imageMarker(N)` is 9, so a re-anchor onto the v0.19.0 form used
 * to splice 9 of 10 and leave a bare `]`. The BARE `image-N` form is 7 characters
 * and `findSingleBoundedMarker` never offers it as a search candidate: a bare
 * candidate matches inside every `[image-N]` it is looking for (`[image-1]`
 * CONTAINS `image-1`, preceded by `[` and followed by `]`, both of which pass
 * `IMAGE_MARKER_RE`'s own boundaries), so adding it would make the bracketed
 * spelling two hits and drop every re-anchor in this file. That is not a
 * limitation to work around — it is the module's whole reason for existing. A
 * marker the WRITER spelled bare is only ever recoverable through case 1, at the
 * offsets it was recorded with; once those move, D6's "zero hits drops" is the
 * correct answer and the safe one. What the bare row below therefore pins is that
 * the drop is honest: no span is re-anchored onto a position whose text is not
 * that marker, which is what stops a future widening of the candidate list from
 * shipping the orphan silently.
 */
describe("the re-anchor's range comes from the MATCHED TEXT (rule 5, case 2)", () => {
  /** The v0.19.0 spelling, hand-written exactly as the READ side spells it. */
  const LEGACY_V0_19_0 = (n: number): string => `[image #${n}]`;

  test("a re-anchor onto the CURRENT spelling covers the whole marker", () => {
    const draft = "a\n\nb [image-1] c";
    const span: MarkerSpan = { n: 1, start: 2, end: 11 }; // recorded 2 chars short
    const out = reconcile([span], draft);
    expect(out).toEqual([{ n: 1, start: 5, end: 14 }]);
    expect(draft.slice(out[0]!.start, out[0]!.end)).toBe(imageMarker(1));
  });

  test("a re-anchor onto the LEGACY `[image #N]` spelling covers all TEN of its characters", () => {
    const draft = "a\n\nb [image #1] c";
    const span: MarkerSpan = { n: 1, start: 2, end: 11 };
    const out = reconcile([span], draft);
    expect(out).toEqual([{ n: 1, start: 5, end: 15 }]);
    expect(draft.slice(out[0]!.start, out[0]!.end)).toBe(LEGACY_V0_19_0(1));
  });

  test("a re-anchor onto the BARE `image-N` spelling is a DROP, never a 9-character range over 7 characters of text", () => {
    const draft = "a\n\nb image-1 c";
    // Recorded at the offsets a v0.19.1 batch would have given it, which is how a
    // bare marker reaches the ledger at all. The draft has moved, so case 1 fails.
    const span: MarkerSpan = { n: 1, start: 4, end: 11 };
    expect(findSingleBoundedMarker(draft, 1)).toBeNull();
    expect(reconcile([span], draft)).toEqual([]);
    // And no span may be handed back pointing at the bare text under a
    // current-spelling length — that is the orphan, and the drop is what prevents it.
  });

  test.each([
    ["the CURRENT spelling", "[image-1]", 9],
    ["the LEGACY v0.19.0 spelling", "[image #1]", 10],
  ] as const)("a re-anchor onto %s, then applyMarkerEdits, leaves no orphan character", (_label, marker, len) => {
    // THE DELETION CASE, end to end, which is where the length actually lands.
    // The draft is a v0.19.0-era one the user has since typed into: the markers
    // moved, so `reconcile` re-anchors, and then the ✕ deletes the doomed span by
    // its SEAM-EXTENDED range.
    const draft = `see ${marker} now`;
    // Recorded against the offsets BEFORE the user typed `see ` (4 chars), which
    // is the shape a moved ledger takes. The length here is deliberately the
    // CURRENT spelling's, so the span's own `end - start` cannot supply the right
    // answer for the 10-character legacy row.
    const span: MarkerSpan = { n: 1, start: 4, end: 4 + imageMarker(1).length };
    const reconciled = reconcile([span], draft);
    expect(reconciled).toHaveLength(1);
    const doomed = reconciled[0]!;
    expect(draft.slice(doomed.start, doomed.end)).toBe(marker);
    expect(doomed.end - doomed.start).toBe(len);
    const out = applyMarkerEdits(draft, [
      { ...seamAwareRange(draft, doomed), replacement: "" },
    ]);
    expect(out).toBe("see now");
  });

  test("a re-anchor onto the LEGACY spelling under a RENUMBER also leaves no orphan — and the two arms are not the same claim", () => {
    // The renumber arm, for contrast: the range is REPLACED by `imageMarker(n)`,
    // so a 9-character range over a 10-character marker used to leave the `]`
    // behind. This one was already visible; the deletion arm above was not.
    const draft = "a\n\nb [image #1] c [image #2] d";
    const spans: MarkerSpan[] = [
      { n: 1, start: 2, end: 11 },
      { n: 2, start: 18, end: 28 },
    ];
    const reconciled = reconcile(spans, draft);
    expect(reconciled).toEqual([
      { n: 1, start: 5, end: 15 },
      { n: 2, start: 18, end: 28 },
    ]);
    const survivors = removeMarker(reconciled, 1);
    expect(
      applyMarkerEdits(
        draft,
        survivors.map((s) => ({
          start: s.start,
          end: s.end,
          replacement: imageMarker(s.n),
        })),
      ),
    ).toBe("a\n\nb [image #1] c [image-1] d");
  });
});

describe("applyMarkerEdits", () => {
  test("rule 6: an EMPTY edit list returns the text IDENTICAL", () => {
    expect(applyMarkerEdits(THREE_AT_ZERO, [])).toBe(THREE_AT_ZERO);
  });

  test("rule 6: splices right-to-left, so earlier offsets stay valid", () => {
    // Offsets measured, not guessed: `[image-2]` is at 17..26 and `[image-3]` at
    // 36..45 in this draft. Renumber `[image-2]` down to `[image-1]` and delete
    // `[image-3]`; the FIRST edit's offsets must survive the second one being
    // spliced, which is what right-to-left buys.
    //
    // The `image-1` in this draft is PROSE, deliberately: it is the token the
    // splice must not touch, and it is what a bare `image-N` means now.
    const text = "look image-1 and [image-2], we used [image-3] here";
    const edits: MarkerEdit[] = [
      { start: 17, end: 26, replacement: imageMarker(1) },
      { start: 36, end: 45, replacement: "" },
    ];
    expect(applyMarkerEdits(text, edits)).toBe(
      "look image-1 and [image-1], we used  here",
    );
  });

  test("rule 6: an edit overlapping its predecessor is DROPPED, not undefined", () => {
    // A function whose job is not to corrupt text must not have a silent
    // character-dropping path: splicing an overlapping range would eat the
    // characters between the two `start`s. The disjoint tail must still land, or
    // "dropped" would hide as "everything after it vanished".
    const text = "[image-1] [image-2] [image-3]";
    const overlapping: MarkerEdit[] = [
      { start: 0, end: 9, replacement: "A" }, // 0..9
      { start: 4, end: 12, replacement: "B" }, // starts INSIDE the first -> dropped
      { start: 20, end: 29, replacement: "C" }, // disjoint -> lands
    ];
    // Removing 0..9 leaves `"[ima" + "B" + "mage-2] [image-3]"`, and the disjoint
    // tail replaces 20..29 with `C`. The DROPPED edit is visible as the text that
    // SURVIVED inside its own range — `mage-2]` — not as characters missing
    // somewhere else, which is the difference between "dropped" and "ate the
    // middle of the draft".
    expect(applyMarkerEdits(text, overlapping)).toBe("[imaBmage-2] C");
  });

  test("rule 6: unsorted input is sorted before splicing (the caller may pass any order)", () => {
    // Both ranges are seam-extended the way `removeAttachment` builds them: the
    // first marker takes the space AFTER it (0..10) and the last takes the space
    // BEFORE it (19..29), so the survivor's own separators are untouched.
    const text = THREE_AT_ZERO;
    const edits: MarkerEdit[] = [
      { start: 19, end: 29, replacement: "" },
      { start: 0, end: 10, replacement: "" },
    ];
    expect(applyMarkerEdits(text, edits)).toBe("[image-2]");
  });

  test("rule 6: equal starts keep the FIRST in input order (a stable sort)", () => {
    const text = "[image-1]";
    const edits: MarkerEdit[] = [
      { start: 0, end: 9, replacement: "first" },
      { start: 0, end: 3, replacement: "second" },
    ];
    expect(applyMarkerEdits(text, edits)).toBe("first");
  });
});

describe("seamAwareRange", () => {
  test("rule 7 / branch 1: a marker at the START of the draft takes its trailing space, no leading one", () => {
    expect(seamAwareRange("[image-1] tail", { n: 1, start: 0, end: 9 })).toEqual({
      start: 0,
      end: 10,
    });
    // A draft holding nothing else: there is no seam at all, and the trailing
    // run is still consumed — `renumberImageMarkers("[image-1]", 1)` is `""`.
    expect(seamAwareRange("[image-1]", { n: 1, start: 0, end: 9 })).toEqual({
      start: 0,
      end: 9,
    });
  });

  test("rule 7 / branch 2: a marker at the END of the draft takes its leading space, no trailing one", () => {
    expect(seamAwareRange("tail [image-1]", { n: 1, start: 5, end: 14 })).toEqual({
      start: 4,
      end: 14,
    });
  });

  test("rule 7: deleting the only marker after prose consumes the staging trailing space", () => {
    // The caret append shape: `insertAtCaret` prepends a separator before the
    // marker and appends one after it when the draft ends. Removing the only
    // marker must therefore remove both staging spaces, not just the marker.
    const draft = "tail [image-1] ";
    const spans = recordBatch([], "tail ".length, 1, 1);
    expect(
      applyMarkerEdits(
        draft,
        removeEdits(draft, spans[0]!, removeMarker(spans, 1)),
      ),
    ).toBe("tail");
  });

  test("rule 7: deleting the last of two markers preserves the survivor's trailing space", () => {
    // The staging insert appends a space after the batch, so the final marker is
    // followed by whitespace even though another marker survives before it.
    const draft = "[image-1] [image-2] ";
    const spans = recordBatch([], 0, 1, 2);
    const survivors = removeMarker(spans, 2);
    const rewritten = applyMarkerEdits(
      draft,
      removeEdits(draft, spans[1]!, survivors),
    );
    expect(rewritten).toBe("[image-1] ");
  });

  test("rule 7: prose between markers means the survivor does not own the trailing space", () => {
    // The markers were staged in separate batches with prose typed between them.
    // The earlier survivor is before the deletion, but it is not adjacent to the
    // deleted marker's separator, so the staging space at the end goes too.
    const draft = "prose [image-1] and [image-2] ";
    const spans = recordBatch(
      recordBatch([], "prose ".length, 1, 1),
      draft.indexOf("[image-2]"),
      2,
      1,
    );
    const survivors = removeMarker(spans, 2);
    expect(
      applyMarkerEdits(
        draft,
        removeEdits(draft, spans[1]!, survivors),
      ),
    ).toBe("prose [image-1] and");
  });

  test("rule 7: deleting the only marker consumes its surrounding spaces", () => {
    const draft = "[image-1] ";
    const spans = recordBatch([], 0, 1, 1);
    expect(
      applyMarkerEdits(
        draft,
        removeEdits(draft, spans[0]!, removeMarker(spans, 1)),
      ),
    ).toBe("");
  });

  test("rule 7: marker-shaped prose is not a surviving marker", () => {
    const draft = "look [image-2] [image-3] ";
    const spans = recordBatch([], 15, 3, 1);
    expect(
      applyMarkerEdits(
        draft,
        removeEdits(draft, spans[0]!, removeMarker(spans, 3)),
      ),
    ).toBe("look [image-2]");
  });

  test("rule 7 / branch 3: a marker BETWEEN words keeps exactly ONE of its spaces", () => {
    // `"a   [image-1]   b"` covers BOTH full space runs, so removing the range
    // leaves the user's own triple spaces with ONE seam space between them:
    // `"a b"`. That is exactly what the shipped pass 1 produces.
    expect(
      seamAwareRange("a   [image-1]   b", { n: 1, start: 4, end: 13 }),
    ).toEqual({ start: 2, end: 16 });
    // The ordinary one-space shape, for contrast.
    expect(
      seamAwareRange("a [image-1] b", { n: 1, start: 2, end: 11 }),
    ).toEqual({ start: 2, end: 12 });
  });

  test("rule 7 / branch 4: a NEWLINE is the user's line structure and is NEVER touched", () => {
    // The runs a seam repairs are SPACES ONLY. A newline on either side is not a
    // separator, so nothing is extended — and because a newline is not a space,
    // neither side counts as having a separator.
    expect(
      seamAwareRange("a\n[image-1]\nb", { n: 1, start: 2, end: 11 }),
    ).toEqual({ start: 2, end: 11 });
    // BOTH runs here end in a space, so both ARE consumed (the newline itself is
    // not): the span's own range is `3..12`, the leading run is empty (a NEWLINE
    // precedes it, and a newline is not a space) and the trailing two spaces go,
    // leaving `3..14` — `"a\n\n" + "\nb"`.
    expect(
      seamAwareRange("a\n\n[image-1]  \nb", { n: 1, start: 3, end: 12 }),
    ).toEqual({ start: 3, end: 14 });
  });

  test("rule 7: a marker WELDED to a word has no seam to repair", () => {
    // No space on either side, so the range is the marker itself. (The shipped
    // function does not delete such a run at all when it is the BARE spelling,
    // because the left boundary then fails — that is `reconcile`'s business, not
    // the range's. A BRACKETED run does get deleted, `[` being a boundary
    // character, which is the welded-run asymmetry pinned in
    // `chatAttachments.test.ts`.)
    expect(
      seamAwareRange("abimage-1cd", { n: 1, start: 2, end: 9 }),
    ).toEqual({ start: 2, end: 9 });
  });
});

/** The three-marker TABLE: record a batch of three, then remove each in turn. */
describe("the three-marker table (record -> remove -> the string applyMarkerEdits produces)", () => {
  test("removing the FIRST of three gives exactly [image-1] [image-2]", () => {
    // THE headline case. A ledger storing `text` produced `[image-1] [image-1]
    // [image-2]` here — a DUPLICATE marker, i.e. the inverted marker→image mapping
    // the existing comment block exists to prevent.
    const spans = threeSpans();
    const survivors = removeMarker(spans, 1);
    expect(survivors).toEqual([
      { n: 1, start: 10, end: 19 },
      { n: 2, start: 20, end: 29 },
    ]);
    expect(
      applyMarkerEdits(THREE_AT_ZERO, removeEdits(THREE_AT_ZERO, spans[0]!, survivors)),
    ).toBe("[image-1] [image-2]");
  });

  test("removing the SECOND of three gives exactly [image-1] [image-2]", () => {
    // The middle marker is the interesting one: its seam-extended range covers
    // BOTH separators (10..20), and the range keeps ONE space on each side so the
    // survivors do not weld together. `renumberImageMarkers` produces the same
    // string for the same input, so the ledger reproduces the shipped seam repair
    // rather than inventing a second opinion about it.
    const spans = threeSpans();
    const survivors = removeMarker(spans, 2);
    expect(survivors).toEqual([
      { n: 1, start: 0, end: 9 },
      { n: 2, start: 20, end: 29 },
    ]);
    expect(
      applyMarkerEdits(THREE_AT_ZERO, removeEdits(THREE_AT_ZERO, spans[1]!, survivors)),
    ).toBe("[image-1] [image-2]");
  });

  test("removing the THIRD of three gives exactly [image-1] [image-2]", () => {
    const spans = threeSpans();
    const survivors = removeMarker(spans, 3);
    expect(survivors).toEqual([
      { n: 1, start: 0, end: 9 },
      { n: 2, start: 10, end: 19 },
    ]);
    expect(
      applyMarkerEdits(THREE_AT_ZERO, removeEdits(THREE_AT_ZERO, spans[2]!, survivors)),
    ).toBe("[image-1] [image-2]");
  });
});