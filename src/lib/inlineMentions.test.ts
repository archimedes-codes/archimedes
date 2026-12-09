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

  it("does NOT chip the `#N` inside an `[image #N]` attachment marker", () => {
    // The marker is MACHINE-INSERTED text (`imageMarker()` in
    // `lib/chatAttachments.ts`), never a token the user typed, and the square
    // brackets delimit it. Two consequences, both pinned here:
    //
    //  - a COMPLETE marker chips nothing — the `#1` inside it is a picture's
    //    ordinal, not a card number. This is the chip-pass half of the mask
    //    `expandDraftMentions` already applies at EXPANSION time; without it the
    //    two passes disagreed, and a draft that sent correctly still RENDERED a
    //    task chip over its own image marker (the composer overlay and every
    //    sent bubble both read this tokenizer).
    //  - an UNCLOSED marker (`[image #3` with the caret inside it) is a REAL
    //    `#` token: `chatAttachments.ts`'s own doc names that shape and expects
    //    `{prefix: "#", remainder: "3"}`, so the picker must still open. Only a
    //    CLOSED span is inert.
    const complete = "look at [image #3] and #t12 now";
    const segments = tokenizeInlineMentions(complete);
    expect(segments.map((s) => s.text).join("")).toBe(complete);
    // The card mention beside it STILL chips…
    expect(segments.filter((s) => s.kind === "task")).toEqual([
      { kind: "task", text: "#t12" },
    ]);
    // …and no SEGMENT is a chip over any part of the marker. The restored TEXT
    // still contains `#3` — it is the user's own words and must survive
    // byte-for-byte — so the assertion is about the kind, not the characters.
    expect(segments.filter((s) => s.kind !== "text")).toEqual([
      { kind: "task", text: "#t12" },
    ]);
    for (const s of segments) {
      if (s.kind !== "text") expect(s.text).not.toContain("#3");
    }

    const unclosed = "look at [image #3";
    expect(
      tokenizeInlineMentions(unclosed).filter((s) => s.kind === "task"),
    ).toEqual([{ kind: "task", text: "#3" }]);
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
