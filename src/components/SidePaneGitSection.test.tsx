import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { GitSummary } from "../lib/tauri";
import { resetStores } from "../test/resetStores";
import { useRemoteTarget } from "../store/remoteTarget";
import { SidePaneGitSection } from "./SidePaneGitSection";

const cleanSummary = (repoRoot = "/tmp/repo"): GitSummary => ({
  branch: "main",
  repoRoot,
  isWorktree: false,
  worktreeName: null,
  staged: { additions: 0, deletions: 0, files: 0 },
  unstaged: { additions: 0, deletions: 0, files: 0 },
  untracked: 0,
});

describe("SidePaneGitSection", () => {
  beforeEach(() => {
    resetStores();
    useRemoteTarget.setState({ activeTarget: { kind: "local" } });
  });

  it("routes saved local context directories through the session summary and refetches when cwd changes", async () => {
    const fetchSummary = vi
      .fn()
      .mockResolvedValueOnce(cleanSummary("/tmp/repo"))
      .mockResolvedValueOnce({
        ...cleanSummary("/tmp/worktrees/local-wt"),
        branch: "feat/local-wt",
        isWorktree: true,
        worktreeName: "local-wt",
      });
    const { rerender } = render(
      <SidePaneGitSection
        cwd="/tmp/repo"
        sessionId="s-1"
        fetchSummary={fetchSummary}
      />,
    );
    expect((await screen.findByTestId("side-pane-git-worktree-name")).textContent).toBe(
      "repo",
    );

    rerender(
      <SidePaneGitSection
        cwd="/tmp/worktrees/local-wt"
        sessionId="s-1"
        fetchSummary={fetchSummary}
      />,
    );

    await waitFor(() =>
      expect(screen.getByTestId("side-pane-git-worktree-name").textContent).toBe(
        "local-wt",
      ),
    );
    expect(screen.getByTestId("side-pane-git-branch").textContent).toBe(
      "feat/local-wt",
    );
    expect(fetchSummary).toHaveBeenCalledTimes(2);
    expect(fetchSummary).toHaveBeenNthCalledWith(1, "s-1");
    expect(fetchSummary).toHaveBeenNthCalledWith(2, "s-1");
  });

  it("keeps showing the original checkout fallback via session summary after a saved local worktree is removed", async () => {
    const fetchSummary = vi
      .fn()
      .mockResolvedValueOnce({
        ...cleanSummary("/tmp/worktrees/removed-wt"),
        branch: "feat/removed-wt",
        isWorktree: true,
        worktreeName: "removed-wt",
      })
      .mockResolvedValueOnce(cleanSummary("/tmp/original-repo"));

    render(
      <SidePaneGitSection
        cwd="/tmp/worktrees/removed-wt"
        sessionId="s-1"
        fetchSummary={fetchSummary}
      />,
    );

    expect((await screen.findByTestId("side-pane-git-worktree-name")).textContent).toBe(
      "removed-wt",
    );
    expect(screen.getByTestId("side-pane-git-branch").textContent).toBe(
      "feat/removed-wt",
    );

    fireEvent.click(screen.getByRole("button", { name: "Refresh git status" }));

    await waitFor(() =>
      expect(screen.getByTestId("side-pane-git-worktree-name").textContent).toBe(
        "original-repo",
      ),
    );
    expect(screen.getByTestId("side-pane-git-branch").textContent).toBe("main");
    expect(fetchSummary).toHaveBeenCalledTimes(2);
    expect(fetchSummary).toHaveBeenNthCalledWith(1, "s-1");
    expect(fetchSummary).toHaveBeenNthCalledWith(2, "s-1");
  });

  it("renders the worktree name above the branch when the repo is a linked worktree", async () => {
    const fetchSummary = vi.fn().mockResolvedValue({
      ...cleanSummary("/tmp/wt-sidebar"),
      branch: "feat/sidebar-polish",
      isWorktree: true,
      worktreeName: "wt-sidebar",
    });
    render(
      <SidePaneGitSection cwd="/tmp/wt-sidebar" sessionId="s-1" fetchSummary={fetchSummary} />,
    );
    const worktree = await screen.findByTestId("side-pane-git-worktree-name");
    const branch = screen.getByTestId("side-pane-git-branch");
    expect(worktree.textContent).toBe("wt-sidebar");
    expect(worktree.compareDocumentPosition(branch)).toBe(
      Node.DOCUMENT_POSITION_FOLLOWING,
    );
    expect(fetchSummary).toHaveBeenCalledWith("s-1");
  });

  it.each([null, ""])(
    "falls back to a worktree indication when worktreeName is %s",
    async (worktreeName) => {
      const fetchSummary = vi.fn().mockResolvedValue({
        ...cleanSummary("/tmp/linked-worktree"),
        branch: "feat/sidebar-polish",
        isWorktree: true,
        worktreeName,
      });
      render(
        <SidePaneGitSection cwd="/tmp/linked-worktree" sessionId="s-1" fetchSummary={fetchSummary} />,
      );
      const worktree = await screen.findByTestId("side-pane-git-worktree-name");
      expect(worktree.textContent).toBe("worktree");
      expect(worktree.getAttribute("title")).toBe("Git worktree");
      expect(screen.getByTestId("side-pane-git-branch")).toBeTruthy();
    },
  );

  it("renders branch, totals, and the staged/unstaged/untracked breakdown", async () => {
    const summary: GitSummary = {
      ...cleanSummary("/tmp/wt-sidebar"),
      branch: "feat/sidebar-polish",
      isWorktree: true,
      worktreeName: "wt-sidebar",
      staged: { additions: 30, deletions: 10, files: 2 },
      unstaged: { additions: 25, deletions: 37, files: 3 },
      untracked: 1,
    };
    const fetchSummary = vi.fn().mockResolvedValue(summary);
    render(
      <SidePaneGitSection cwd="/tmp/wt-sidebar" sessionId="s-1" fetchSummary={fetchSummary} />,
    );
    await waitFor(() => expect(screen.getByTestId("side-pane-git")).toBeTruthy());
    expect(screen.getByTestId("side-pane-git-branch").textContent).toBe(
      "feat/sidebar-polish",
    );
    expect(screen.getByTestId("side-pane-git-worktree-name").textContent).toBe(
      "wt-sidebar",
    );
    expect(screen.getByTestId("side-pane-git-totals").textContent).toBe("+55-47");
    const breakdown = screen.getByTestId("side-pane-git-breakdown");
    expect(breakdown.textContent).toContain("Staged 2 +30 -10");
    expect(breakdown.textContent).toContain("Unstaged 3 +25 -37");
    expect(breakdown.textContent).toContain("1 untracked");
  });

  it("renders Clean, primary checkout name above branch, and hides breakdown on a main checkout", async () => {
    const fetchSummary = vi.fn().mockResolvedValue(cleanSummary("/tmp/archimedes"));
    render(
      <SidePaneGitSection cwd="/tmp/archimedes" sessionId="s-1" fetchSummary={fetchSummary} />,
    );
    const worktree = await screen.findByTestId("side-pane-git-worktree-name");
    const branch = screen.getByTestId("side-pane-git-branch");
    expect(worktree.textContent).toBe("archimedes");
    expect(worktree.getAttribute("title")).toBe("/tmp/archimedes");
    expect(worktree.compareDocumentPosition(branch)).toBe(
      Node.DOCUMENT_POSITION_FOLLOWING,
    );
    expect(screen.getByText("Clean")).toBeTruthy();
    expect(screen.queryByTestId("side-pane-git-breakdown")).toBeNull();
  });

  it("extracts the checkout name from Windows repoRoot paths on a primary checkout", async () => {
    const fetchSummary = vi
      .fn()
      .mockResolvedValue(cleanSummary("C:\\Users\\dev\\my-repo"));
    render(
      <SidePaneGitSection
        cwd="C:\\Users\\dev\\my-repo"
        sessionId="s-1"
        fetchSummary={fetchSummary}
      />,
    );
    const worktree = await screen.findByTestId("side-pane-git-worktree-name");
    expect(worktree.textContent).toBe("my-repo");
    expect(worktree.getAttribute("title")).toBe("C:\\Users\\dev\\my-repo");
  });

  it("hides the worktree row when not a linked worktree and repoRoot has no folder name", async () => {
    const fetchSummary = vi.fn().mockResolvedValue(cleanSummary(""));
    render(
      <SidePaneGitSection cwd="/tmp/repo" sessionId="s-1" fetchSummary={fetchSummary} />,
    );
    await waitFor(() => expect(screen.getByTestId("side-pane-git")).toBeTruthy());
    expect(screen.queryByTestId("side-pane-git-worktree-name")).toBeNull();
  });

  it("refetches the remote session summary when a remote context directory update arrives", async () => {
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: "dev-1", name: "Workstation" },
    });
    const fetchSummary = vi
      .fn()
      .mockResolvedValueOnce(cleanSummary("/remote/repo"))
      .mockResolvedValueOnce({
        ...cleanSummary("/remote/worktrees/feat-wt"),
        branch: "feat/remote-wt",
        isWorktree: true,
        worktreeName: "feat-wt",
      });
    const { rerender } = render(
      <SidePaneGitSection
        cwd="/remote/repo"
        sessionId="s-1"
        fetchSummary={fetchSummary}
      />,
    );
    expect((await screen.findByTestId("side-pane-git-worktree-name")).textContent).toBe(
      "repo",
    );

    rerender(
      <SidePaneGitSection
        cwd="/remote/worktrees/feat-wt"
        sessionId="s-1"
        fetchSummary={fetchSummary}
      />,
    );

    await waitFor(() =>
      expect(screen.getByTestId("side-pane-git-worktree-name").textContent).toBe(
        "feat-wt",
      ),
    );
    expect(screen.getByTestId("side-pane-git-branch").textContent).toBe(
      "feat/remote-wt",
    );
    expect(fetchSummary).toHaveBeenCalledTimes(2);
  });

  it("renders nothing when the session directory is not a git repo", async () => {
    const fetchSummary = vi.fn().mockResolvedValue(null);
    const { container } = render(
      <SidePaneGitSection cwd="/tmp/plain-dir" sessionId="s-1" fetchSummary={fetchSummary} />,
    );
    await waitFor(() => expect(fetchSummary).toHaveBeenCalledWith("s-1"));
    expect(container.firstChild).toBeNull();
  });

  it("does not let an in-flight response repaint after cwd becomes falsy", async () => {
    let resolveSummary!: (value: GitSummary | null) => void;
    const fetchSummary = vi.fn().mockImplementation(
      () => new Promise<GitSummary | null>((resolve) => {
        resolveSummary = resolve;
      }),
    );
    const { rerender, container } = render(
      <SidePaneGitSection cwd="/tmp/repo" sessionId="s-1" fetchSummary={fetchSummary} />,
    );
    await waitFor(() => expect(fetchSummary).toHaveBeenCalledWith("s-1"));
    rerender(
      <SidePaneGitSection cwd={null} sessionId="s-1" fetchSummary={fetchSummary} />,
    );
    resolveSummary(cleanSummary());
    await waitFor(() => expect(container.firstChild).toBeNull());
  });

  it("does not let an old session response repaint a different session", async () => {
    const pending = new Map<string, (value: GitSummary | null) => void>();
    const fetchSummary = vi.fn().mockImplementation(
      (sessionId: string) => new Promise<GitSummary | null>((resolve) => {
        pending.set(sessionId, resolve);
      }),
    );
    const { rerender } = render(
      <SidePaneGitSection cwd="/tmp/repo" sessionId="s-1" fetchSummary={fetchSummary} />,
    );
    await waitFor(() => expect(pending.has("s-1")).toBe(true));
    rerender(
      <SidePaneGitSection cwd="/tmp/repo" sessionId="s-2" fetchSummary={fetchSummary} />,
    );
    await waitFor(() => expect(pending.has("s-2")).toBe(true));
    pending.get("s-1")!(cleanSummary());
    expect(screen.queryByTestId("side-pane-git")).toBeNull();
    pending.get("s-2")!(cleanSummary());
    expect(await screen.findByTestId("side-pane-git")).toBeTruthy();
  });
});
