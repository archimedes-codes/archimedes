import { describe, expect, it } from "vitest";
import {
  formatStreamingBytes,
  streamingEditStat,
  streamingPreviewText,
  streamingProgressLabel,
} from "./streamingToolProgress";

describe("streamingToolProgress", () => {
  it("formats byte sizes cleanly", () => {
    expect(formatStreamingBytes(512)).toBe("512 B");
    expect(formatStreamingBytes(1536)).toBe("1.5 KB");
    expect(formatStreamingBytes(1_572_864)).toBe("1.5 MB");
  });

  it("shows live line counts for write, write_artifact, codemode, and multiline bash", () => {
    expect(
      streamingProgressLabel("write", { path: "src/a.ts", content: "a\nb\nc" }, {
        bytes: 40,
        lines: 3,
      }),
    ).toBe("3 lines");
    expect(
      streamingProgressLabel("write", { path: "src/a.ts", content: "one" }, {
        bytes: 28,
        lines: 1,
      }),
    ).toBe("1 line");
    expect(
      streamingProgressLabel("write_artifact", { key: "spec", content: "a\nb" }, {
        bytes: 32,
        lines: 2,
      }),
    ).toBe("2 lines");
    expect(
      streamingProgressLabel("codemode", { code: "const x = 1;\nreturn x;" }, {
        bytes: 42,
        lines: 2,
      }),
    ).toBe("2 lines");
    // Single-line bash streams inline; multiline bash adds a line count.
    expect(
      streamingProgressLabel("bash", { command: "cargo test" }, {
        bytes: 24,
        lines: 1,
      }),
    ).toBeUndefined();
    expect(
      streamingProgressLabel("bash", { command: "cat <<EOF\na\nb\nEOF" }, {
        bytes: 40,
        lines: 4,
      }),
    ).toBe("4 lines");
  });

  it("omits duplicate badge for edit and uses streamingEditStat for live +A -R", () => {
    const args = { bytes: 80, addedLines: 5, removedLines: 2 };
    expect(streamingProgressLabel("edit", { path: "a.rs" }, args)).toBeUndefined();
    expect(streamingEditStat("edit", { path: "a.rs" }, args)).toEqual({
      added: 5,
      removed: 2,
    });
    expect(
      streamingEditStat("edit", { path: "a.rs", old_text: "a\nb", new_text: "x" }),
    ).toEqual({ added: 1, removed: 2 });
    expect(streamingEditStat("write", { path: "a.rs" }, args)).toBeUndefined();
  });

  it("shows a byte fallback for unknown tools once large enough", () => {
    expect(
      streamingProgressLabel("custom_mcp_tool", {}, { bytes: 120 }),
    ).toBeUndefined();
    expect(
      streamingProgressLabel("custom_mcp_tool", {}, { bytes: 1536 }),
    ).toBe("1.5 KB");
    expect(
      streamingProgressLabel("write", { path: "a.ts" }, undefined),
    ).toBeUndefined();
  });

  it("extracts expanded streaming preview text for write_artifact and raw content", () => {
    expect(
      streamingPreviewText(
        "write_artifact",
        { key: "plan", content: "# Plan\n- step 1" },
        { bytes: 42, lines: 2 },
      ),
    ).toEqual({ text: "# Plan\n- step 1" });
    expect(
      streamingPreviewText(
        "write_artifact",
        { key: "plan", content: "# Plan" },
        undefined,
      ),
    ).toBeUndefined();
  });
});
