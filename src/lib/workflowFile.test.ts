import { describe, expect, it } from "vitest";
import type { StageDto } from "./tauri";
import {
  WORKFLOW_FILE_FORMAT,
  WORKFLOW_FILE_VERSION,
  buildWorkflowDocument,
  parseWorkflowDocument,
  serializeWorkflowDocument,
  workflowFilename,
} from "./workflowFile";

const makeStage = (slug: string, over: Partial<StageDto> = {}): StageDto => ({
  spacePath: "/w/alpha",
  slug,
  label: slug[0]!.toUpperCase() + slug.slice(1),
  sortOrder: 0,
  onEnter: "none",
  onEnterSkill: null,
  nextSlugs: null,
  nextOutcomes: null,
  auto: false,
  promptPrefix: null,
  positionX: null,
  positionY: null,
  ...over,
});

describe("workflowFile — n8n-style .workflow.json serialization & validation", () => {
  it("round-trips stages, transitions, outcomes, positions, and settings", () => {
    const stages: StageDto[] = [
      makeStage("done", {
        sortOrder: 2,
        nextSlugs: [],
        nextOutcomes: [],
        positionX: 600,
        positionY: 100,
      }),
      makeStage("backlog", {
        sortOrder: 0,
        nextSlugs: null,
        positionX: 0,
        positionY: 100,
      }),
      makeStage("research", {
        sortOrder: 1,
        label: "Deep Research",
        onEnterSkill: "research",
        auto: true,
        promptPrefix: "Check existing code first.",
        nextSlugs: ["done"],
        nextOutcomes: ["complete"],
        positionX: 300,
        positionY: 100,
      }),
    ];

    const doc = buildWorkflowDocument({
      name: "Feature Delivery",
      description: "Standard feature pipeline",
      stages,
      strict: true,
      guards: { maxSteps: 6, ceilingUsd: 4.5 },
      exportedAt: "2026-12-02T21:00:00.000Z",
    });

    expect(doc.format).toBe(WORKFLOW_FILE_FORMAT);
    expect(doc.version).toBe(WORKFLOW_FILE_VERSION);
    // Ordered by sortOrder regardless of input order
    expect(doc.nodes.map((n) => n.id)).toEqual(["backlog", "research", "done"]);
    expect(doc.nodes[0]!.transitions).toBe("implicit");
    expect(doc.nodes[1]!.transitions).toBe("explicit");
    expect(doc.nodes[2]!.transitions).toBe("explicit");
    expect(doc.edges).toEqual([
      { from: "research", to: "done", outcome: "complete" },
    ]);

    const json = serializeWorkflowDocument(doc);
    const parsed = parseWorkflowDocument(json);
    expect(parsed).toEqual({ ok: true, document: doc });
  });

  it("accepts a hand-authored minimal workflow JSON", () => {
    const raw = JSON.stringify({
      name: "Quick Triage",
      nodes: [
        { id: "inbox", label: "Inbox" },
        { id: "ship", label: "Ship", skill: "implement", auto: true },
      ],
      edges: [{ from: "inbox", to: "ship" }],
    });
    const parsed = parseWorkflowDocument(raw);
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;
    expect(parsed.document.nodes[0]!.transitions).toBe("explicit");
    expect(parsed.document.nodes[1]!.transitions).toBe("implicit");
    expect(parsed.document.edges).toEqual([
      { from: "inbox", to: "ship", outcome: null },
    ]);
    expect(parsed.document.settings).toEqual({
      strict: false,
      autoMaxSteps: null,
      autoCeilingUsd: null,
    });
  });

  it("rejects malformed JSON, unsupported format/version, duplicate ids, and invalid edges", () => {
    expect(parseWorkflowDocument("{bad").ok).toBe(false);
    expect(
      parseWorkflowDocument(JSON.stringify({ format: "other", nodes: [{ id: "a", label: "A" }] })).ok,
    ).toBe(false);
    expect(
      parseWorkflowDocument(JSON.stringify({ version: 99, nodes: [{ id: "a", label: "A" }] })).ok,
    ).toBe(false);
    expect(parseWorkflowDocument(JSON.stringify({ nodes: [] })).ok).toBe(false);
    expect(
      parseWorkflowDocument(
        JSON.stringify({
          nodes: [
            { id: "dup", label: "One" },
            { id: "dup", label: "Two" },
          ],
        }),
      ).ok,
    ).toBe(false);
    expect(
      parseWorkflowDocument(
        JSON.stringify({
          nodes: [{ id: "a", label: "A" }],
          edges: [{ from: "a", to: "a" }],
        }),
      ).ok,
    ).toBe(false);
    expect(
      parseWorkflowDocument(
        JSON.stringify({
          nodes: [{ id: "a", label: "A" }],
          edges: [{ from: "a", to: "missing" }],
        }),
      ).ok,
    ).toBe(false);
  });

  it("formats clean .workflow.json filenames", () => {
    expect(workflowFilename("Feature Delivery!")).toBe("feature-delivery.workflow.json");
    expect(workflowFilename("   ")).toBe("workflow.workflow.json");
  });

  it("round-trips v2 actions and edge transition rules (auto, sessionMode, ports)", () => {
    const stages: StageDto[] = [
      makeStage("backlog", { sortOrder: 0 }),
      makeStage("research", { sortOrder: 1 }),
      makeStage("done", { sortOrder: 2 }),
      makeStage("archive", { sortOrder: 3 }),
    ];
    const doc = buildWorkflowDocument({
      name: "Ralph Loop",
      stages,
      strict: false,
      guards: { maxSteps: null, ceilingUsd: null },
      v2Actions: [
        {
          id: "act_then_1",
          spacePath: "/w/alpha",
          kind: "sequence",
          label: "Then",
          configJson: "{}",
          positionX: 500,
          positionY: 200,
        },
        {
          id: "act_pull_1",
          spacePath: "/w/alpha",
          kind: "pull_next",
          label: "Pull next",
          configJson: JSON.stringify({
            fromStageSlug: "backlog",
            toStageSlug: "research",
            maxTasks: 5,
          }),
          positionX: 700,
          positionY: 260,
        },
      ],
      v2Edges: [
        {
          id: "e1",
          spacePath: "/w/alpha",
          sourceKind: "stage",
          sourceId: "research",
          sourcePort: "out",
          targetKind: "stage",
          targetId: "done",
          auto: true,
          outcome: "success",
          sessionMode: "compact",
          sortOrder: 0,
        },
        {
          id: "e2",
          spacePath: "/w/alpha",
          sourceKind: "stage",
          sourceId: "done",
          sourcePort: "out",
          targetKind: "action",
          targetId: "act_then_1",
          auto: true,
          outcome: null,
          sessionMode: "new",
          sortOrder: 0,
        },
        {
          id: "e3",
          spacePath: "/w/alpha",
          sourceKind: "action",
          sourceId: "act_then_1",
          sourcePort: "1",
          targetKind: "stage",
          targetId: "archive",
          auto: true,
          outcome: null,
          sessionMode: "new",
          sortOrder: 0,
        },
        {
          id: "e4",
          spacePath: "/w/alpha",
          sourceKind: "action",
          sourceId: "act_then_1",
          sourcePort: "2",
          targetKind: "action",
          targetId: "act_pull_1",
          auto: true,
          outcome: null,
          sessionMode: "new",
          sortOrder: 1,
        },
      ],
    });

    expect(doc.version).toBe(2);
    expect(doc.actions).toHaveLength(2);
    expect(doc.edges).toHaveLength(4);
    expect(doc.edges[0]?.sessionMode).toBe("compact");

    const parsed = parseWorkflowDocument(serializeWorkflowDocument(doc));
    expect(parsed).toEqual({ ok: true, document: doc });
  });
});
