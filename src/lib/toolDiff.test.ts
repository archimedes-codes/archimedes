import { describe, expect, it } from "vitest";
import { parseDiffLines, resolveToolDiff, shikiLangForPath } from "./toolDiff";

describe("parseDiffLines", () => {
  it("strips file headers before the first hunk and tracks old/new line numbers", () => {
    const patch = [
      "--- a/src/app.ts",
      "+++ b/src/app.ts",
      "@@ -10,3 +10,4 @@ function demo()",
      " const a = 1;",
      "-const b = 2;",
      "+const b = 3;",
      "+const c = 4;",
      " export { a, b };",
    ].join("\n");

    const rows = parseDiffLines(patch);
    expect(rows).toEqual([
      { kind: "hunk", raw: "@@ -10,3 +10,4 @@ function demo()", sigil: "", content: "@@ -10,3 +10,4 @@ function demo()" },
      { kind: "ctx", raw: " const a = 1;", sigil: " ", content: "const a = 1;", oldLine: 10, newLine: 10 },
      { kind: "del", raw: "-const b = 2;", sigil: "-", content: "const b = 2;", oldLine: 11 },
      { kind: "add", raw: "+const b = 3;", sigil: "+", content: "const b = 3;", newLine: 11 },
      { kind: "add", raw: "+const c = 4;", sigil: "+", content: "const c = 4;", newLine: 12 },
      { kind: "ctx", raw: " export { a, b };", sigil: " ", content: "export { a, b };", oldLine: 12, newLine: 13 },
    ]);
  });

  it("handles raw +/- patch fragments with no hunk header", () => {
    const rows = parseDiffLines("+added line\n-removed line");
    expect(rows).toEqual([
      { kind: "add", raw: "+added line", sigil: "+", content: "added line" },
      { kind: "del", raw: "-removed line", sigil: "-", content: "removed line" },
    ]);
  });
});

describe("shikiLangForPath", () => {
  it("maps common extensions and special basenames to Shiki language ids", () => {
    expect(shikiLangForPath("src/components/DiffBlock.tsx")).toBe("tsx");
    expect(shikiLangForPath("src-tauri/src/main.rs")).toBe("rust");
    expect(shikiLangForPath("Dockerfile")).toBe("dockerfile");
    expect(shikiLangForPath("Makefile")).toBe("makefile");
    expect(shikiLangForPath("README.unknownext")).toBe("plaintext");
  });
});

describe("resolveToolDiff", () => {
  it("returns an explicit diff prop verbatim", () => {
    const explicit = { path: "/a.ts", patch: "+hello" };
    expect(resolveToolDiff("edit", explicit, undefined, undefined, "completed")).toBe(explicit);
  });

  it("returns undefined for failed edit or write calls so errors stay visible", () => {
    expect(
      resolveToolDiff(
        "write",
        undefined,
        { path: "a.ts", content: "const x = 1;" },
        { details: { error: "permission denied" } },
        "failed",
      ),
    ).toBeUndefined();
    expect(
      resolveToolDiff(
        "edit",
        undefined,
        { path: "a.ts", edits: [{ oldText: "a", newText: "b" }] },
        { details: { error: "match not found" } },
        "failed",
      ),
    ).toBeUndefined();
  });

  it("prefers rawOutput.details.diff for completed edit calls", () => {
    const diff = resolveToolDiff(
      "edit",
      undefined,
      { path: "src/foo.ts", edits: [{ oldText: "old", newText: "new" }] },
      {
        content: [{ type: "text", text: "Edited src/foo.ts" }],
        details: {
          path: "src/foo.ts",
          occurrences: 1,
          diff: "--- a/src/foo.ts\n+++ b/src/foo.ts\n@@ -4,1 +4,1 @@\n-old\n+new\n",
        },
      },
      "completed",
    );
    expect(diff).toEqual({
      path: "src/foo.ts",
      patch: "--- a/src/foo.ts\n+++ b/src/foo.ts\n@@ -4,1 +4,1 @@\n-old\n+new\n",
    });
  });

  it("synthesizes a unified patch from rawInput.edits when details.diff is absent", () => {
    const diff = resolveToolDiff(
      "edit",
      undefined,
      {
        path: "src/foo.ts",
        edits: [
          { oldText: "const a = 1;", newText: "const a = 2;" },
          { oldText: "const b = 1;", newText: "const b = 3;" },
        ],
      },
      { content: [{ type: "text", text: "Edited" }] },
      "completed",
    );
    expect(diff?.path).toBe("src/foo.ts");
    expect(diff?.patch).toContain("-const a = 1;");
    expect(diff?.patch).toContain("+const a = 2;");
    expect(diff?.patch).toContain("-const b = 1;");
    expect(diff?.patch).toContain("+const b = 3;");
  });

  it("synthesizes an all-additions patch for write calls from rawInput.content instead of showing byte counts", () => {
    const diff = resolveToolDiff(
      "write",
      undefined,
      { path: "notes/hello.ts", content: "export const hi = 1;\nexport const bye = 2;\n" },
      {
        content: [{ type: "text", text: "Wrote 44 bytes to notes/hello.ts" }],
        details: { path: "notes/hello.ts", bytes: 44 },
      },
      "completed",
    );
    expect(diff?.path).toBe("notes/hello.ts");
    expect(diff?.patch).toContain("--- /dev/null");
    expect(diff?.patch).toContain("+export const hi = 1;");
    expect(diff?.patch).toContain("+export const bye = 2;");
  });

  it("returns undefined for write calls without content", () => {
    expect(
      resolveToolDiff(
        "write",
        undefined,
        { path: "notes/hello.ts" },
        { content: [{ type: "text", text: "created" }] },
        "completed",
      ),
    ).toBeUndefined();
  });
});
