import { useCallback, useEffect, useRef, useState } from "react";
import { GitBranchIcon, GitForkIcon, RefreshCwIcon } from "lucide-react";
import { getGitSummary, type GitSummary } from "../lib/tauri";
import { MutedCaption } from "./MutedCaption";
import { useSessions } from "../store/sessions";
import { Button } from "./ui/button";
import { cn } from "./lib/utils";

export interface SidePaneGitSectionProps {
  cwd: string | null | undefined;
  sessionId: string | null;
  /** Test seam: defaults to `getGitSummary` from `@/lib/tauri`. */
  fetchSummary?: (spacePath: string) => Promise<GitSummary | null>;
}

/**
 * Compact git status summary for the right-hand inspector (`SidePane`):
 * - Current branch name, plus a `worktree` badge when the Space is a linked git worktree.
 * - Total line delta (`+N -M`) across staged + unstaged changes.
 * - Staged, modified (unstaged), and untracked breakdown when non-zero.
 *
 * Renders `null` when `cwd` is absent, not a git repo, or outside a Tauri webview.
 */
export function SidePaneGitSection({
  cwd,
  sessionId,
  fetchSummary = getGitSummary,
}: SidePaneGitSectionProps) {
  const [summary, setSummary] = useState<GitSummary | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const inTurn = useSessions((s) =>
    sessionId ? Boolean(s.inTurn[sessionId]) : false,
  );
  const prevInTurnRef = useRef(inTurn);
  const requestIdRef = useRef(0);

  const load = useCallback(async () => {
    if (!cwd) {
      setSummary(null);
      return;
    }
    const id = ++requestIdRef.current;
    setRefreshing(true);
    try {
      const result = await fetchSummary(cwd);
      if (requestIdRef.current === id) {
        setSummary(result);
      }
    } catch {
      if (requestIdRef.current === id) {
        setSummary(null);
      }
    } finally {
      if (requestIdRef.current === id) {
        setRefreshing(false);
      }
    }
  }, [cwd, fetchSummary]);

  // Initial load and reload whenever `cwd` changes.
  useEffect(() => {
    void load();
  }, [load]);

  // Refresh when an agent turn completes (likely edited files).
  useEffect(() => {
    const wasInTurn = prevInTurnRef.current;
    prevInTurnRef.current = inTurn;
    if (wasInTurn && !inTurn) {
      void load();
    }
  }, [inTurn, load]);

  // Refresh on window focus so external git operations stay fresh.
  useEffect(() => {
    if (!cwd) return;
    const onFocus = () => {
      void load();
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [cwd, load]);

  if (!summary) return null;

  const totalAdditions = summary.staged.additions + summary.unstaged.additions;
  const totalDeletions = summary.staged.deletions + summary.unstaged.deletions;
  const hasAnyChanges =
    summary.staged.files > 0 ||
    summary.unstaged.files > 0 ||
    summary.untracked > 0;

  return (
    <div
      data-testid="side-pane-git"
      className="flex flex-col gap-1.5 rounded-2xl border border-card-border bg-panel/70 px-3 py-2.5"
    >
      <div className="flex min-w-0 items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-1.5">
          {summary.isWorktree ? (
            <GitForkIcon
              className="size-3.5 shrink-0 text-primary"
              aria-hidden="true"
            />
          ) : (
            <GitBranchIcon
              className="size-3.5 shrink-0 text-foreground-subtle"
              aria-hidden="true"
            />
          )}
          <span
            data-testid="side-pane-git-branch"
            title={
              summary.isWorktree && summary.worktreeName
                ? `${summary.branch} (worktree: ${summary.worktreeName})`
                : summary.branch
            }
            className="min-w-0 truncate font-mono text-ui-sm font-medium text-foreground"
          >
            {summary.branch}
          </span>
          {summary.isWorktree && (
            <span
              data-testid="side-pane-git-worktree-badge"
              title={summary.worktreeName ?? "Git worktree"}
              className="shrink-0 rounded-full bg-m3-primary-container px-2 py-0.5 text-ui-xs font-medium text-m3-on-primary-container"
            >
              worktree
            </span>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {totalAdditions > 0 || totalDeletions > 0 ? (
            <span
              data-testid="side-pane-git-totals"
              className="flex items-center gap-1 font-mono text-ui-sm font-medium tabular-nums"
            >
              <span className="text-success">+{totalAdditions}</span>
              <span className="text-destructive">-{totalDeletions}</span>
            </span>
          ) : !hasAnyChanges ? (
            <MutedCaption>Clean</MutedCaption>
          ) : null}
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label="Refresh git status"
            title="Refresh git status"
            className="text-foreground-subtlest hover:bg-surface-hover hover:text-foreground"
            onClick={() => void load()}
          >
            <RefreshCwIcon
              className={cn("size-3", refreshing && "animate-spin")}
            />
          </Button>
        </div>
      </div>

      {hasAnyChanges && (
        <div
          data-testid="side-pane-git-breakdown"
          className="flex flex-wrap items-center gap-x-2.5 gap-y-0.5 text-ui-xs text-foreground-subtle tabular-nums"
        >
          {summary.staged.files > 0 && (
            <span>
              Staged {summary.staged.files}{" "}
              <span className="font-mono text-success">
                +{summary.staged.additions}
              </span>{" "}
              <span className="font-mono text-destructive">
                -{summary.staged.deletions}
              </span>
            </span>
          )}
          {summary.unstaged.files > 0 && (
            <span>
              Unstaged {summary.unstaged.files}{" "}
              <span className="font-mono text-success">
                +{summary.unstaged.additions}
              </span>{" "}
              <span className="font-mono text-destructive">
                -{summary.unstaged.deletions}
              </span>
            </span>
          )}
          {summary.untracked > 0 && <span>{summary.untracked} untracked</span>}
        </div>
      )}
    </div>
  );
}
