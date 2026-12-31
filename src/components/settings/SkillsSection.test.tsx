import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { resetStores } from "@/test/resetStores";
import SkillsSection, { UNMENTIONABLE_ROW_REASON } from "./SkillsSection";
import type { ShadowedSkill, SkillInfo, SkillRemoteDto } from "@/lib/tauri";

vi.mock("@/lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("@/lib/tauri");
  return {
    ...actual,
    listSkillRemotes: vi.fn().mockResolvedValue([]),
    listSkills: vi.fn().mockResolvedValue([]),
  };
});

import { listSkillRemotes, listSkills } from "@/lib/tauri";

const starterRemote: SkillRemoteDto = {
  id: "archimedes-codes-workflows",
  name: "archimedes-codes/workflows",
  url: "https://github.com/archimedes-codes/workflows.git",
  branch: null,
  commit: "abc1234",
  installedSkills: ["research", "specify"],
  installedAgents: ["researcher.md"],
  installedWorkflows: ["default"],
  installedAt: 1733180000000,
  updatedAt: 1733180000000,
};

const discoveredResearch: SkillInfo = {
  name: "research",
  description: "Investigate before deciding",
  path: "/home/u/.agents/skills/research/SKILL.md",
  dir: "/home/u/.agents/skills/research",
  scope: "user",
  body: "Research body",
  disableModelInvocation: false,
  shadowed: [],
};

const spaceSkill: SkillInfo = {
  name: "local-deploy",
  description: "Deploy this repository",
  path: "/repo/.agents/skills/local-deploy/SKILL.md",
  dir: "/repo/.agents/skills/local-deploy",
  scope: "space",
  body: "Deploy body",
  disableModelInvocation: false,
  shadowed: [],
};

beforeEach(() => {
  resetStores();
  vi.clearAllMocks();
  vi.mocked(listSkillRemotes).mockResolvedValue([]);
  vi.mocked(listSkills).mockResolvedValue([]);
});

afterEach(() => {
  cleanup();
});

describe("SkillsSection (compact list + detail inspector)", () => {
  it("lists discovered skills with Scope and mapped Source name, revealing full details on click", async () => {
    vi.mocked(listSkillRemotes).mockResolvedValue([starterRemote]);
    vi.mocked(listSkills).mockResolvedValue([discoveredResearch, spaceSkill]);
    const onNavigate = vi.fn();

    render(<SkillsSection onNavigate={onNavigate} />);
    await waitFor(() => expect(screen.getByText("$local-deploy")).toBeTruthy());

    // Source column resolves `archimedes-codes/workflows` -> `workflows`.
    expect(screen.getByText("workflows")).toBeTruthy();

    // Selecting the second skill switches the detail inspector to it.
    fireEvent.click(screen.getByRole("button", { name: /local-deploy/ }));
    const detail = screen.getByTestId("skill-detail-local-deploy");
    expect(within(detail).getByText("Deploy this repository")).toBeTruthy();
    expect(
      within(detail).getByText("/repo/.agents/skills/local-deploy/SKILL.md"),
    ).toBeTruthy();

    // Header Manage sources button routes to Sources.
    fireEvent.click(screen.getByRole("button", { name: /Manage sources/ }));
    expect(onNavigate).toHaveBeenCalledWith("sources");
  });

  it("filters skills by search query and scope", async () => {
    vi.mocked(listSkills).mockResolvedValue([discoveredResearch, spaceSkill]);
    render(<SkillsSection />);
    await waitFor(() => expect(screen.getByText("$local-deploy")).toBeTruthy());

    fireEvent.change(screen.getByRole("searchbox", { name: "Search skills" }), {
      target: { value: "deploy" },
    });
    expect(screen.getByTestId("skill-detail-local-deploy")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /\$research/ })).toBeNull();

    fireEvent.change(screen.getByRole("searchbox", { name: "Search skills" }), {
      target: { value: "" },
    });
    fireEvent.click(screen.getByRole("combobox", { name: "Filter by scope" }));
    fireEvent.click(screen.getByRole("option", { name: "Space" }));
    expect(screen.queryByRole("button", { name: /\$research/ })).toBeNull();
    expect(screen.getByRole("button", { name: /\$local-deploy/ })).toBeTruthy();
  });

  it("renders unmentionable skill names bare without $ and shows the visible $-free reason", async () => {
    const weird: SkillInfo = {
      ...discoveredResearch,
      name: "has space",
      path: "/home/u/.agents/skills/has-space/SKILL.md",
    };
    vi.mocked(listSkills).mockResolvedValue([weird]);

    render(<SkillsSection />);
    await waitFor(() =>
      expect(screen.getByTestId("skill-detail-has space")).toBeTruthy(),
    );

    expect(screen.queryByText("$has space")).toBeNull();
    expect(screen.getByText(UNMENTIONABLE_ROW_REASON)).toBeTruthy();
  });

  it("discloses model-hidden skills with manual-only explanation", async () => {
    const manual: SkillInfo = {
      ...discoveredResearch,
      name: "secret-run",
      disableModelInvocation: true,
    };
    vi.mocked(listSkills).mockResolvedValue([manual]);

    render(<SkillsSection />);
    await waitFor(() =>
      expect(screen.getByTestId("skill-detail-secret-run")).toBeTruthy(),
    );

    const detail = screen.getByTestId("skill-detail-secret-run");
    expect(within(detail).getByText(/Hidden from the Agent/)).toBeTruthy();
    expect(
      within(detail).getByText(/Send it yourself with \$secret-run/),
    ).toBeTruthy();
  });

  it("renders a shadowing report grouped by winner scope and omits it when empty", async () => {
    const shadowed: ShadowedSkill = {
      name: "research",
      path: "/home/u/.pi/agent/skills/research/SKILL.md",
      scope: "user",
    };
    vi.mocked(listSkills).mockResolvedValue([
      { ...discoveredResearch, scope: "space", shadowed: [shadowed] },
    ]);

    render(<SkillsSection />);
    const report = await screen.findByTestId("skills-shadow-report");
    expect(
      within(report).getByText(
        "1 skill is shadowed by a space skill with the same name",
      ),
    ).toBeTruthy();
    expect(
      within(report).getByText("/home/u/.pi/agent/skills/research/SKILL.md"),
    ).toBeTruthy();

    cleanup();
    vi.mocked(listSkills).mockResolvedValue([discoveredResearch]);
    render(<SkillsSection />);
    await waitFor(() =>
      expect(screen.getByTestId("skill-detail-research")).toBeTruthy(),
    );
    expect(screen.queryByTestId("skills-shadow-report")).toBeNull();
  });
});
