import {
  WORKFLOW_FILE_FORMAT,
  WORKFLOW_FILE_VERSION,
  type WorkflowDocument,
} from "./workflowFile";

export const DEFAULT_SKILLS_REPO_URL =
  "https://github.com/archimedes-codes/workflows.git";

export type OnboardingStepId =
  | "providers"
  | "model"
  | "workspace"
  | "theme"
  | "workflows"
  | "skills"
  | "space";

export interface OnboardingStepMeta {
  id: OnboardingStepId;
  shortLabel: string;
  title: string;
}

export const ONBOARDING_STEPS: readonly OnboardingStepMeta[] = [
  { id: "providers", shortLabel: "AI provider", title: "Connect your AI provider" },
  { id: "model", shortLabel: "Model", title: "Choose your model" },
  { id: "workspace", shortLabel: "Workspace", title: "Find your way around" },
  { id: "workflows", shortLabel: "Workflows", title: "How Tasks and Workflows fit together" },
  { id: "skills", shortLabel: "Starter kit", title: "Get the default skills, agents & workflows" },
  { id: "theme", shortLabel: "Appearance", title: "Pick your theme" },
  { id: "space", shortLabel: "First Space", title: "Open your first Space" },
] as const;

/**
 * The default board workflow (matching the `default` workflow configured in the
 * Archimedes space):
 * Backlog → Research (auto, $research, worktree prefix) → Specify (auto, $specify)
 * → Implement (auto, $implement) → Done (auto) → Archive.
 */
export const DEFAULT_WORKFLOW_DOCUMENT: WorkflowDocument = {
  format: WORKFLOW_FILE_FORMAT,
  version: WORKFLOW_FILE_VERSION,
  name: "Default",
  description:
    "Structured development pipeline: research in a worktree, specify a plan, implement, and ship — auto-advancing between stages.",
  settings: {
    strict: false,
    autoMaxSteps: null,
    autoCeilingUsd: null,
  },
  nodes: [
    {
      id: "backlog",
      label: "Backlog",
      skill: null,
      auto: false,
      promptPrefix: null,
      position: null,
      transitions: "explicit",
    },
    {
      id: "research",
      label: "Research",
      skill: "research",
      auto: true,
      promptPrefix: "create a worktree $trees-and-branches",
      position: null,
      transitions: "explicit",
    },
    {
      id: "approved",
      label: "Specify",
      skill: "specify",
      auto: true,
      promptPrefix: null,
      position: null,
      transitions: "explicit",
    },
    {
      id: "doing",
      label: "Implement",
      skill: "implement",
      auto: true,
      promptPrefix: null,
      position: null,
      transitions: "explicit",
    },
    {
      id: "done",
      label: "Done",
      skill: null,
      auto: true,
      promptPrefix: null,
      position: null,
      transitions: "explicit",
    },
    {
      id: "archive",
      label: "Archive",
      skill: null,
      auto: false,
      promptPrefix: null,
      position: null,
      transitions: "implicit",
    },
  ],
  edges: [
    { from: "backlog", to: "research", outcome: null },
    { from: "research", to: "approved", outcome: null },
    { from: "approved", to: "doing", outcome: null },
    { from: "doing", to: "done", outcome: null },
    { from: "done", to: "archive", outcome: null },
  ],
};

/**
 * Format an inline built-in skill block matching `expandSkillMentions`'s exact
 * `<skill>` grammar so `MessageBubble` collapses it into a native `Skill` card
 * while the model receives the complete instructions.
 */
function formatBuiltinSkillMessage(
  userLine: string,
  skillName: string,
  skillBody: string,
): string {
  return (
    `${userLine}\n\n` +
    `<skill name="${skillName}" location="archimedes://built-in/${skillName}/SKILL.md">\n` +
    `References are relative to archimedes://built-in/${skillName}.\n\n` +
    `${skillBody.trim()}\n` +
    `</skill>`
  );
}

const SKILLS_WALKTHROUGH_SKILL_BODY = `# Archimedes Starter Skills, Agents & Workflows Setup

You are guiding a user through onboarding into **Archimedes Desktop**.

## Goal
Fetch the official default kit of skills, subagents, and workflow documents from **${DEFAULT_SKILLS_REPO_URL}**, install them into the user's \`~/.agents\` directory (where Archimedes discovers user-level \`skills/\`, \`agents/\`, and \`workflows/\`), and walk the user through what each one does.

## Steps
1. **Check what is already installed** in the current directory (\`~/.agents\`, specifically \`~/.agents/skills/\`, \`~/.agents/agents/\`, and \`~/.agents/workflows/\`) so you know whether this is a fresh install or an update.
2. **Fetch \`${DEFAULT_SKILLS_REPO_URL}\`**:
   - Clone or download the repository into a temporary directory (for example \`git clone --depth 1 ${DEFAULT_SKILLS_REPO_URL} /tmp/archimedes-skills-kit\`, or fetch via GitHub if \`git\` is unavailable), inspect its README and directory layout (\`skills/\`, \`agents/\`, and \`workflows/\`), and see the exact install layout it prescribes.
   - If files with the same names already exist in \`~/.agents/\`, briefly tell the user what exists and ask (using \`ask\`) whether to overwrite/update them, keep existing ones, or install only missing ones.
   - Install the kit cleanly by **copying regular files only**: copy the kit's \`skills/\` and \`agents/\` folders into \`~/.agents/\`, and for each workflow copy its \`workflows/<slug>/workflow.json\` into \`~/.agents/workflows/<slug>/workflow.json\` (creating the \`~/.agents/workflows/<slug>/\` directory as needed). **Never create symlinks** and **never execute the upstream \`scripts/install.sh\`** or any other upstream script. If a same-named user file or directory already exists (including a workflow \`<slug>\` directory), ask the user before overwriting it. Then clean up any temporary clone directory.
3. **Walk the user through the kit**:
   - Present a crisp, scannable overview of the **Skills** (invoked with \`$skill-name\`), **Agents** (invoked with \`@agent-name\` or dispatched as subagents), and **Workflows** (documents stored under \`~/.agents/workflows/\`).
   - Highlight how the core workflow skills (\`$research\`, \`$specify\`, \`$implement\`, \`$trees-and-branches\`, \`$review\`, \`$finish\`, etc.) connect to Archimedes' **Default workflow** (\`Backlog → Research → Specify → Implement → Done → Archive\`).
   - Mention that they can inspect or tweak agent models anytime in **Settings → Agents**, browse skills via the \`$\` picker in any chat, and manage installed skills, agents, and workflows through the **Git remotes** in **Settings → Skills** or **Settings → Agents**.
4. Keep your tone welcoming, concise, and practical. Let the user know they can ask follow-up questions here or click **Continue** below to open their first Space.`;

/**
 * Built-in prompt + `<skill>` block dispatched in the starter kit step.
 */
export function buildSkillsWalkthroughPrompt(): string {
  return formatBuiltinSkillMessage(
    "Let's fetch the default skills, agents, and workflows from github.com/archimedes-codes/workflows and walk through what they do. $archimedes-skills-setup",
    "archimedes-skills-setup",
    SKILLS_WALKTHROUGH_SKILL_BODY,
  );
}

const SPACE_INTRO_SKILL_BODY = `# Space Introduction & Archimedes Readiness

This is the user's **first-time introduction** to this Space in **Archimedes Desktop**.

## Goal
Read and understand the project in the current working directory, give the user a clear orientation, and help get the Space ready to work smoothly with Archimedes.

## Steps
1. **Survey the Space** (read-only first — do not edit files without asking):
   - Inspect the top-level directory structure, \`README*\`, git branch/status, and key manifests (\`package.json\`, \`Cargo.toml\`, \`pyproject.toml\`, \`go.mod\`, \`Makefile\`, etc.).
   - Check for existing agent instructions (\`AGENTS.md\`, \`CLAUDE.md\`, \`.cursorrules\`) and any project-local \`.agents/skills/\` or \`.agents/agents/\`.
   - Check what build, lint, and test commands the project uses.
2. **Present a concise briefing**:
   - **What this Space is**: 2–3 sentences summarizing the project, tech stack, and layout.
   - **Build & test commands**: the exact commands you discovered (or note if none were obvious).
   - **Archimedes readiness check**:
     - Whether an \`AGENTS.md\` (agent guide with build/test/conventions) already exists or would be valuable to create.
     - Whether project-local skills/agents or workflow tweaks (e.g. matching the Task board's stages) would help.
3. **Offer concrete next steps** (ask before editing files):
   - Offer 2–3 helpful starting actions — for example: drafting/improving \`AGENTS.md\` so every future session knows the build bar, creating a first Task card on the board, or diving straight into a feature or bug the user has in mind.

Keep the response crisp, well-structured, and ready to act on.`;

/**
 * Built-in prompt + `<skill>` block dispatched ONCE per Space when opened from
 * the first Space step.
 */
export function buildSpaceIntroPrompt(spaceName: string): string {
  const cleanName = spaceName.trim() || "this Space";
  return formatBuiltinSkillMessage(
    `Welcome to ${cleanName} — inspect this project and help get it ready for Archimedes. $space-onboarding`,
    "space-onboarding",
    SPACE_INTRO_SKILL_BODY,
  );
}
