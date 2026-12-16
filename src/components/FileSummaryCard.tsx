import { useState } from "react";
import { ChevronRightIcon, FileCodeIcon } from "lucide-react";
import { parseDiffStats } from "../lib/diff";
import { cn } from "./lib/utils";

/**
 * The turn's file summary: one card listing every file the agent's most
 * recent turn touched (derived from the standalone `kind: "diff"` messages
 * — the `tool-call.diff` refs are deliberately NOT summed, that would
 * double-count), with per-file added/removed stats and the totals.
 *
 * COLLAPSIBLE ON PURPOSE. An external harness (agy) attaches a `diff` to every
 * edit it makes, so a turn that touches 20+ files would otherwise print 20+
 * rows at full height at the foot of the transcript. The header carries the
 * count + totals and stays visible; the row list is one click away and capped
 * to a scrollable band when open, so even a 40-file turn cannot push the
 * composer off-screen. The card starts CLOSED for every turn: the per-file
 * diffs are already one click away in each `ToolCallCard`'s own body, and the
 * summary's job is "how much did this turn change", not "show me the patches".
 */
export default function FileSummaryCard({
  diffs,
}: {
  diffs: Array<{ path: string; patch: string }>;
}) {
  // Dedupe by `path` (last wins) BEFORE computing stats: the store re-emits
  // a standalone `diff` message on EVERY `tool_call_update` carrying
  // content, so the same file can appear multiple times in a turn (an
  // agent re-sending its diff) — count each file once (its latest patch).
  const byPath = new Map<string, { path: string; patch: string }>();
  for (const d of diffs) byPath.set(d.path, d);
  const files = [...byPath.values()];

  const stats = files.map((f) => ({ ...f, ...parseDiffStats(f.patch) }));
  const totalAdditions = stats.reduce((sum, f) => sum + f.additions, 0);
  const totalDeletions = stats.reduce((sum, f) => sum + f.deletions, 0);
  const [open, setOpen] = useState(false);

  return (
    <div className="overflow-hidden rounded-xl border border-border bg-card">
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        className="flex h-10 w-full items-center justify-between gap-2 px-2 text-left hover:bg-hover"
      >
        <div className="flex min-w-0 items-center gap-2">
          <FileCodeIcon className="size-4 shrink-0 text-foreground-subtle" />
          <span className="text-ui-base font-medium">
            {files.length === 1
              ? "1 file changed"
              : `${files.length} files changed`}
          </span>
          <span className="text-ui-base tabular-nums text-diff-added">
            +{totalAdditions}
          </span>
          <span className="text-ui-base tabular-nums text-diff-removed">
            −{totalDeletions}
          </span>
        </div>
        <ChevronRightIcon
          aria-hidden
          className={cn(
            "size-4 shrink-0 text-foreground-subtlest transition-transform duration-200 ease-out",
            open ? "rotate-90" : "rotate-0",
          )}
        />
      </button>
      {open && (
        <div className="max-h-64 overflow-y-auto border-t border-border">
          {stats.map((f) => (
            <div key={f.path} className="flex h-8 min-w-0 items-center gap-2 px-2">
              <FileCodeIcon className="size-4 shrink-0 text-foreground-subtle" />
              <span className="flex-1 min-w-0 truncate font-mono text-ui-base">
                {f.path}
              </span>
              <span className="text-ui-base tabular-nums text-diff-added">
                +{f.additions}
              </span>
              <span className="text-ui-base tabular-nums text-diff-removed">
                −{f.deletions}
              </span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}