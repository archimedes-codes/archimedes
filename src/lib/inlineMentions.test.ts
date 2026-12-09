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

  it("chips a `image-N` marker as its own kind, never as a task", () => {
    // The marker is a machine-inserted reference to a staged attachment
    // (`imageMarker()` writes `image-N`), so it earns the same treatment a
    // `$skill` or `?file` earns: a chip of its own kind. It must NOT read as a
    // Task card — that was the original defect, when the marker was
    // `[image #N]` and its `#` matched the card grammar.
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
    for (const input of [
      "the gpt-image-1 model",
      "see hero-image-1.png",
      "reimage-2 was renamed",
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
