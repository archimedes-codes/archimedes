import { describe, expect, test, vi, beforeAll } from "vitest";
import { createChatComposerAttachment, readAttachmentAsBase64, releaseAttachment, addImageAttachments, agentSupportsImages, imageMarker, insertAtCaret, renumberImageMarkers, shiftImageMarkers, draftIsMarkerOnly } from "./chatAttachments";

describe("chatAttachments", () => {
  beforeAll(() => {
    URL.createObjectURL = vi.fn((file: File) => `blob:mock-${file.name}`);
    URL.revokeObjectURL = vi.fn();
  });

  test("createChatComposerAttachment creates correct structure", () => {
    const file = new File(["x"], "s.png", { type: "image/png" });
    const attachment = createChatComposerAttachment(file);
    expect(attachment.mimeType).toBe("image/png");
    expect(attachment.sizeBytes).toBe(1);
    expect(attachment.objectUrl).toBe("blob:mock-s.png");
  });

  test("createChatComposerAttachment infers mime type", () => {
    const file = new File(["x"], "s.webp", { type: "" });
    const attachment = createChatComposerAttachment(file);
    expect(attachment.mimeType).toBe("image/webp");
  });

  test("readAttachmentAsBase64 reads correctly", async () => {
    const file = new File([new Uint8Array([1, 2, 3])], "a.png", { type: "image/png" });
    const attachment = createChatComposerAttachment(file);
    const base64 = await readAttachmentAsBase64(attachment);
    expect(base64).toBe("AQID");
  });

  test("releaseAttachment calls revokeObjectURL", () => {
    const file = new File(["x"], "s.png", { type: "image/png" });
    const attachment = createChatComposerAttachment(file);
    releaseAttachment(attachment);
    expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:mock-s.png");
  });

  describe("addImageAttachments", () => {
    test("rejects non-image files", () => {
      const file = new File(["x"], "a.txt", { type: "text/plain" });
      const { attachments, rejected } = addImageAttachments([], [file]);
      expect(attachments.length).toBe(0);
      expect(rejected[0]).toContain("is not a supported image format");
    });

    test("rejects unsupported image types", () => {
      const file = new File(["x"], "a.svg", { type: "image/svg+xml" });
      const { attachments, rejected } = addImageAttachments([], [file]);
      expect(attachments.length).toBe(0);
      expect(rejected[0]).toContain("is not a supported image format");
    });

    test("rejects files over 10 MiB", () => {
      const file = new File([new Uint8Array(11 * 1024 * 1024)], "big.png", { type: "image/png" });
      const { attachments, rejected } = addImageAttachments([], [file]);
      expect(attachments.length).toBe(0);
      expect(rejected[0]).toContain("exceeds the 10 MiB limit");
    });

    test("rejects more than 8 attachments", () => {
      const existing = Array(8).fill(null).map((_, i) => ({ id: `${i}`, file: new File(["x"], "s.png"), filename: "s.png", mimeType: "image/png", sizeBytes: 1, objectUrl: "url" }));
      const file = new File(["x"], "extra.png", { type: "image/png" });
      const { attachments, rejected } = addImageAttachments(existing, [file]);
      expect(attachments.length).toBe(8);
      expect(rejected[0]).toBe("at most 8 images per message");
    });

    test("accepts valid files", () => {
      const file1 = new File(["x"], "a.png", { type: "image/png" });
      const file2 = new File(["y"], "b.jpg", { type: "image/jpeg" });
      const { attachments, rejected } = addImageAttachments([], [file1, file2]);
      expect(attachments.length).toBe(2);
      expect(rejected.length).toBe(0);
    });
  });

  // ── The `[image #N]` draft markers (Task 3) ──────────────────────────────
  //
  // `N` counts the attachments of ONE message, never the session: the harness
  // (`src-tauri/src/agent/harness/loop.rs`, the `MessageContent::Blocks` build)
  // pushes the text block FIRST and then the images in send order, so "the Nth
  // image of this prompt" is the only reading a model can resolve.

  describe("imageMarker", () => {
    test("is the delimited `[image-N]` marker for a 1-based position", () => {
      expect(imageMarker(3)).toBe("[image-3]");
      expect(imageMarker(1)).toBe("[image-1]");
      expect(imageMarker(9)).toBe("[image-9]");
    });
  });

  describe("insertAtCaret", () => {
    test("adds a space after the inserted markers so typing continues cleanly", () => {
      expect(insertAtCaret("", 0, "[image-1]")).toEqual({
        text: "[image-1] ",
        caret: 10,
        markerStart: 0,
      });
      expect(insertAtCaret("hello", 5, "[image-1]")).toEqual({
        text: "hello [image-1] ",
        caret: 16,
        markerStart: 6,
      });
    });

    test("inserts at the caret and returns the caret AFTER the inserted text", () => {
      const r = insertAtCaret("hello", 5, "[image-1]");
      expect(r).toEqual({
        text: "hello [image-1] ",
        caret: 16,
        markerStart: 6,
      });
    });

    test("inserts MID-string without duplicating an existing separator", () => {
      const r = insertAtCaret("ab cd", 2, "[image-1]");
      expect(r).toEqual({
        text: "ab [image-1]  cd",
        caret: 13,
        markerStart: 3,
      });
      expect(insertAtCaret("ab  cd", 2, "[image-1]")).toEqual({
        text: "ab [image-1]  cd",
        caret: 13,
        markerStart: 3,
      });
      expect(insertAtCaret("ab\ncd", 2, "[image-1]")).toEqual({
        text: "ab [image-1] \ncd",
        caret: 13,
        markerStart: 3,
      });
    });

    test("keeps typing separated from an existing suffix", () => {
      expect(insertAtCaret("draft", 0, "[image-1]")).toEqual({
        text: "[image-1]  draft",
        caret: 10,
        markerStart: 0,
      });
      const mid = insertAtCaret("ab cd", 2, "[image-1]");
      expect(mid).toEqual({
        text: "ab [image-1]  cd",
        caret: 13,
        markerStart: 3,
      });
      expect(mid.text.slice(0, mid.caret) + "x" + mid.text.slice(mid.caret)).toBe(
        "ab [image-1] x cd",
      );
    });

    test("adds no leading space when the character before the caret is whitespace", () => {
      expect(insertAtCaret("a ", 2, "[image-1]")).toEqual({
        text: "a [image-1] ",
        caret: 12,
        markerStart: 2,
      });
      // A caret that follows a NEWLINE still gets no leading blank.
      expect(insertAtCaret("a\n", 2, "[image-1]")).toEqual({
        text: "a\n[image-1] ",
        caret: 12,
        markerStart: 2,
      });
    });

    test("adds no leading blank at the start of the draft", () => {
      expect(insertAtCaret("", 0, "[image-1]")).toEqual({
        text: "[image-1] ",
        caret: 10,
        markerStart: 0,
      });
      expect(insertAtCaret("draft", 0, "[image-1]")).toEqual({
        text: "[image-1]  draft",
        caret: 10,
        markerStart: 0,
      });
    });

    test("clamps a caret outside the string (a stale caret is not a crash)", () => {
      expect(insertAtCaret("ab", 9, "[image-1]")).toEqual({
        text: "ab [image-1] ",
        caret: 13,
        markerStart: 3,
      });
    });

    test("never reuses a line break as a separator (caret stays before the break)", () => {
      // Greptile P2: `"ab\\n\\ncd"` with the caret after `"ab"` used to count the
      // two newlines as reusable separator whitespace, emit NO separator, and
      // restore the caret one character INTO the suffix — past the first line
      // break — so the next typed character landed on the following line.
      // Measured before the fix: caret 13 (the second newline). Now the caret
      // stays on the marker's line, before the break.
      expect(insertAtCaret("ab\n\ncd", 2, "[image-1]")).toEqual({
        text: "ab [image-1] \n\ncd",
        caret: 13,
        markerStart: 3,
      });
      // Typing at the restored caret continues on the marker's line, separated
      // from both the marker and the existing suffix.
      const r = insertAtCaret("ab\n\ncd", 2, "[image-1]");
      expect(r.text.slice(0, r.caret) + "x" + r.text.slice(r.caret)).toBe(
        "ab [image-1] x\n\ncd",
      );
      // A single leading newline is the same shape: one space, caret before it.
      expect(insertAtCaret("ab\ncd", 2, "[image-1]")).toEqual({
        text: "ab [image-1] \ncd",
        caret: 13,
        markerStart: 3,
      });
      // A carriage-return line break is never separator material either.
      expect(insertAtCaret("ab\r\ncd", 2, "[image-1]")).toEqual({
        text: "ab [image-1] \r\ncd",
        caret: 13,
        markerStart: 3,
      });
      // Horizontal whitespace is still reused exactly as before the fix.
      expect(insertAtCaret("ab  cd", 2, "[image-1]")).toEqual({
        text: "ab [image-1]  cd",
        caret: 13,
        markerStart: 3,
      });
      expect(insertAtCaret("ab cd", 2, "[image-1]")).toEqual({
        text: "ab [image-1]  cd",
        caret: 13,
        markerStart: 3,
      });
    });
  });

  describe("renumberImageMarkers", () => {
    // THE WHITESPACE CONTRACT, measured, verbatim. Without it the deletion
    // leaves orphan blanks (`"look at  and stuff"`) — and the shape of the
    // repair is load-bearing: the space is NEVER part of the marker match,
    // because that would swallow the separator following the LAST marker of a
    // mid-sentence draft.
    //
    // FIVE ROWS ARE BRACKETED ON PURPOSE, and the split is by INTENT, not by
    // substitution: those five `image-N`s were MARKERS the writer emitted, so
    // under the new spelling each one is `[image-N]`. A table row that quietly
    // became prose-destroying would read as a regression rather than as the
    // truth, so a bare `image-N` is NOT substituted into these rows.
    //
    // THE SIXTH ROW IS THE EXCEPTION, AND IT IS THE ONLY ROW THAT SAYS
    // "THIS FUNCTION DELETES PROSE". `["look at image-1 and stuff", 1] ->
    // "look at and stuff"` is the LEGACY BARE spelling, and it is the shape harm
    // card #102 was filed against. Its input is deliberately NOT bracketed: pass 1
    // must delete it through the BARE arm, which is the arm with no guard, so the
    // row pins the destructive shape rather than a marker deletion. Measured on
    // this tree — `"look at image-1 and stuff"` minus 1 → `"look at and stuff"`
    // — so it is a true statement about the exported function.
    //
    // ⚠️ WHO CALLS IT TODAY, stated because this comment used to say `QueueRow.tsx`
    // "still calls" it and `bcab7321` moved that path off. Measured:
    // `grep -rn renumberImageMarkers src src-tauri --include=*.ts --include=*.tsx`
    // outside `*.test.*` names the definition in `chatAttachments.ts` and prose
    // references only — `QueueRow.tsx`'s own comment ("It used to be
    // `renumberImageMarkers(current, position)`"), `lib/queuedPromptMarkers.ts`,
    // `lib/draftMarkerLedger.ts`, `store/queuedPrompts.ts` and
    // `hooks/useChatAttachments.ts` ("The old call was …") — and NO call. Both
    // rewrite paths now go through the marker ledger. This function has zero
    // production callers and is retained as the exported read-side contract (its
    // doc says so), which is why the bare-prose row below is still worth pinning:
    // it is the record of what the ledger replaced.
    //
    // WHY IT IS NOT REDUNDANT WITH `["[image-1]", 1] -> ""` above, even though
    // BRACKETING THIS INPUT WOULD YIELD THE SAME OUTPUT STRING (measured:
    // `"look at [image-1] and stuff"` → `"look at and stuff"` too). The output
    // is shared; the ARM is not. The bracketed row's doomed match is a marker,
    // so it cannot say anything about prose, and this row's is not. Deleting
    // the doomed text and repairing the seam it was wrapped in are the two
    // halves of the harm, and only the bare row exercises the first.
    //
    // That row is also DISTINCT from the D2 prose tests further down, which pin
    // the same arm through DIFFERENT input strings ("[image-1] we used image-1
    // in the benchmark" → "we used in the benchmark", and its no-bracketed-
    // marker variant): those assert the harm in a draft that ALSO carries a
    // bracketed marker, this row asserts it in a draft that carries none. Both
    // are wanted; neither stands in for the other. The `"…unbracketed"` row was
    // never bare either: it read `image-1` in v0.19.1 and became
    // `["prose with #3 unbracketed [image-1]", …]` here, the one row of the six
    // whose intent was a MARKER all along.
    //
    // NO ROW HERE is a bare input whose expectation survives unchanged by
    // accident of numbers: `["[image-1] [image-2]", 1] -> "[image-1]"` deletes
    // its doomed marker and re-emits the survivor as `imageMarker(1)`.
    const table: [string, number, string][] = [
      ["[image-1]", 1, ""],
      ["[image-1] [image-2]", 1, "[image-1]"],
      ["a [image-1] [image-2] [image-3] b", 2, "a [image-1] [image-2] b"],
      ["a [image-1] [image-2] [image-3] b", 3, "a [image-1] [image-2] b"],
      ["prose with #3 unbracketed [image-1]", 1, "prose with #3 unbracketed"],
      // BARE ON PURPOSE: the legacy spelling, where the doomed `image-1` is
      // PROSE. Deleted with its seam — the seam repair `lib/queuedPromptMarkers.ts`
      // re-implements for the queued-row path, and the shape the ledger's
      // `seamAwareRange` performs over real spans.
      ["look at image-1 and stuff", 1, "look at and stuff"],
    ];
    for (const [input, removedAt, output] of table) {
      test(`"${input}" minus #${removedAt} → "${output}"`, () => {
        expect(renumberImageMarkers(input, removedAt)).toBe(output);
      });
    }

    test("keys on the NUMBER, not on text order (the caret case)", () => {
      // Markers are inserted AT THE CARET, so the text can hold them in an
      // order that differs from the staging order. Dropping the attachment
      // staged second (#2) deletes `[image-2]` wherever it sits and
      // decrements every number ABOVE 2 — a positional rescan of the text
      // would instead delete the FIRST marker it finds (`[image-2]` here, so
      // the answer would come out as `before [image-2]`).
      expect(renumberImageMarkers("[image-2] before [image-1]", 2)).toBe(
        "before [image-1]",
      );
      // The same shape from the other side: removing #1 leaves #2 in place and
      // shifts it down, even though #2 sits FIRST in the text.
      expect(renumberImageMarkers("[image-2] before [image-1]", 1)).toBe(
        "[image-1] before",
      );
    });

    test("leaves prose that mentions a bare number untouched", () => {
      // The pattern is an EXACT literal per arm — a bare `#3` in prose is not a
      // marker, so it is neither deleted nor decremented (only the bracketed
      // marker above the removed position moves down).
      expect(renumberImageMarkers("issue #3 and [image-4]", 1)).toBe(
        "issue #3 and [image-3]",
      );
    });

    test("still decrements when the removed marker's text is gone from the draft", () => {
      // The user backspaced `[image-1]` out of the draft and then clicks ✕ on
      // attachment 1: nothing is left to delete, but the SURVIVOR still shifts
      // (the draft's numbers must keep naming the right picture).
      expect(renumberImageMarkers("[image-2]", 1)).toBe("[image-1]");
    });

    test("repairs whitespace ONLY when a marker was actually deleted", () => {
      // Nothing named by `removedAt` exists, so the user's own double blanks
      // are not ours to rewrite — the collapse belongs to the deletion, not to
      // the decrement.
      expect(renumberImageMarkers("a  [image-3]  b", 1)).toBe("a  [image-2]  b");
    });

    test("collapses only the blanks the DELETION created, not the user's own", () => {
      // The double space is nowhere near the deleted marker, so it stays: the
      // pass repairs the seam, it does not reformat the draft.
      expect(renumberImageMarkers("a  b [image-1]", 1)).toBe("a  b");
      expect(renumberImageMarkers("keep  spacing [image-1] tail", 1)).toBe(
        "keep  spacing tail",
      );
    });

    test("a welded run: the BARE arm is inert, the bracketed one is still deleted", () => {
      // The bare spelling's cost, measured: `aimage-1b` is ONE WORD, the left
      // boundary `(^|[^\w-])` fails, and nothing is deleted. That is the boundary
      // rule working, not a deletion that lost its separator — and it is the cost
      // `imageMarker`'s doc records for an un-delimited run.
      expect(renumberImageMarkers("aimage-1b", 1)).toBe("aimage-1b");
      // …while the same number WITH a separator is still deleted, and the repair
      // restores exactly the text that was there.
      expect(renumberImageMarkers("a image-1 b", 1)).toBe("a b");
      //
      // THE BRACKETED ARM DOES NOT BUY THAT PROTECTION, and the gap is narrower
      // than the brackets suggest. `a[image-1]b` DELETES to `a]b`: the boundary is
      // satisfied by the `[`, and pass 1's match starts AT the bracket — so the
      // word character before it is untouched and the closing `]` is left behind
      // with nothing opening it. The old `[image #N]` spelling did exactly the same
      // (`a[image #1]b` → `a]b`), so this is not a regression the new spelling
      // introduced; it is the shape that spelling always had, and a bracket that
      // was WELDED into prose is prose with a stray delimiter in it.
      expect(renumberImageMarkers("a[image-1]b", 1)).toBe("a]b");
      // With a separator on either side — the shape the writer actually produces
      // (`insertAtCaret` prepends one blank when the preceding character is not
      // whitespace) — the deletion is clean and the brackets go with the marker.
      expect(renumberImageMarkers("a [image-1] b", 1)).toBe("a b");
    });

    test("leaves a draft with no markers alone", () => {
      expect(renumberImageMarkers("no markers here", 1)).toBe("no markers here");
    });

    test("touches NOTHING for a position below 1 (an unknown attachment)", () => {
      // `removeAttachment` derives the position from `findIndex(...) + 1`, so
      // an id that is no longer in the list yields 0. Decrementing "everything
      // above 0" would shift EVERY marker — a no-op is the only safe answer.
      expect(renumberImageMarkers("[image-1] [image-2]", 0)).toBe(
        "[image-1] [image-2]",
      );
    });

    // ── THE ORDER RULE (D4): the bracketed arm PRECEDES the bare arm ────────
    //
    // `IMAGE_MARKER_RE`'s alternation is `\[image-(\d+)\]` FIRST and
    // `image-(\d+)` second, and the discipline is real: a fourth spelling APPENDS
    // an arm and is never inserted before an existing one.
    //
    // WHAT IS NOT TRUE, measured on this tree: that the order is DETECTABLE from
    // here. A bare-FIRST alternation yields the SAME string for every shape below,
    // because `markerNumberOf` takes the first DEFINED capture and `find` is
    // order-insensitive — so no test in this file can redden on arm order alone.
    // The rule is therefore pinned as a DISCIPLINE (the comment at
    // `IMAGE_MARKER_RE`), and what these tests pin is the property the order
    // exists to protect: a renumbered survivor comes back WHOLE, in the CURRENT
    // spelling, with both delimiters and no orphan `]`.
    //
    // The plan's acceptance line for this rule — `"[image-1] and [image-2]"`
    // minus position 1 → exactly `"[image-1]"` — is NOT the tree's truth, and
    // asserting it would contradict the whitespace contract above: pass 1 deletes
    // the doomed marker AND repairs the seam it was wrapped in, so the survivor
    // keeps the word it was sitting beside. Measured both ways; see the report.
    test("D4: minus position 1 the survivor comes back WHOLE — both brackets, decremented, no orphan", () => {
      // `[image-2]` → `[image-1]`, delimiters intact, and the doomed marker's own
      // seam repaired (the blank before `and` belonged to the deleted marker).
      expect(renumberImageMarkers("[image-1] and [image-2]", 1)).toBe(
        "and [image-1]",
      );
      // …and NOT either half-chipped shape the rule exists to prevent:
      expect(renumberImageMarkers("[image-1] and [image-2]", 1)).not.toContain(
        "] and",
      );
      expect(renumberImageMarkers("[image-1] and [image-2]", 1)).not.toContain(
        "[image-1 ",
      );
    });

    test("D4: a renumber never orphans a bracket, from either end of the draft", () => {
      // The survivor sits BETWEEN two markers, so the seam repair and the
      // re-spelling are exercised at once.
      expect(renumberImageMarkers("a [image-1] b [image-2] c", 1)).toBe(
        "a b [image-1] c",
      );
      // THREE ADJACENT markers, no separator between them: the first is deleted
      // and the second shifted down, and the third is then deleted too — the
      // brackets it leaves behind are `a]b`-shaped prose debris, the welded-run
      // case pinned above, not a marker the renumber half-wrote. The shape D4's
      // own measurement was taken on (`"[image-1][image-2]"`) is the one with a
      // SEPARATOR, and it is clean:
      expect(renumberImageMarkers("[image-1][image-2]", 1)).toBe("[image-1]");
      // A separator on one side is enough for the seam repair to have something
      // to work with, and the survivor stays whole.
      expect(renumberImageMarkers("see [image-1] [image-2] now", 1)).toBe(
        "see [image-1] now",
      );
      // The legacy spellings re-spell the same way: a marker READ in any of the
      // three spellings is WRITTEN in the current one (D3 governs reading only).
      expect(renumberImageMarkers("[image #1] and [image #2]", 1)).toBe(
        "and [image-1]",
      );
      expect(renumberImageMarkers("image-1 and image-2", 1)).toBe(
        "and [image-1]",
      );
    });

    // THE BARE ARM'S PROSE HARM, PINNED BECAUSE IT IS DELIBERATE (D2 / §B).
    //
    // Pass 1 deletes a bare `image-<N>` in prose with NO guard, while a
    // bracketed marker of the same number is protected. Measured, this exact
    // string:
    //
    //   "[image-1] we used image-1 in the benchmark"  remove 1
    //     -> "we used in the benchmark"                the PROSE's copy deleted
    //
    // THE HARM STAYS UNFIXED ON PURPOSE, BUT IT IS PINNED AND NOT LIVE — a
    // previous version of this comment claimed `QueueRow.tsx` still called the
    // function "and the queue path is out of scope for this branch". BOTH HALVES
    // WERE FALSE ON THIS TREE: `bcab7321` — card #102, headline work here — moved
    // the queue-row editor's thumbnail ✕ onto `lib/queuedPromptMarkers.ts`, whose
    // `renumberQueuedPromptText` degrades to rewriting nothing rather than falling
    // back to this function. Measured: `grep -rn renumberImageMarkers src src-tauri
    // --include=*.ts --include=*.tsx` outside `*.test.*` names the definition here
    // and prose references only, and NO call. So the exposure this block pins is
    // reached by nothing in the shipped app — which is precisely why it is worth
    // pinning rather than deleting: the shape is the record of what the ledger
    // replaced, and the test is what makes the callerless state safe to keep.
    // A guard suppressing the bare arm whenever a bracketed one is present would
    // be a second, subtler version of the same guess-the-meaning regex the ledger
    // exists to retire — so the trade-off is named in `renumberImageMarkers`'s
    // comment and pinned here instead.
    //
    // ONE HALF OF THE TITLE BELOW IS NOW STALE, AND IT IS THE SAME HALF AS THE
    // SENTENCE JUST RETRACTED ABOVE: "live in the queue path". `bcab7321` moved
    // the queue off this function, so the harm is no longer LIVE ANYWHERE in
    // production — it is live in THIS assertion only, which is the whole point:
    // the exported function keeps the shape, and this is the record of it. The
    // "not fixed here" half is still true, and deliberately: no guard is written.
    test("the bare arm still deletes PROSE (D2's harm, live in the queue path — not fixed here)", () => {
      expect(
        renumberImageMarkers("[image-1] we used image-1 in the benchmark", 1),
      ).toBe("we used in the benchmark");
      // The same harm with NO bracketed marker in the draft at all, so it cannot
      // be read as a side effect of the bracketed arm.
      expect(renumberImageMarkers("we used image-1 in the benchmark", 1)).toBe(
        "we used in the benchmark",
      );
      // And the bracketed marker of the SAME number survives that deletion
      // untouched — the asymmetry is the arm's delimiters, not an oversight.
      expect(renumberImageMarkers("[image-1] we used image-1", 1)).toBe(
        "we used",
      );
      expect(renumberImageMarkers("a [image-1] b we used image-1", 1)).toBe(
        "a b we used",
      );
    });
  });

  describe("shiftImageMarkers", () => {
    // WHY THIS EXISTS: the numbers a draft's markers use are POSITIONAL — they
    // count the attachments of THIS message in list order (see `imageMarker`).
    // A send moves its attachments out of the composer, so anything staged
    // while the turn runs is numbered against the SHORTER list; when a failed
    // send puts the held attachments back IN FRONT, every list position below
    // the inserted block moves down by exactly the number restored, and the
    // draft's numbers have to move with it or each marker names its
    // predecessor's picture.
    test("moves EVERY marker up by `by` (the restore-prepends-N case)", () => {
      expect(shiftImageMarkers("look at [image-1]", 1)).toBe(
        "look at [image-2]",
      );
      expect(shiftImageMarkers("[image-1] and [image-2]", 3)).toBe(
        "[image-4] and [image-5]",
      );
    });

    test("is a NO-OP for `by === 0` (nothing was restored)", () => {
      expect(shiftImageMarkers("look at [image-1]", 0)).toBe(
        "look at [image-1]",
      );
    });

    test("matches ONLY the exact literal (prose `#3` is not a marker)", () => {
      // The same no-looser-pattern discipline as `renumberImageMarkers`: a bare
      // `#3`, a bracketed-but-not-ours `[foo #3]` and a marker missing its `]`
      // are all the user's own text and stay byte-identical.
      expect(shiftImageMarkers("issue #3 [foo #3] [image #3", 1)).toBe(
        "issue #3 [foo #3] [image #3",
      );
      expect(shiftImageMarkers("issue #3 and [image-3]", 1)).toBe(
        "issue #3 and [image-4]",
      );
    });

    test("shifts markers in ANY text order (the shift is keyed on the number)",
      () => {
        // A marker lands at the caret, so a draft can hold `#2` before `#1`;
        // shifting by number (not by scan position) keeps both correct.
        expect(shiftImageMarkers("[image-2] before [image-1]", 2)).toBe(
          "[image-4] before [image-3]",
        );
      });

    test("emits the CURRENT spelling `[image-N]`, whatever the draft held", () => {
      // The rewrite re-emits `imageMarker(n)`, so a marker written by an earlier
      // spelling comes back bracketed. That is a deliberate consequence of the
      // spelling change and not a regression: D3 keeps all three spellings
      // READABLE, and only what is WRITTEN is new.
      expect(shiftImageMarkers("image-1 and image-2", 1)).toBe(
        "[image-2] and [image-3]",
      );
      expect(shiftImageMarkers("look at [image #1]", 1)).toBe(
        "look at [image-2]",
      );
    });

    test("shifts DOWN for a negative `by`, and never invents a number below 1",
      () => {
        // The restore drops the overflow past the attachment cap, so the count
        // it actually restored can differ from the block that left the
        // composer — the shift uses that real count. A marker the shift would
        // drive to `#0` names nothing at all, so it is left alone rather than
        // rewritten into a number no attachment holds.
        expect(shiftImageMarkers("[image-4] and [image-3]", -2)).toBe(
          "[image-2] and [image-1]",
        );
        expect(shiftImageMarkers("[image-3] and [image-2]", -2)).toBe(
          "[image-1] and [image-2]",
        );
        // The guard, spelled out: `[image-2]` shifted by -2 would be `#0`, so it
        // is left BYTE-AS-FOUND (nothing rewrote it) while `[image-3]` moves.
        expect(shiftImageMarkers("[image-2] and [image-3]", -2)).toBe(
          "[image-2] and [image-1]",
        );
      });

    test("leaves a marker-less draft untouched (a shift never invents text)",
      () => {
        expect(shiftImageMarkers("no markers here", 4)).toBe("no markers here");
        expect(shiftImageMarkers("", 4)).toBe("");
      });
  });

  describe("draftIsMarkerOnly", () => {
    // The predicate is UNMODIFIED by the spelling change — it reads
    // `IMAGE_MARKER_RE`, so the bracketed arm landing in the pattern is all it
    // took. Its literals are the writer's markers, so they carry the new spelling.
    test("is true when the draft holds NOTHING but markers", () => {
      expect(draftIsMarkerOnly("[image-1]")).toBe(true);
      expect(draftIsMarkerOnly("[image-1] [image-2] [image-3]")).toBe(true);
      // The blanks `insertAtCaret` adds are not content either.
      expect(draftIsMarkerOnly("  [image-1]  ")).toBe(true);
    });

    test("is false the moment there is prose to send", () => {
      expect(draftIsMarkerOnly("explain [image-1]")).toBe(false);
      expect(draftIsMarkerOnly("[image-1] and [image-2]")).toBe(false);
      expect(draftIsMarkerOnly("[image-1]x")).toBe(false);
    });

    test("is false for the EMPTY draft (the caller's own case stays separate)", () => {
      // The predicate answers "is everything here a marker?", not "is there
      // nothing?". Keeping `""` out of it means a caller adds to an existing
      // emptiness check instead of silently redefining it.
      expect(draftIsMarkerOnly("")).toBe(false);
      expect(draftIsMarkerOnly("   ")).toBe(false);
    });

    test("is TRUE for the new `[image-N]` spelling, unmodified (D: must not change)", () => {
      // `draftIsMarkerOnly` was NOT touched for this spelling change — it reads
      // `IMAGE_MARKER_RE`, and the bracketed arm landing in the pattern is the
      // whole reason. Pinned because its answer gates the fail-closed capability
      // guards on every send path, and because "the pattern gained an arm" is the
      // kind of change that silently turns a marker-only draft into prose.
      expect(draftIsMarkerOnly("[image-1]")).toBe(true);
      expect(draftIsMarkerOnly("[image-1] [image-2]")).toBe(true);
      // Prose still makes it false.
      expect(draftIsMarkerOnly("[image-1] prose")).toBe(false);
      expect(draftIsMarkerOnly("explain [image-1]")).toBe(false);
      //
      // ⚠️ THE ONE SHAPE THAT IS TRUE AND MUST NOT BE, pinned because it is a LIVE
      // DEFECT and not a style note. `[image #1]` — v0.19.0's spelling, still
      // READABLE under D3 — is marker-only, so a draft of `[image #1]` on a
      // non-image-capable session hits `send()`'s fail-closed guard and is DROPPED
      // SILENTLY: no send, no queue entry, no error line. Such a draft can only
      // arrive by TYPING it or by a legacy send's restore, and the user gets no
      // feedback at all. A bare `image-1` is ALSO true here (the reader keeps the
      // bare arm for D3), so the same silent drop PRE-EXISTS this branch.
      //
      // It is pinned here rather than fixed here because the fix is a change to a
      // FAIL-CLOSED GUARD (`if (!hasImages && …draftIsMarkerOnly(rawText)) return;`
      // in `useChatPromptDispatch.ts`, with the same shape in `ChatComposer.tsx`
      // and `ScratchpadWorkspace.tsx`), and this task's file list does not include
      // any of them. Narrowing it means deciding what "marker-only" means for a
      // spelling that is read but never written — a guard change, not a literal
      // migration. See the task report.
      expect(draftIsMarkerOnly("[image #1]")).toBe(true);
      expect(draftIsMarkerOnly("image-1")).toBe(true);
    });

    test("is false for a bare `#3` in prose (the pattern is the bracketed literal)",
      () => {
        expect(draftIsMarkerOnly("#3")).toBe(false);
      });

    // THE GUARD'S INPUT, pinned at all three spellings, because the UX consequence
    // is a SEPARATE, UNFIXED defect (a typed marker-only draft on a session with no
    // image capability gets a dead Send button and no feedback). This test does NOT
    // argue that is acceptable — it pins the INPUT so the guard's teeth are visible
    // and cannot drift while that decision is open. Prose defeats it, which is why
    // a real send stays reachable with the marker in the draft.
    test("is TRUE for the legacy `[image #1]` and bare `image-1`, FALSE once prose rides along",
      () => {
        expect(draftIsMarkerOnly("[image #1]")).toBe(true);
        expect(draftIsMarkerOnly("image-1")).toBe(true);
        expect(draftIsMarkerOnly("see [image #1]")).toBe(false);
      });
  });

  describe("agentSupportsImages", () => {
    test("returns true for correct capability", () => {
      expect(agentSupportsImages({ promptCapabilities: { image: true } })).toBe(true);
    });
    test("returns false for incorrect capability", () => {
      expect(agentSupportsImages({ promptCapabilities: { image: false } })).toBe(false);
    });
    test("returns false for empty", () => {
      expect(agentSupportsImages({})).toBe(false);
      expect(agentSupportsImages(undefined)).toBe(false);
    });
  });
});
