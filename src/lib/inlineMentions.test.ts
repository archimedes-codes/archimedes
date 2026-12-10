import { describe, expect, it } from "vitest";
import { tokenizeInlineMentions } from "./inlineMentions";

describe("tokenizeInlineMentions", () => {
  it("tokenizes skills ($), agents (@), task mentions (#), commands (/), and files", () => {
    const input =
      "Use $add-idea-to-backlog with @explore and #t7 on src/App.tsx and README.md";
    const segments = tokenizeInlineMentions(input);

    expect(segments.map((s) => s.text).join("")).toBe(input);
    // `#t7` is a TASK chip (Task 4): the glyph's second owner, after the retired
    // MCP mention, is the Space's cards.
    expect(segments.filter((s) => s.kind !== "text")).toEqual([
      { kind: "skill", text: "$add-idea-to-backlog" },
      { kind: "agent", text: "@explore" },
      { kind: "task", text: "#t7" },
      { kind: "file", text: "src/App.tsx" },
      { kind: "file", text: "README.md" },
    ]);
  });

  it("chips BOTH spellings of a card number and keeps an email out of it", () => {
    // `#12` and `#t12` are the two tokens the picker offers for card 12, so both
    // chip — an unchipped bare number beside a chipped `t`-prefixed one would be
    // two renderings of one token. `foo@bar.com` stays TEXT (the `@` there is not
    // at a word start), and `#github` — a word, which no card number can be —
    // chips too, because the chip is the tokenizer's answer to "this is a `#`
    // token", not "this resolved to a card".
    const input = "Email foo@bar.com about #12 and #t12 and #github";
    const segments = tokenizeInlineMentions(input);
    expect(segments.map((s) => s.text).join("")).toBe(input);
    expect(segments.filter((s) => s.kind === "task")).toEqual([
      { kind: "task", text: "#12" },
      { kind: "task", text: "#t12" },
      { kind: "task", text: "#github" },
    ]);
    expect(segments.some((s) => s.kind === "agent")).toBe(false);
  });

  it("chips a `[image-N]` marker as its own kind, brackets and all", () => {
    // The CURRENT spelling (`imageMarker()` writes `[image-N]`). The brackets are
    // a READER's delimiter, not syntax: there is no `$`/`@`/`#` inside, so the
    // marker cannot become a picker trigger or a card token, and the chip keeps
    // the literal exactly as written (this file's `join("") === text` contract).
    const input = "look at [image-3] and #t12";
    const segments = tokenizeInlineMentions(input);
    expect(segments.map((s) => s.text).join("")).toBe(input);
    expect(segments).toEqual([
      { kind: "text", text: "look at " },
      { kind: "image", text: "[image-3]" },
      { kind: "text", text: " and " },
      { kind: "task", text: "#t12" },
    ]);
  });

  it("chips BOTH markers of `[image-1] and [image-2]`", () => {
    // Two markers in one sentence, each whole: `[image-1]` is ONE word (no space
    // inside), so the whitespace walk delivers it whole and `classifyWord` sees it
    // — the property the bare spelling has and `[image #N]` lacked.
    const input = "[image-1] and [image-2]";
    const segments = tokenizeInlineMentions(input);
    expect(segments.map((s) => s.text).join("")).toBe(input);
    expect(segments.filter((s) => s.kind === "image")).toEqual([
      { kind: "image", text: "[image-1]" },
      { kind: "image", text: "[image-2]" },
    ]);
  });

  it("SENSE-FINAL `[image-1].` chips the marker and leaves the `.` as TEXT segments", () => {
    // THE ASSERTION FORM THAT MATTERS. `TRAILING_PUNCT_RE` is
    // `/[.,;:!?)}\]]+$/` and it strips trailing punctuation BEFORE
    // classification, so a sentence-final marker arrives at the punct strip as
    // `[image-1].` — and `]` is in that class. The bracketed arm therefore
    // captures the punct RUN and sits BEFORE the strip, handing the tail back as
    // text. The obvious `/^\[image-\d+\]$/` variant is anchored at `$`, so
    // `[image-1].` matches NEITHER it nor the bare arm and does not chip at all.
    //
    // Asserted as SEGMENTS, not as prose: a comment saying "leaves the `.` as
    // text" is what let the `tail: ""` variant through review.
    const input = "see [image-1].";
    const segments = tokenizeInlineMentions(input);
    expect(segments.filter((s) => s.kind === "image")).toEqual([
      { kind: "image", text: "[image-1]" },
    ]);
    expect(segments.map((s) => s.text).join("")).toBe(input);
    // The tail is its own TEXT segment, and it is the punctuation and nothing else.
    expect(segments.filter((s) => s.kind === "text")).toEqual([
      { kind: "text", text: "see " },
      { kind: "text", text: "." },
    ]);
  });

  it("chips a `[image-N]` marker beside a real card mention, and not as a task", () => {
    // The bracketed arm's independence from the `#` grammar: no `#` inside, so
    // nothing for the mask sentinels to protect and no card token for it to form.
    const input = "[image-1] look at #t12";
    const segments = tokenizeInlineMentions(input);
    expect(segments.map((s) => s.text).join("")).toBe(input);
    expect(segments.filter((s) => s.kind === "image")).toEqual([
      { kind: "image", text: "[image-1]" },
    ]);
    expect(segments.filter((s) => s.kind === "task")).toEqual([
      { kind: "task", text: "#t12" },
    ]);
  });

  it("chips a `image-N` marker (the v0.19.1 spelling) as its own kind, never as a task", () => {
    // D3: all three spellings stay READABLE forever, so the bare `image-N` v0.19.1
    // wrote still chips. Only what is WRITTEN changed.
    const input = "look at image-3 and #t12";
    const segments = tokenizeInlineMentions(input);
    // Byte-for-byte, as always.
    expect(segments.map((s) => s.text).join("")).toBe(input);
    expect(segments).toEqual([
      { kind: "text", text: "look at " },
      { kind: "image", text: "image-3" },
      { kind: "text", text: " and " },
      { kind: "task", text: "#t12" },
    ]);
    // The card mention beside it still chips, and no `image` chip swallows it.
    expect(segments.filter((s) => s.kind === "task")).toEqual([
      { kind: "task", text: "#t12" },
    ]);
  });

  it("STILL chips the retired `[image #N]` spelling, for anything already sent", () => {
    // v0.19.0 shipped with `[image #N]`, so drafts, queued prompts and sent
    // messages in the wild carry it. Both spellings render as the SAME chip kind;
    // only the WRITER changed (`imageMarker()` emits `image-N`).
    const input = "look at [image #3] and #t12";
    const segments = tokenizeInlineMentions(input);
    expect(segments.map((s) => s.text).join("")).toBe(input);
    // The chip keeps the literal it was given, brackets and all: the file's
    // byte-for-byte contract (`join("") === text`) is the stronger claim, and
    // an old marker rendering with its brackets is the honest reading of text
    // that really does contain them. NEW markers never carry brackets.
    expect(segments.filter((s) => s.kind === "image")).toEqual([
      { kind: "image", text: "[image #3]" },
    ]);
    // And its `#3` is NOT a task, which is the bug the mask exists to prevent.
    expect(segments.filter((s) => s.kind === "task")).toEqual([
      { kind: "task", text: "#t12" },
    ]);
  });

  it("does NOT chip `image-N` inside a word or a filename", () => {
    // The bare spelling has no delimiters, so the BOUNDARIES are what keep it
    // from firing on ordinary prose and filenames. Measured: `gpt-image-1` and
    // `hero-image-1.png` are one word each, and a word is classified whole.
    // `[see this]` is in the list too: a bracketed word is only a marker when its
    // whole text is `[image-<digits>]`, so an arbitrary bracketed phrase never
    // chips — and the arm is anchored on BOTH ends, so it cannot shadow a
    // `[`-leading path either.
    for (const input of [
      "the gpt-image-1 model",
      "see hero-image-1.png",
      "reimage-2 was renamed",
      "[see this]",
    ]) {
      const segments = tokenizeInlineMentions(input);
      expect(segments.map((s) => s.text).join("")).toBe(input);
      expect(segments.some((s) => s.kind === "image")).toBe(false);
    }
  });

  it("handles active ? file queries, absolute/home/relative paths, and strips trailing punctuation", () => {
    const input = "Check ?src/App, /etc/hosts, ~/notes.md, and ./Cargo.toml.";
    const segments = tokenizeInlineMentions(input);

    expect(segments.map((s) => s.text).join("")).toBe(input);
    expect(segments.filter((s) => s.kind !== "text")).toEqual([
      { kind: "file", text: "?src/App" },
      { kind: "file", text: "/etc/hosts" },
      { kind: "file", text: "~/notes.md" },
      { kind: "file", text: "./Cargo.toml" },
    ]);
  });

  it("does not false-positive on emails, prices, URLs, or English slash pairs", () => {
    // `issue #42` is deliberately NOT in this sentence any more: `#42` IS a valid
    // `#` token now (Task 4 chips it), so the false-positive claim no longer
    // covers it — the `#` chip test above pins what `#42` does instead, and
    // `ChatStream.test.tsx`'s `[image #N]` mask is what keeps a MARKER out of the
    // expansion.
    const input =
      "Email foo@bar.com about $100 at https://example.com/a/b.ts if missing/malformed or true/false";
    const segments = tokenizeInlineMentions(input);

    expect(segments).toEqual([{ kind: "text", text: input }]);
  });

  it("recognizes leading /commands without catching paths", () => {
    const segments = tokenizeInlineMentions("/compact now");
    expect(segments).toEqual([
      { kind: "command", text: "/compact" },
      { kind: "text", text: " now" },
    ]);
  });

  it("preserves newlines and whitespace verbatim", () => {
    const input = "$research\n  @explore\n";
    const segments = tokenizeInlineMentions(input);
    expect(segments.map((s) => s.text).join("")).toBe(input);
    expect(segments).toEqual([
      { kind: "skill", text: "$research" },
      { kind: "text", text: "\n  " },
      { kind: "agent", text: "@explore" },
      { kind: "text", text: "\n" },
    ]);
  });
});
