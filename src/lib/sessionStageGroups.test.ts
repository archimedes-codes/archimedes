import { describe, expect, it } from "vitest";
import type { TaskBadge } from "./tauri";
import { formatStageSlug, groupSessionsByStage } from "./sessionStageGroups";

const badge = (number: number, stageSlug: string | null): TaskBadge => ({
  number,
  stageSlug,
});

describe("formatStageSlug", () => {
  it("title-cases single and hyphen/underscore-separated slugs", () => {
    expect(formatStageSlug("research")).toBe("Research");
    expect(formatStageSlug("in-progress")).toBe("In Progress");
    expect(formatStageSlug("code_review")).toBe("Code Review");
  });
});

describe("groupSessionsByStage", () => {
  it("returns an empty list for empty sessions", () => {
    expect(groupSessionsByStage([], {})).toEqual([]);
  });

  it("returns a single unheaded group when no session has a stage", () => {
    const groups = groupSessionsByStage(["s1", "s2"], {
      s1: badge(1, null),
    });
    expect(groups).toEqual([
      { slug: null, label: null, sessionIds: ["s1", "s2"] },
    ]);
  });

  it("groups sessions in board column order (left-to-right) with General at the bottom", () => {
    const groups = groupSessionsByStage(
      ["s-gen-1", "s-imp-1", "s-res-1", "s-spec-1", "s-imp-2", "s-gen-2"],
      {
        "s-imp-1": badge(68, "implement"),
        "s-res-1": badge(68, "research"),
        "s-spec-1": badge(68, "specify"),
        "s-imp-2": badge(69, "implement"),
      },
      [
        { slug: "backlog", label: "Backlog" },
        { slug: "research", label: "Research" },
        { slug: "specify", label: "Specify" },
        { slug: "implement", label: "Implement" },
        { slug: "done", label: "Done" },
      ],
    );

    expect(groups).toEqual([
      { slug: "research", label: "Research", sessionIds: ["s-res-1"] },
      { slug: "specify", label: "Specify", sessionIds: ["s-spec-1"] },
      { slug: "implement", label: "Implement", sessionIds: ["s-imp-1", "s-imp-2"] },
      { slug: null, label: "General", sessionIds: ["s-gen-1", "s-gen-2"] },
    ]);
  });

  it("uses board stage labels even when the column was renamed", () => {
    const groups = groupSessionsByStage(
      ["s1"],
      { s1: badge(4, "research") },
      [{ slug: "research", label: "Discovery" }],
    );
    expect(groups).toEqual([
      { slug: "research", label: "Discovery", sessionIds: ["s1"] },
    ]);
  });

  it("falls back to default workflow order and formatted slugs before the board loads", () => {
    const groups = groupSessionsByStage(
      ["s-done", "s-custom", "s-imp", "s-res", "s-gen"],
      {
        "s-done": badge(1, "done"),
        "s-custom": badge(2, "qa-pass"),
        "s-imp": badge(3, "implement"),
        "s-res": badge(4, "research"),
      },
    );

    expect(groups).toEqual([
      { slug: "research", label: "Research", sessionIds: ["s-res"] },
      { slug: "implement", label: "Implement", sessionIds: ["s-imp"] },
      { slug: "done", label: "Done", sessionIds: ["s-done"] },
      { slug: "qa-pass", label: "Qa Pass", sessionIds: ["s-custom"] },
      { slug: null, label: "General", sessionIds: ["s-gen"] },
    ]);
  });

  it("omits General when every session belongs to a stage", () => {
    const groups = groupSessionsByStage(["s1", "s2"], {
      s1: badge(1, "implement"),
      s2: badge(2, "research"),
    });
    expect(groups.map((g) => g.slug)).toEqual(["research", "implement"]);
  });
});
