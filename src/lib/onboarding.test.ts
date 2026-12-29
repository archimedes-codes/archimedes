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
  it("defines the seven onboarding steps in order", () => {
    expect(ONBOARDING_STEPS.map((s) => s.id)).toEqual([
      "providers",
      "model",
      "workspace",
      "workflows",
      "skills",
      "theme",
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

  it("points the canonical starter-kit constant at the workflows repository", () => {
    expect(DEFAULT_SKILLS_REPO_URL).toBe(
      "https://github.com/archimedes-codes/workflows.git",
    );
  });

  it("formats the starter kit walkthrough prompt so MessageBubble parses it as a Skill block", () => {
    const prompt = buildSkillsWalkthroughPrompt();
    const { text, blocks } = splitMentionBlocks(prompt);

    expect(text).toContain("$archimedes-skills-setup");
    expect(text).toContain("github.com/archimedes-codes/workflows");
    expect(text).not.toContain("archimedes-codes/skills");
    expect(blocks).toHaveLength(1);
    expect(blocks[0]!.kind).toBe("skill");
    expect(blocks[0]!.name).toBe("archimedes-skills-setup");
    expect(blocks[0]!.body).toContain(DEFAULT_SKILLS_REPO_URL);
    expect(blocks[0]!.body).toContain("~/.agents");
  });

  it("instructs regular-file copying of workflows into ~/.agents/workflows with user consent", () => {
    const { blocks } = splitMentionBlocks(buildSkillsWalkthroughPrompt());
    const body = blocks[0]!.body;

    // Workflow documents are part of the kit and are copied as regular files.
    expect(body).toContain("workflows/");
    expect(body).toContain("workflow.json");
    expect(body).toContain("~/.agents/workflows/");
    // Regular-file copying is explicitly instructed (not symlinks).
    expect(body).toMatch(/copying regular files only/i);
    // The user is asked before overwriting same-named files.
    expect(body).toMatch(/ask/i);
    expect(body).toMatch(/overwrite/i);
    // The old "following the repo's own install script" clause is removed.
    expect(body).not.toContain("install script");
    expect(body).not.toContain("following the repo");
    // The upstream installer is explicitly prohibited, not instructed.
    expect(body).toMatch(/never execute.*install\.sh/i);
    // Symlink creation is explicitly prohibited, not instructed.
    expect(body).toMatch(/never create symlinks/i);
  });

  it("points workflow management to the Git remotes in Settings Skills or Agents", () => {
    const { blocks } = splitMentionBlocks(buildSkillsWalkthroughPrompt());
    const body = blocks[0]!.body;

    expect(body).toContain("Settings → Skills");
    expect(body).toContain("Settings → Agents");
    expect(body).toContain("Git remotes");
    expect(body).not.toContain("Settings → Workflows");
  });

  it("formats the first space intro prompt so MessageBubble parses it as a Skill block", () => {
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
