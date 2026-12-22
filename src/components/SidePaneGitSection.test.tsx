import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import type { GitSummary } from "../lib/tauri";
import { resetStores } from "../test/resetStores";
import { SidePaneGitSection } from "./SidePaneGitSection";

describe("SidePaneGitSection", () => {
  beforeEach(() => {
    resetStores();
  });

  it("renders the worktree name above the branch when the repo is a linked worktree", async () => {
    const fetchSummary = vi.fn().mockResolvedValue({
      branch: "feat/sidebar-polish",
      isWorktree: true,
      worktreeName: "wt-sidebar",
      staged: { additions: 0, deletions: 0, files: 0 },
      unstaged: { additions: 0, deletions: 0, files: 0 },
      untracked: 0,
    });

    render(
      <SidePaneGitSection
        cwd="/tmp/wt-sidebar"
        sessionId="s-1"
        fetchSummary={fetchSummary}
      />,
    );

    const worktree = await screen.findByTestId("side-pane-git-worktree-name");
    const branch = screen.getByTestId("side-pane-git-branch");
    expect(worktree.textContent).toBe("wt-sidebar");
    expect(worktree.compareDocumentPosition(branch)).toBe(
      Node.DOCUMENT_POSITION_FOLLOWING,
    );
  });

  it.each([null, ""])(
    "falls back to a worktree indication when worktreeName is %s",
    async (worktreeName) => {
      const fetchSummary = vi.fn().mockResolvedValue({
        branch: "feat/sidebar-polish",
        isWorktree: true,
        worktreeName,
        staged: { additions: 0, deletions: 0, files: 0 },
        unstaged: { additions: 0, deletions: 0, files: 0 },
        untracked: 0,
      });

      render(
        <SidePaneGitSection
          cwd="/tmp/linked-worktree"
          sessionId="s-1"
          fetchSummary={fetchSummary}
        />,
      );

      const worktree = await screen.findByTestId("side-pane-git-worktree-name");
      expect(worktree.textContent).toBe("worktree");
      expect(worktree.getAttribute("title")).toBe("Git worktree");
      expect(screen.getByTestId("side-pane-git-branch")).toBeTruthy();
    },
  );

  it("renders branch, worktree name, total +N/-M, and staged/unstaged/untracked breakdown", async () => {
    const summary: GitSummary = {
      branch: "feat/sidebar-polish",
      isWorktree: true,
      worktreeName: "wt-sidebar",
      staged: { additions: 30, deletions: 10, files: 2 },
      unstaged: { additions: 25, deletions: 37, files: 3 },
      untracked: 1,
    };
    const fetchSummary = vi.fn().mockResolvedValue(summary);

    render(
      <SidePaneGitSection
        cwd="/tmp/wt-sidebar"
        sessionId="s-1"
        fetchSummary={fetchSummary}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("side-pane-git")).toBeTruthy();
    });
    expect(screen.getByTestId("side-pane-git-branch").textContent).toBe(
      "feat/sidebar-polish",
    );
    expect(screen.getByTestId("side-pane-git-worktree-name").textContent).toBe(
      "wt-sidebar",
    );
    expect(screen.getByTestId("side-pane-git-totals").textContent).toBe(
      "+55-47",
    );
    const breakdown = screen.getByTestId("side-pane-git-breakdown");
    expect(breakdown.textContent).toContain("Staged 2 +30 -10");
    expect(breakdown.textContent).toContain("Unstaged 3 +25 -37");
    expect(breakdown.textContent).toContain("1 untracked");
  });

  it("renders Clean when repo has no changes and hides the worktree row on a main checkout", async () => {
    const fetchSummary = vi.fn().mockResolvedValue({
      branch: "main",
      isWorktree: false,
      worktreeName: null,
      staged: { additions: 0, deletions: 0, files: 0 },
      unstaged: { additions: 0, deletions: 0, files: 0 },
      untracked: 0,
    });

    render(
      <SidePaneGitSection
        cwd="/tmp/repo"
        sessionId="s-1"
        fetchSummary={fetchSummary}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("side-pane-git")).toBeTruthy();
    });
    expect(screen.getByText("Clean")).toBeTruthy();
    expect(screen.queryByTestId("side-pane-git-worktree-name")).toBeNull();
    expect(screen.queryByTestId("side-pane-git-breakdown")).toBeNull();
  });

  it("renders nothing when the directory is not a git repo", async () => {
    const fetchSummary = vi.fn().mockResolvedValue(null);
    const { container } = render(
      <SidePaneGitSection
        cwd="/tmp/plain-dir"
        sessionId="s-1"
        fetchSummary={fetchSummary}
      />,
    );

    await waitFor(() => {
      expect(fetchSummary).toHaveBeenCalledWith("/tmp/plain-dir");
    });
    expect(container.firstChild).toBeNull();
  });
});
