import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { resetStores } from "@/test/resetStores";
import SkillsSection from "./SkillsSection";
import GitRemotesCard from "./GitRemotesCard";
import type { SkillInfo, SkillRemoteDto } from "@/lib/tauri";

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

  it("offers one-click install for the official archimedes-codes/skills starter kit", async () => {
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
        "https://github.com/archimedes-codes/skills.git",
        null,
      );
      expect(
        screen.getByTestId("skill-remote-archimedes-codes-skills"),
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
        screen.getByTestId("skill-remote-archimedes-codes-skills"),
      ).toBeTruthy(),
    );

    fireEvent.click(
      screen.getByRole("button", { name: "Update archimedes-codes/skills" }),
    );
    await waitFor(() => {
      expect(updateSkillRemote).toHaveBeenCalledWith("archimedes-codes-skills");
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
        screen.getByTestId("skill-remote-archimedes-codes-skills"),
      ).toBeTruthy(),
    );

    fireEvent.click(
      screen.getByRole("button", { name: "Remove archimedes-codes/skills" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Remove" }));

    await waitFor(() => {
      expect(removeSkillRemote).toHaveBeenCalledWith("archimedes-codes-skills");
      expect(
        screen.queryByTestId("skill-remote-archimedes-codes-skills"),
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
});
