import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { resetStores } from "@/test/resetStores";
import SkillsSection, { UNMENTIONABLE_ROW_REASON } from "./SkillsSection";
import GitRemotesCard from "./GitRemotesCard";
import type { ShadowedSkill, SkillInfo, SkillRemoteDto } from "@/lib/tauri";

vi.mock("@/lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("@/lib/tauri");
  return {
    ...actual,
    listSkillRemotes: vi.fn().mockResolvedValue([]),
    installSkillRemote: vi.fn(),
    updateSkillRemote: vi.fn(),
    removeSkillRemote: vi.fn().mockResolvedValue(undefined),
    listSkills: vi.fn().mockResolvedValue([]),
    externalOpen: vi.fn().mockResolvedValue(undefined),
  };
});

import {
  installSkillRemote,
  listSkillRemotes,
  listSkills,
  removeSkillRemote,
  updateSkillRemote,
} from "@/lib/tauri";

const starterRemote: SkillRemoteDto = {
  id: "archimedes-codes-workflows",
  name: "archimedes-codes/workflows",
  url: "https://github.com/archimedes-codes/workflows.git",
  branch: null,
  commit: "abc1234",
  installedSkills: ["research", "specify", "implement"],
  installedAgents: ["researcher.md"],
  installedWorkflows: ["default", "research-deep-dive"],
  installedAt: 1733180000000,
  updatedAt: 1733180000000,
};

/** A legacy official-kit row (pre-migration) still pointing at `skills`. */
const legacyStarterRemote: SkillRemoteDto = {
  id: "archimedes-codes-skills",
  name: "archimedes-codes/skills",
  url: "https://github.com/archimedes-codes/skills.git",
  branch: null,
  commit: "abc1234",
  installedSkills: ["research", "specify", "implement"],
  installedAgents: ["researcher.md"],
  installedWorkflows: [],
  installedAt: 1733180000000,
  updatedAt: 1733180000000,
};

const customRemote: SkillRemoteDto = {
  id: "acme-team-skills",
  name: "acme/team-skills",
  url: "https://github.com/acme/team-skills.git",
  branch: "main",
  commit: "def5678",
  installedSkills: ["deploy"],
  installedAgents: [],
  installedWorkflows: [],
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

beforeEach(() => {
  resetStores();
  vi.clearAllMocks();
  vi.mocked(listSkillRemotes).mockResolvedValue([]);
  vi.mocked(listSkills).mockResolvedValue([]);
});

describe("SkillsSection", () => {
  it("installs a skill pack from a custom Git URL and branch and refreshes discovered skills", async () => {
    vi.mocked(installSkillRemote).mockResolvedValue(customRemote);
    vi.mocked(listSkills)
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([
        { ...discoveredResearch, name: "deploy", description: "Deploy app" },
      ]);

    render(<SkillsSection />);
    await waitFor(() => expect(listSkillRemotes).toHaveBeenCalledTimes(1));

    fireEvent.change(screen.getByLabelText("Git remote URL"), {
      target: { value: "acme/team-skills" },
    });
    fireEvent.change(screen.getByLabelText("Branch"), {
      target: { value: "main" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Install" }));

    await waitFor(() => {
      expect(installSkillRemote).toHaveBeenCalledWith(
        "acme/team-skills",
        "main",
      );
      expect(screen.getByTestId("skill-remote-acme-team-skills")).toBeTruthy();
    });
    expect(screen.getByText("Deploy app")).toBeTruthy();
  });

  it("offers one-click install for the official archimedes-codes/workflows starter kit", async () => {
    vi.mocked(installSkillRemote).mockResolvedValue(starterRemote);
    vi.mocked(listSkills)
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([discoveredResearch]);

    render(<SkillsSection />);
    await waitFor(() => expect(listSkillRemotes).toHaveBeenCalledTimes(1));

    fireEvent.click(
      screen.getByRole("button", { name: "Install starter kit" }),
    );

    await waitFor(() => {
      expect(installSkillRemote).toHaveBeenCalledWith(
        "https://github.com/archimedes-codes/workflows.git",
        null,
      );
      expect(
        screen.getByTestId("skill-remote-archimedes-codes-workflows"),
      ).toBeTruthy();
    });
    // Quick-install banner hides once installed.
    expect(
      screen.queryByRole("button", { name: "Install starter kit" }),
    ).toBeNull();
  });

  it("updates a single remote and updates all remotes", async () => {
    vi.mocked(listSkillRemotes).mockResolvedValue([starterRemote, customRemote]);
    vi.mocked(updateSkillRemote).mockImplementation(async (id: string) =>
      id === starterRemote.id
        ? { ...starterRemote, commit: "999aaaa" }
        : { ...customRemote, commit: "888bbbb" },
    );

    render(<SkillsSection />);
    await waitFor(() =>
      expect(
        screen.getByTestId("skill-remote-archimedes-codes-workflows"),
      ).toBeTruthy(),
    );

    fireEvent.click(
      screen.getByRole("button", { name: "Update archimedes-codes/workflows" }),
    );
    await waitFor(() => {
      expect(updateSkillRemote).toHaveBeenCalledWith("archimedes-codes-workflows");
      expect(screen.getByText("999aaaa")).toBeTruthy();
    });

    vi.mocked(updateSkillRemote).mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Update all" }));
    await waitFor(() => {
      expect(updateSkillRemote).toHaveBeenCalledTimes(2);
      expect(screen.getByText("888bbbb")).toBeTruthy();
    });
  });

  it("removes a remote after confirmation and refreshes skills", async () => {
    vi.mocked(listSkillRemotes).mockResolvedValue([starterRemote]);
    vi.mocked(listSkills)
      .mockResolvedValueOnce([discoveredResearch])
      .mockResolvedValueOnce([]);

    render(<SkillsSection />);
    await waitFor(() =>
      expect(
        screen.getByTestId("skill-remote-archimedes-codes-workflows"),
      ).toBeTruthy(),
    );

    fireEvent.click(
      screen.getByRole("button", { name: "Remove archimedes-codes/workflows" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Remove" }));

    await waitFor(() => {
      expect(removeSkillRemote).toHaveBeenCalledWith("archimedes-codes-workflows");
      expect(
        screen.queryByTestId("skill-remote-archimedes-codes-workflows"),
      ).toBeNull();
    });
  });

  it("shows IPC errors cleanly when install fails", async () => {
    vi.mocked(installSkillRemote).mockRejectedValue("fatal: repo not found");

    render(<SkillsSection />);
    await waitFor(() => expect(listSkillRemotes).toHaveBeenCalledTimes(1));

    fireEvent.change(screen.getByLabelText("Git remote URL"), {
      target: { value: "bad/repo" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Install" }));

    await waitFor(() =>
      expect(screen.getByText("fatal: repo not found")).toBeTruthy(),
    );
  });

  it("renders Agents mode in GitRemotesCard with @agent pills and notifies onMutated", async () => {
    vi.mocked(installSkillRemote).mockResolvedValue(starterRemote);
    const onMutated = vi.fn();

    render(<GitRemotesCard mode="agents" onMutated={onMutated} />);
    await waitFor(() => expect(listSkillRemotes).toHaveBeenCalledTimes(1));

    expect(screen.getByText("Agents from Git remotes")).toBeTruthy();

    fireEvent.click(
      screen.getByRole("button", { name: "Install starter kit" }),
    );
    await waitFor(() => {
      expect(screen.getByText("@researcher")).toBeTruthy();
      expect(onMutated).toHaveBeenCalledTimes(1);
    });
  });

  it("hides the quick-install banner when a legacy official kit row exists (URL identity, not display name)", async () => {
    // The legacy row points at archimedes-codes/skills — an exact official
    // identity — so the quick-install banner must NOT show even though the
    // display name differs from the canonical one.
    vi.mocked(listSkillRemotes).mockResolvedValue([legacyStarterRemote]);

    render(<SkillsSection />);
    await waitFor(() =>
      expect(
        screen.getByTestId("skill-remote-archimedes-codes-skills"),
      ).toBeTruthy(),
    );

    expect(
      screen.queryByRole("button", { name: "Install starter kit" }),
    ).toBeNull();
  });

  it("shows a visible conflict when both legacy and canonical official rows exist", async () => {
    vi.mocked(listSkillRemotes).mockResolvedValue([
      legacyStarterRemote,
      starterRemote,
    ]);

    render(<SkillsSection />);
    await waitFor(() =>
      expect(screen.getByTestId("dual-official-kit-conflict")).toBeTruthy(),
    );

    // Both rows are still listed — no automatic merge/deletion in the UI.
    expect(
      screen.getByTestId("skill-remote-archimedes-codes-skills"),
    ).toBeTruthy();
    expect(
      screen.getByTestId("skill-remote-archimedes-codes-workflows"),
    ).toBeTruthy();
    // The quick-install banner stays hidden (the official kit is installed).
    expect(
      screen.queryByRole("button", { name: "Install starter kit" }),
    ).toBeNull();
  });

  it("does not treat a fork or substring URL as the official kit", async () => {
    const forkRemote: SkillRemoteDto = {
      ...customRemote,
      id: "my-fork-workflows",
      name: "archimedes-codes/workflows",
      url: "https://github.com/my-user/workflows-fork.git",
    };
    vi.mocked(listSkillRemotes).mockResolvedValue([forkRemote]);

    render(<SkillsSection />);
    await waitFor(() =>
      expect(screen.getByTestId("skill-remote-my-fork-workflows")).toBeTruthy(),
    );

    // The fork is NOT the official kit — the quick-install banner shows.
    expect(
      screen.getByRole("button", { name: "Install starter kit" }),
    ).toBeTruthy();
    expect(screen.queryByTestId("dual-official-kit-conflict")).toBeNull();
  });

  it("surfaces a genuine list error instead of showing an empty remote list", async () => {
    vi.mocked(listSkillRemotes).mockRejectedValue("registry unreadable");

    render(<SkillsSection />);
    await waitFor(() =>
      expect(screen.getByText("registry unreadable")).toBeTruthy(),
    );

    // No fake empty list, and the quick-install banner must NOT appear as
    // though no remotes exist.
    expect(screen.queryByTestId("skill-remote-archimedes-codes-workflows")).toBeNull();
    expect(
      screen.queryByRole("button", { name: "Install starter kit" }),
    ).toBeNull();
  });

  it("clears a stale remote list failure after a successful install", async () => {
    vi.mocked(listSkillRemotes).mockRejectedValueOnce("registry unreadable");
    vi.mocked(installSkillRemote).mockResolvedValue(customRemote);
    vi.mocked(listSkills)
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([discoveredResearch]);

    render(<SkillsSection />);
    await waitFor(() =>
      expect(screen.getByText("Could not load Git remotes.")).toBeTruthy(),
    );
    expect(screen.getByText("registry unreadable")).toBeTruthy();
    expect(
      screen.queryByRole("button", { name: "Install starter kit" }),
    ).toBeNull();

    fireEvent.change(screen.getByLabelText("Git remote URL"), {
      target: { value: "acme/team-skills" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Install" }));

    await waitFor(() => {
      expect(
        screen.getByTestId("skill-remote-acme-team-skills"),
      ).toBeTruthy();
      expect(screen.queryByText("Could not load Git remotes.")).toBeNull();
      expect(screen.queryByText("registry unreadable")).toBeNull();
    });
    expect(screen.getByText("1 remote tracked")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain(
      "Installed 1 skill from acme/team-skills.",
    );
    expect(
      screen.getByRole("button", { name: "Install starter kit" }),
    ).toBeTruthy();
    expect(screen.getByText("$research")).toBeTruthy();
  });

  it("keeps a late list failure visible after installs and a failed update-all", async () => {
    let rejectInitialList: (reason: string) => void = () => {};
    vi.mocked(listSkillRemotes).mockReturnValue(
      new Promise((_, reject) => {
        rejectInitialList = reject;
      }),
    );
    vi.mocked(installSkillRemote)
      .mockResolvedValueOnce(starterRemote)
      .mockResolvedValueOnce(customRemote);

    render(<GitRemotesCard mode="skills" />);

    for (const url of [
      "https://github.com/archimedes-codes/workflows.git",
      "https://github.com/acme/team-skills.git",
    ] as const) {
      fireEvent.change(screen.getByLabelText("Git remote URL"), {
        target: { value: url },
      });
      fireEvent.click(screen.getByRole("button", { name: "Install" }));
      await waitFor(() =>
        expect(installSkillRemote).toHaveBeenCalledWith(url, null),
      );
    }

    rejectInitialList("registry unreadable");
    await waitFor(() =>
      expect(screen.getByText("Could not load Git remotes.")).toBeTruthy(),
    );
    expect(screen.getByTestId(`skill-remote-${starterRemote.id}`)).toBeTruthy();
    expect(screen.getByTestId(`skill-remote-${customRemote.id}`)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Update all" })).toBeTruthy();

    vi.mocked(updateSkillRemote)
      .mockRejectedValueOnce("update failed")
      .mockResolvedValueOnce({ ...customRemote, commit: "888bbbb" });
    fireEvent.click(screen.getByRole("button", { name: "Update all" }));

    await waitFor(() =>
      expect(screen.getByText(/update failed/)).toBeTruthy(),
    );
    expect(screen.getByText("Could not load Git remotes.")).toBeTruthy();
    expect(screen.getByText("888bbbb")).toBeTruthy();
  });

  it("includes workflow counts with correct singular/plural in remote summaries", async () => {
    const workflowRemote: SkillRemoteDto = {
      ...starterRemote,
      id: "acme-workflows",
      name: "acme/workflows",
      url: "https://github.com/acme/workflows.git",
      installedSkills: [],
      installedAgents: [],
      installedWorkflows: ["default"],
    };
    const mixedRemote: SkillRemoteDto = {
      ...starterRemote,
      id: "acme-mixed",
      name: "acme/mixed",
      url: "https://github.com/acme/mixed.git",
      installedSkills: ["deploy"],
      installedAgents: [],
      installedWorkflows: ["default", "research-deep-dive"],
    };
    const emptyRemote: SkillRemoteDto = {
      ...starterRemote,
      id: "acme-empty",
      name: "acme/empty",
      url: "https://github.com/acme/empty.git",
      installedSkills: [],
      installedAgents: [],
      installedWorkflows: [],
    };
    vi.mocked(listSkillRemotes).mockResolvedValue([
      workflowRemote,
      mixedRemote,
      emptyRemote,
    ]);

    render(<SkillsSection />);
    await waitFor(() =>
      expect(screen.getByTestId("skill-remote-acme-workflows")).toBeTruthy(),
    );

    const workflowsRow = screen
      .getByTestId("skill-remote-acme-workflows")
      .textContent;
    expect(workflowsRow).toContain("1 workflow");
    expect(workflowsRow).not.toContain("1 workflows");

    const mixedRow = screen
      .getByTestId("skill-remote-acme-mixed")
      .textContent;
    expect(mixedRow).toContain("1 skill");
    expect(mixedRow).toContain("2 workflows");

    const emptyRow = screen
      .getByTestId("skill-remote-acme-empty")
      .textContent;
    expect(emptyRow).toContain("0 items");
  });

  it("renders unmentionable skill names bare without $ and shows the visible $-free reason", async () => {
    const unmentionable: SkillInfo = {
      ...discoveredResearch,
      name: "has space",
      description: "Contains a space",
      path: "/home/u/.agents/skills/has space/SKILL.md",
      dir: "/home/u/.agents/skills/has space",
    };
    vi.mocked(listSkills).mockResolvedValue([discoveredResearch, unmentionable]);

    render(<SkillsSection />);
    await waitFor(() => expect(screen.getByText("$research")).toBeTruthy());

    expect(screen.getByText("has space")).toBeTruthy();
    expect(screen.queryByText("$has space")).toBeNull();
    const reason = screen.getByText(UNMENTIONABLE_ROW_REASON);
    expect(reason.textContent).not.toMatch(/\$/);
    expect(reason.getAttribute("title")).toBe(UNMENTIONABLE_ROW_REASON);
    expect(reason.getAttribute("title")).not.toMatch(/\$/);
  });

  it("discloses model-hidden skills with a manual only badge and honest tooltips", async () => {
    const hiddenMentionable: SkillInfo = {
      ...discoveredResearch,
      name: "Omega",
      path: "/p/.agents/skills/Omega/SKILL.md",
      dir: "/p/.agents/skills/Omega",
      scope: "space",
      disableModelInvocation: true,
    };
    const hiddenUnmentionable: SkillInfo = {
      ...discoveredResearch,
      name: "has space",
      path: "/p/.agents/skills/has space/SKILL.md",
      dir: "/p/.agents/skills/has space",
      scope: "space",
      disableModelInvocation: true,
    };
    vi.mocked(listSkills).mockResolvedValue([
      discoveredResearch,
      hiddenMentionable,
      hiddenUnmentionable,
    ]);

    render(<SkillsSection />);
    await waitFor(() => expect(screen.getByText("$Omega")).toBeTruthy());

    const badges = screen.getAllByText("manual only");
    expect(badges).toHaveLength(2);
    expect(badges[0]!.getAttribute("title")).toBe(
      "Hidden from the Agent — the prompt listing updates on new sessions; " +
        "read_skill refuses it now. Send it yourself with $omega",
    );
    expect(badges[1]!.getAttribute("title")).toBe(
      "Hidden from the Agent — the prompt listing updates on new sessions; " +
        "read_skill refuses it now. This name can't be typed as a mention",
    );
    expect(badges[1]!.getAttribute("title")).not.toMatch(/\$/);
  });

  it("renders a non-interactive shadowing report grouped by winner scope and filtered by search", async () => {
    const spaceLoser: ShadowedSkill = {
      name: "alpha",
      path: "/p/.pi/skills/alpha/SKILL.md",
      scope: "space",
    };
    const userLoserForSpaceWinner: ShadowedSkill = {
      name: "alpha",
      path: "/u/.pi/agent/skills/alpha/SKILL.md",
      scope: "user",
    };
    const userLoserForUserWinner: ShadowedSkill = {
      name: "beta",
      path: "/u/.pi/agent/skills/beta/SKILL.md",
      scope: "user",
    };

    vi.mocked(listSkills).mockResolvedValue([
      {
        ...discoveredResearch,
        name: "alpha",
        scope: "space",
        path: "/p/.agents/skills/alpha/SKILL.md",
        dir: "/p/.agents/skills/alpha",
        shadowed: [spaceLoser, userLoserForSpaceWinner],
      },
      {
        ...discoveredResearch,
        name: "beta",
        scope: "user",
        path: "/u/.agents/skills/beta/SKILL.md",
        dir: "/u/.agents/skills/beta",
        shadowed: [userLoserForUserWinner],
      },
    ]);

    render(<SkillsSection />);
    await waitFor(() =>
      expect(screen.getByTestId("skills-shadow-report")).toBeTruthy(),
    );

    const report = screen.getByTestId("skills-shadow-report");
    expect(
      screen.getByText(
        "2 skills are shadowed by a space skill with the same name",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "1 skill is shadowed by a global skill with the same name",
      ),
    ).toBeTruthy();
    expect(screen.getByText("/p/.pi/skills/alpha/SKILL.md")).toBeTruthy();
    expect(screen.getByText("/u/.pi/agent/skills/alpha/SKILL.md")).toBeTruthy();
    expect(screen.getByText("/u/.pi/agent/skills/beta/SKILL.md")).toBeTruthy();

    // Non-interactive disclosure (no buttons or focusable rows inside report).
    expect(report.querySelector("button")).toBeNull();
    expect(report.querySelector('[role="button"]')).toBeNull();

    // Filtering by search narrows the shadow report to matching losers.
    fireEvent.change(screen.getByRole("searchbox", { name: "Search skills" }), {
      target: { value: "beta" },
    });
    expect(screen.queryByText("/p/.pi/skills/alpha/SKILL.md")).toBeNull();
    expect(screen.getByText("/u/.pi/agent/skills/beta/SKILL.md")).toBeTruthy();
    expect(
      screen.queryByText(/shadowed by a space skill/),
    ).toBeNull();

    // No matches hides the shadow report entirely.
    fireEvent.change(screen.getByRole("searchbox", { name: "Search skills" }), {
      target: { value: "zzz" },
    });
    expect(screen.queryByTestId("skills-shadow-report")).toBeNull();
  });

  it("omits the shadowing report when no skills are shadowed", async () => {
    vi.mocked(listSkills).mockResolvedValue([discoveredResearch]);

    render(<SkillsSection />);
    await waitFor(() => expect(screen.getByText("$research")).toBeTruthy());

    expect(screen.queryByTestId("skills-shadow-report")).toBeNull();
  });
});
