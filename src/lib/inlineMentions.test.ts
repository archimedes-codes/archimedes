import { describe, expect, it } from "vitest";
import { tokenizeInlineMentions } from "./inlineMentions";

describe("tokenizeInlineMentions", () => {
  it("tokenizes skills ($), agents (@), plain # text, commands (/), and files", () => {
    const input =
      "Use $add-idea-to-backlog with @explore and #github on src/App.tsx and README.md";
    const segments = tokenizeInlineMentions(input);

    expect(segments.map((s) => s.text).join("")).toBe(input);
    // `#github` is now PLAIN TEXT: the `#` MCP mention is retired (the glyph
    // belongs to Task cards, which re-points it in a later task), so the
    // tokenizer no longer carves it out as a chip.
    expect(segments.filter((s) => s.kind !== "text")).toEqual([
      { kind: "skill", text: "$add-idea-to-backlog" },
      { kind: "agent", text: "@explore" },
      { kind: "file", text: "src/App.tsx" },
      { kind: "file", text: "README.md" },
    ]);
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

  it("does not false-positive on emails, prices, issue numbers, URLs, or English slash pairs", () => {
    const input =
      "Email foo@bar.com about $100 for issue #42 at https://example.com/a/b.ts if missing/malformed or true/false";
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
