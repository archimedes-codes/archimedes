import { SquareIcon } from "lucide-react";
import { sessionFieldOf } from "../../lib/sessionLookup";
import { cancelSession } from "../../lib/tauri";
import type { SubagentEntry } from "../../store/subagents";
import { useInteractive } from "../../store/interactive";
import { usePermissions } from "../../store/permissions";
import { useQueuedPrompts } from "../../store/queuedPrompts";
import { useSessions } from "../../store/sessions";
import { agentLabel } from "../../store/subagents";
import { SidebarTrafficLight } from "../SidebarTrafficLight";
import { cn } from "../lib/utils";

/**
 * One nested subagent row displayed directly beneath its parent Session in the
 * sidebar (`- Reviewer`, `- Researcher`). Clicking opens the subagent in the
 * main center workspace so the user can follow its transcript, answer its
 * prompts, stop it, or queue follow-up messages.
 */
export function SubagentSessionRow({
  entry,
  active,
  onSelect,
}: {
  entry: SubagentEntry;
  active: boolean;
  onSelect: (entry: SubagentEntry) => void;
}) {
  const hasInteractiveGate = useInteractive(
    (s) => (s.requests[entry.sessionId]?.length ?? 0) > 0,
  );
  const hasPermissionGate = usePermissions(
    (s) => (s.prompts[entry.sessionId]?.length ?? 0) > 0,
  );
  const waiting = hasInteractiveGate || hasPermissionGate;
  const queuedCount = useQueuedPrompts(
    (s) =>
      s.bySession[entry.sessionId]?.filter((p) => !p.leaving).length ?? 0,
  );

  const storedTitle = useSessions(
    (s) => sessionFieldOf(s, entry.sessionId, "title") ?? null,
  );
  // The tooltip prefers the session's own title (a subagent that set one); the
  // LABEL is the fallback, so an unnamed child reads "Subagent" rather than
  // nothing.
  const label = agentLabel(entry.agentName);
  const tooltip =
    storedTitle && storedTitle.trim() !== "" ? storedTitle : label;

  return (
    <div
      data-testid="subagent-sidebar-row"
      data-subagent-id={entry.sessionId}
      className={cn(
        "m3-morph-pill group relative flex h-7 w-full items-center gap-1.5 rounded-full px-3 text-ui-sm transition-colors",
        active
          ? "bg-m3-secondary-container font-semibold text-m3-on-secondary-container"
          : "text-foreground-subtle hover:bg-surface-hover hover:text-foreground",
      )}
    >
      <button
        type="button"
        onClick={() => onSelect(entry)}
        title={tooltip}
        aria-current={active ? "page" : undefined}
        className="flex min-w-0 flex-1 items-center gap-1.5 text-left outline-none"
      >
        <span className="min-w-0 flex-1 truncate capitalize">
          {label}
        </span>
      </button>
      {/* THE TRAILING GLYPH — moved out of the leading slot so this row's
          traffic-light dot lines up under the parent Session row's, which draws
          its own state at the row's right edge. Both rows now answer "what is
          this doing?" in the same place, and neither pays for it with the
          title's indent. `pr-0.5` puts the 16px glyph's centre on the parent
          row's: the parent's right edge is its `px-2` rail, this row's is `px-2`
          too, and the queued-count badge sits between the glyph and the edge
          when there is one, so the badge (not the glyph) absorbs that width. */}
      <span className="flex size-4 shrink-0 items-center justify-center">
        <SidebarTrafficLight
          indicator={
            waiting || entry.status === "failed"
              ? "attention"
              : entry.status === "running"
                ? "working"
                : "idle"
          }
        />
      </span>
      {queuedCount > 0 && (
        <span
          title={`${queuedCount} queued`}
          className="shrink-0 rounded-full bg-surface px-1.5 py-0.5 font-mono text-[10px] leading-none text-foreground-subtle"
        >
          {queuedCount}
        </span>
      )}
      {entry.status === "running" && (
        <button
          type="button"
          title={`Stop ${label}`}
          aria-label={`Stop ${label}`}
          onClick={(e) => {
            e.stopPropagation();
            void cancelSession(entry.sessionId).catch((err) => {
              console.error("Failed to stop subagent:", err);
            });
          }}
          className="hidden size-5 shrink-0 items-center justify-center rounded text-foreground-subtle hover:bg-surface hover:text-foreground group-hover:flex"
        >
          <SquareIcon className="size-3" />
        </button>
      )}
    </div>
  );
}
