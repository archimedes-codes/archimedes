import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { resetStores } from "@/test/resetStores";
import SourcesSection from "./SourcesSection";
import type { SkillRemoteDto } from "@/lib/tauri";

vi.mock("@/lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("@/lib/tauri");
  return {
    ...actual,
    listSkillRemotes: vi.fn().mockResolvedValue([]),
    installSkillRemote: vi.fn(),
    updateSkillRemote: vi.fn(),
    removeSkillRemote: vi.fn().mockResolvedValue(undefined),
    externalOpen: vi.fn().mockResolvedValue(undefined),
  };
});

import {
  installSkillRemote,
  listSkillRemotes,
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

const legacyStarterRemote: SkillRemoteDto = {
  id: "archimedes-codes-skills",
  name: "archimedes-codes/skills",
  url: "https://github.com/archimedes-codes/skills.git",
  branch: null,
  commit: "abc1234",
  installedSkills: ["research"],
  installedAgents: [],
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

beforeEach(() => {
  resetStores();
  vi.clearAllMocks();
  vi.mocked(listSkillRemotes).mockResolvedValue([]);
});

afterEach(() => {
  cleanup();
});

describe("SourcesSection (Settings → Sources)", () => {
  it("keeps the installation form closed until + Add source is clicked, then installs and selects it", async () => {
    vi.mocked(installSkillRemote).mockResolvedValue(customRemote);
    const onMutated = vi.fn();

    render(<SourcesSection onMutated={onMutated} />);
    await waitFor(() => expect(listSkillRemotes).toHaveBeenCalledTimes(1));

    // No permanently open creation form.
    expect(screen.queryByLabelText("Git remote URL")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Add source" }));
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
    expect(onMutated).toHaveBeenCalledTimes(1);
    expect(screen.getByText("$deploy")).toBeTruthy();
  });

  it("offers one-click starter kit install on empty state and hides it once installed", async () => {
    vi.mocked(installSkillRemote).mockResolvedValue(starterRemote);

    render(<SourcesSection />);
    await waitFor(() => expect(listSkillRemotes).toHaveBeenCalledTimes(1));

    fireEvent.click(
      screen.getByRole("button", { name: /Install starter kit/ }),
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

    // Workflow counts render cleanly alongside skills and agents.
    expect(
      screen.getAllByText("3 skills · 1 agent · 2 workflows").length,
    ).toBeGreaterThan(0);
    expect(screen.getByText("@researcher")).toBeTruthy();
  });

  it("updates a single source, updates all sources, and removes a source after confirmation", async () => {
    vi.mocked(listSkillRemotes).mockResolvedValue([starterRemote, customRemote]);
    vi.mocked(updateSkillRemote).mockImplementation(async (id: string) =>
      id === starterRemote.id
        ? { ...starterRemote, commit: "999aaaa" }
        : { ...customRemote, commit: "888bbbb" },
    );

    render(<SourcesSection />);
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
    await waitFor(() => expect(updateSkillRemote).toHaveBeenCalledTimes(2));

    fireEvent.click(
      screen.getByRole("button", { name: "Remove archimedes-codes/workflows" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Remove" }));
    await waitFor(() => {
      expect(removeSkillRemote).toHaveBeenCalledWith(
        "archimedes-codes-workflows",
      );
      expect(
        screen.queryByTestId("skill-remote-archimedes-codes-workflows"),
      ).toBeNull();
    });
  });

  it("detects legacy official kit identity and surfaces dual official-kit conflict", async () => {
    vi.mocked(listSkillRemotes).mockResolvedValue([
      starterRemote,
      legacyStarterRemote,
    ]);

    render(<SourcesSection />);
    expect(
      await screen.findByTestId("dual-official-kit-conflict"),
    ).toBeTruthy();
  });

  it("surfaces a genuine list error instead of showing the starter-kit quick install", async () => {
    vi.mocked(listSkillRemotes).mockRejectedValue("disk read failed");

    render(<SourcesSection />);
    expect(await screen.findByText("disk read failed")).toBeTruthy();
    expect(
      screen.queryByRole("button", { name: /Install starter kit/ }),
    ).toBeNull();
  });
});
