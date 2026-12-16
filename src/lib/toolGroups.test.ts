import { describe, it, expect } from "vitest";
import type { ToolCallUiStatus } from "../lib/sessionTypes";
import { makeMessage } from "../test/fixtures";
import { groupConsecutiveFileWrites } from "./toolGroups";

const tool = (
  id: string,
  title: string,
  at: number,
  status: ToolCallUiStatus = "completed",
) => makeMessage("tool-call", { id, title, status, at });

const text = (at: number) => makeMessage("agent-text", { text: "x", at });

const thought = (at: number, messageId = "th1") =>
  makeMessage("agent-thought", { messageId, text: "thinking", at });

describe("groupConsecutiveFileWrites", () => {
  it("a single write stays a single unit", () => {
    const units = groupConsecutiveFileWrites([tool("t1", "write", 1)]);
    expect(units).toHaveLength(1);
    expect(units[0].kind).toBe("single");
  });

  it("a write + edit run folds into one changes-group with 2 messages", () => {
    const units = groupConsecutiveFileWrites([
      tool("t1", "write", 1),
      tool("t2", "edit", 2),
    ]);
    expect(units).toHaveLength(1);
    expect(units[0].kind).toBe("changes-group");
    if (units[0].kind === "changes-group") {
      expect(units[0].messages).toHaveLength(2);
      expect(units[0].messages.map((m) => m.title)).toEqual([
        "write",
        "edit",
      ]);
    }
  });

  it("an agent-text between two writes breaks the run (three single units)", () => {
    const units = groupConsecutiveFileWrites([
      tool("t1", "write", 1),
      text(2),
      tool("t2", "write", 3),
    ]);
    expect(units).toHaveLength(3);
    for (const u of units) expect(u.kind).toBe("single");
  });

  it("a run of three writes folds into one changes-group with 3 messages", () => {
    const units = groupConsecutiveFileWrites([
      tool("t1", "write", 1),
      tool("t2", "write", 2),
      tool("t3", "write", 3),
    ]);
    expect(units).toHaveLength(1);
    expect(units[0].kind).toBe("changes-group");
    if (units[0].kind === "changes-group") {
      expect(units[0].messages).toHaveLength(3);
    }
  });

  it("write + edit + write + bash → one tool-group of 4 (a changes-tool does not split a run)", () => {
    const units = groupConsecutiveFileWrites([
      tool("t1", "write", 1),
      tool("t2", "edit", 2),
      tool("t3", "write", 3),
      tool("t4", "bash", 4),
    ]);
    expect(units).toHaveLength(1);
    expect(units[0].kind).toBe("tool-group");
    if (units[0].kind === "tool-group") {
      expect(
        units[0].messages.map((m) => (m.kind === "tool-call" ? m.title : `(${m.kind})`)),
      ).toEqual(["write", "edit", "write", "bash"]);
    }
  });

  it("consecutive non-file tools fold into one tool-group (bash + read)", () => {
    const units = groupConsecutiveFileWrites([
      tool("t1", "bash", 1),
      tool("t2", "read", 2),
    ]);
    expect(units).toHaveLength(1);
    expect(units[0].kind).toBe("tool-group");
    if (units[0].kind === "tool-group") {
      expect(
        units[0].messages.map((m) => (m.kind === "tool-call" ? m.title : `(${m.kind})`)),
      ).toEqual(["bash", "read"]);
    }
  });

  it("a single non-file tool stays a single unit", () => {
    const units = groupConsecutiveFileWrites([tool("t1", "bash", 1)]);
    expect(units).toHaveLength(1);
    expect(units[0].kind).toBe("single");
  });

  it("agent-text breaks a tool-group run", () => {
    const units = groupConsecutiveFileWrites([
      tool("t1", "bash", 1),
      tool("t2", "read", 2),
      text(3),
      tool("t3", "grep", 4),
      tool("t4", "bash", 5),
    ]);
    expect(units.map((u) => u.kind)).toEqual([
      "tool-group",
      "single",
      "tool-group",
    ]);
  });

  it("codemode joins a Working group — it has neither exemption subagent nor ask has", () => {
    // `subagent` is excluded because it owns a transcript view (`SubagentTranscript`
    // passes `flat`, the ONE place that opts out of collapsing) — collapsing it in
    // the main chat would hide the only place its tool calls are visible.
    // `ask` is excluded because it blocks on a human and renders
    // `AskQuestionCard`, so it must stay addressable.
    //
    // Codemode has NEITHER property: it is a plain tool call whose output is the
    // payload, and the transcript already gives it `isStreaming` while it runs.
    // Grouping it is what makes an MCP-heavy turn legible — a script that searches
    // a server, inspects a schema and calls several tools is ONE step, and the
    // point of reaching for it is that it collapses into a single `Working` row
    // instead of a wall of identical `mcp` rows.
    const units = groupConsecutiveFileWrites([
      tool("t1", "codemode", 1),
      tool("t2", "bash", 2),
      tool("t3", "grep", 3),
    ]);
    expect(units.map((u) => u.kind)).toEqual(["tool-group"]);
    if (units[0].kind === "tool-group") {
      expect(
        units[0].messages.map((m) =>
          m.kind === "tool-call" ? m.title : `(${m.kind})`,
        ),
      ).toEqual(["codemode", "bash", "grep"]);
    }
  });

  it("a lone codemode is still a single unit (the >=2 rule is unchanged)", () => {
    // Grouping must not make a ONE-call script collapse: the rule is ≥2 tool
    // calls per run, and a single codemode has nothing to fold with.
    const units = groupConsecutiveFileWrites([tool("t1", "codemode", 1)]);
    expect(units.map((u) => u.kind)).toEqual(["single"]);
  });

  it("subagent and ask STILL break a run — only codemode moved", () => {
    // The exemption the other two have is untouched: each still ends a run, so a
    // group never swallows the row that follows it. Two ordinary tools BEFORE the
    // exempt one, so the leading run clears the ≥2 threshold on its own — a single
    // `bash` before an exempt tool would leave nothing to fold and say nothing
    // about the break.
    const units = groupConsecutiveFileWrites([
      tool("t1", "bash", 1),
      tool("t2", "grep", 2),
      tool("t3", "subagent", 3),
      tool("t4", "ask", 4),
      tool("t5", "codemode", 5),
      tool("t6", "bash", 6),
      tool("t7", "grep", 7),
    ]);
    // `bash + grep` folds; `subagent` and `ask` each stay single AND end the run
    // after them; `codemode` now JOINS the trailing run with `bash` + `grep`.
    expect(units.map((u) => u.kind)).toEqual([
      "tool-group",
      "single",
      "single",
      "tool-group",
    ]);
    if (units[3].kind === "tool-group") {
      expect(
        units[3].messages.map((m) =>
          m.kind === "tool-call" ? m.title : `(${m.kind})`,
        ),
      ).toEqual(["codemode", "bash", "grep"]);
    }
  });

  it("subagent and ask stay single and break tool-group runs", () => {
    // Renamed and re-shaped when `codemode` left `UNGROUPED_TOOLS`. The ORIGINAL
    // fixture (`bash, read, subagent, codemode, ask, grep`) still passed after the
    // move, but only by accident: `ask` sits immediately after `codemode`, so it
    // ended the run whichever exemption `codemode` had. A test that passes for a
    // reason nobody intended is not testing the rule it names — so this one puts
    // `codemode` where its behaviour is actually observable, adjacent to ordinary
    // tools and with no exempt row behind it.
    const units = groupConsecutiveFileWrites([
      tool("t1", "bash", 1),
      tool("t2", "read", 2),
      tool("t3", "subagent", 3),
      tool("t4", "ask", 4),
      tool("t5", "grep", 5),
      tool("t6", "bash", 6),
    ]);
    expect(units.map((u) => u.kind)).toEqual([
      "tool-group",
      "single",
      "single",
      "tool-group",
    ]);
  });

  it("an interleaved agent-thought joins the same tool-group (a thought alone does not)", () => {
    const units = groupConsecutiveFileWrites([
      tool("t1", "bash", 1),
      thought(2),
      tool("t2", "read", 3),
      thought(4, "th2"),
      tool("t3", "grep", 5),
    ]);
    expect(units.map((u) => u.kind)).toEqual(["tool-group"]);
    if (units[0].kind === "tool-group") {
      expect(units[0].messages.map((m) => m.kind)).toEqual([
        "tool-call",
        "agent-thought",
        "tool-call",
        "agent-thought",
        "tool-call",
      ]);
    }
  });

  it("a write + thought run is not a changes-group (thoughts disqualify it)", () => {
    const units = groupConsecutiveFileWrites([
      tool("t1", "write", 1),
      thought(2),
      tool("t2", "write", 3),
    ]);
    expect(units.map((u) => u.kind)).toEqual(["tool-group"]);
  });

  it("read + grep + edit + write + bash + bash → one tool-group (no changes-group split)", () => {
    const units = groupConsecutiveFileWrites([
      tool("t1", "read", 1),
      tool("t2", "grep", 2),
      tool("t3", "edit", 3),
      tool("t4", "write", 4),
      tool("t5", "bash", 5),
      tool("t6", "bash", 6),
    ]);
    expect(units.map((u) => u.kind)).toEqual(["tool-group"]);
    if (units[0].kind === "tool-group") {
      expect(
        units[0].messages.map((m) => (m.kind === "tool-call" ? m.title : `(${m.kind})`)),
      ).toEqual(["read", "grep", "edit", "write", "bash", "bash"]);
    }
  });

  it("an empty array yields no units", () => {
    expect(groupConsecutiveFileWrites([])).toEqual([]);
  });
});

// THE STANDALONE-DIFF RULE. An external harness (agy) attaches a `diff` to
// every edit it makes, and the reducer emits it as a standalone `kind: "diff"`
// message ALONGSIDE the tool-call row. Those messages must NOT (a) render as
// their own always-expanded `DiffBlock` — the wall-of-patches complaint — nor
// (b) BREAK a tool run, which is what left an external harness's thoughts
// outside the collapsible `Working` card ("thinking doesn't collapse"). They
// are folded away entirely: the diff is one click away in the tool-call card's
// own body, and the turn's file list lives in the collapsible `FileSummaryCard`.
describe("groupConsecutiveFileWrites — standalone diff messages", () => {
  const diff = (path: string, at: number) =>
    makeMessage("diff", { path, patch: "@@ -1 +1 @@\n-old\n+new\n", at });

  it("a diff between two tool calls does NOT split the run into two groups", () => {
    // Without the skip this yields TWO tool-groups (the diff flushes the run)
    // plus one single diff — the exact fragmentation the complaint describes.
    const units = groupConsecutiveFileWrites([
      tool("t1", "read", 1),
      tool("t2", "edit", 2),
      diff("src/a.ts", 2),
      tool("t3", "read", 3),
      tool("t4", "edit", 4),
      diff("src/b.ts", 4),
    ]);
    expect(units).toHaveLength(1);
    expect(units[0].kind).toBe("tool-group");
    if (units[0].kind !== "tool-group") return;
    // All four tools, in order, with the diffs gone.
    expect(
      units[0].messages.map((m) => (m.kind === "tool-call" ? m.title : `(${m.kind})`)),
    ).toEqual(["read", "edit", "read", "edit"]);
  });

  it("an interleaved thought survives INSIDE the group the diff would have split", () => {
    // The thought-collapse complaint, pinned: a thought + tools + a diff-edited
    // tool + more tools is ONE group with the thought inside it.
    const units = groupConsecutiveFileWrites([
      thought(1, "th1"),
      tool("t1", "read", 2),
      tool("t2", "edit", 3),
      diff("src/a.ts", 3),
      tool("t3", "bash", 4),
    ]);
    expect(units).toHaveLength(1);
    expect(units[0].kind).toBe("tool-group");
    if (units[0].kind !== "tool-group") return;
    expect(
      units[0].messages.map((m) => (m.kind === "agent-thought" ? "thought" : m.title)),
    ).toEqual(["thought", "read", "edit", "bash"]);
  });

  it("a diff alone yields no units (it renders nothing, it is not a row)", () => {
    expect(groupConsecutiveFileWrites([diff("src/a.ts", 1)])).toEqual([]);
  });

  it("a real run-break (agent-text) still flushes the group around the diff", () => {
    // The skip must not swallow a genuine break: agent-text still ends the run.
    const units = groupConsecutiveFileWrites([
      tool("t1", "read", 1),
      diff("src/a.ts", 1),
      text(2),
      tool("t2", "read", 3),
    ]);
    expect(units.map((u) => u.kind)).toEqual(["single", "single", "single"]);
  });

  it("flat mode is unchanged: a diff still renders nothing, tools still yield singles", () => {
    const units = groupConsecutiveFileWrites(
      [tool("t1", "read", 1), diff("src/a.ts", 1), tool("t2", "edit", 2)],
      true,
    );
    expect(units.map((u) => (u.kind === "single" ? u.message.kind : u.kind))).toEqual([
      "tool-call",
      "tool-call",
    ]);
  });
});

describe("groupConsecutiveFileWrites — flat", () => {
  it("a write + edit run yields singles, not one changes-group", () => {
    const units = groupConsecutiveFileWrites(
      [tool("t1", "write", 1), tool("t2", "edit", 2)],
      true,
    );
    expect(units.map((u) => u.kind)).toEqual(["single", "single"]);
    // The kind sequence above already fails loudly if either unit is a group,
    // so these are plain non-narrowing reads (the third test below's idiom) —
    // not `if (u.kind === "single")` guards, whose bodies could only be skipped
    // when the assertion before them had already failed the test.
    expect(
      units.map((u) => (u.kind === "single" ? u.message.kind : "(group)")),
    ).toEqual(["tool-call", "tool-call"]);
  });

  it("a bash + read run yields singles, not one tool-group", () => {
    const units = groupConsecutiveFileWrites(
      [tool("t1", "bash", 1), tool("t2", "read", 2)],
      true,
    );
    expect(units.map((u) => u.kind)).toEqual(["single", "single"]);
    expect(
      units.map(
        (u) => (u.kind === "single" && u.message.kind === "tool-call"
          ? u.message.title
          : "(other)"),
      ),
    ).toEqual(["bash", "read"]);
  });

  it("an interleaved agent-thought survives as its own single, in source order", () => {
    // THIS is the assertion that catches a flat path emitting from `tools`
    // (the `run.filter` binding) instead of from `run`: `tools` drops every
    // interleaved thought, so a run emitted from it silently DELETES the
    // child's reasoning from the view. Two of the three units here are
    // thoughts, and none of the existing tests would notice their absence.
    const units = groupConsecutiveFileWrites(
      [
        tool("t1", "bash", 1),
        thought(2),
        tool("t2", "read", 3),
        thought(4, "th2"),
        tool("t3", "grep", 5),
      ],
      true,
    );
    expect(units.map((u) => u.kind)).toEqual([
      "single",
      "single",
      "single",
      "single",
      "single",
    ]);
    expect(
      units.map((u) => (u.kind === "single" ? u.message.kind : "(group)")),
    ).toEqual([
      "tool-call",
      "agent-thought",
      "tool-call",
      "agent-thought",
      "tool-call",
    ]);
  });

  it("the default is unchanged — a one-argument call still folds write + edit", () => {
    // The 13 tests above pin the default only INDIRECTLY; this one states it
    // directly, so the pin names itself against a future defaulted parameter.
    const units = groupConsecutiveFileWrites([
      tool("t1", "write", 1),
      tool("t2", "edit", 2),
    ]);
    expect(units).toHaveLength(1);
    expect(units[0].kind).toBe("changes-group");
  });
});
