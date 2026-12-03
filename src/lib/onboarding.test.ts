import { describe, expect, it } from "vitest";
import {
  buildSkillsWalkthroughPrompt,
  buildSpaceIntroPrompt,
  DEFAULT_SKILLS_REPO_URL,
  DEFAULT_WORKFLOW_DOCUMENT,
  ONBOARDING_STEPS,
} from "./onboarding";
import { parseWorkflowDocument } from "./workflowFile";
import { splitMentionBlocks } from "./skills";

describe("onboarding data & built-in skills", () => {
  it("defines the five onboarding steps in order", () => {
    expect(ONBOARDING_STEPS.map((s) => s.id)).toEqual([
      "providers",
      "theme",
      "workflows",
      "skills",
      "space",
    ]);
  });

  it("ships a valid Default workflow document matching the archimedes space stages", () => {
    const parsed = parseWorkflowDocument(
      JSON.stringify(DEFAULT_WORKFLOW_DOCUMENT),
    );
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;

    expect(parsed.document.name).toBe("Default");
    expect(parsed.document.nodes.map((n) => [n.id, n.label, n.skill, n.auto])).toEqual([
      ["backlog", "Backlog", null, false],
      ["research", "Research", "research", true],
      ["approved", "Specify", "specify", true],
      ["doing", "Implement", "implement", true],
      ["done", "Done", null, true],
      ["archive", "Archive", null, false],
    ]);
    const research = parsed.document.nodes.find((n) => n.id === "research");
    expect(research?.promptPrefix).toBe("create a worktree $trees-and-branches");
    expect(parsed.document.edges.map((e) => `${e.from}->${e.to}`)).toEqual([
      "backlog->research",
      "research->approved",
      "approved->doing",
      "doing->done",
      "done->archive",
    ]);
  });

  it("formats the Step 4 skills walkthrough prompt so MessageBubble parses it as a Skill block", () => {
    const prompt = buildSkillsWalkthroughPrompt();
    const { text, blocks } = splitMentionBlocks(prompt);

    expect(text).toContain("$archimedes-skills-setup");
    expect(text).toContain("github.com/archimedes-codes/skills");
    expect(blocks).toHaveLength(1);
    expect(blocks[0]!.kind).toBe("skill");
    expect(blocks[0]!.name).toBe("archimedes-skills-setup");
    expect(blocks[0]!.body).toContain(DEFAULT_SKILLS_REPO_URL);
    expect(blocks[0]!.body).toContain("~/.agents");
  });

  it("formats the Step 5 space intro prompt so MessageBubble parses it as a Skill block", () => {
    const prompt = buildSpaceIntroPrompt("my-repo");
    const { text, blocks } = splitMentionBlocks(prompt);

    expect(text).toContain("my-repo");
    expect(text).toContain("$space-onboarding");
    expect(blocks).toHaveLength(1);
    expect(blocks[0]!.kind).toBe("skill");
    expect(blocks[0]!.name).toBe("space-onboarding");
    expect(blocks[0]!.body).toContain("AGENTS.md");
  });
});
