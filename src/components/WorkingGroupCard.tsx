import { useEffect, useRef, useState } from "react";
import { ChevronRightIcon, WrenchIcon, XCircleIcon } from "lucide-react";
import type { ToolCallMessage } from "../lib/toolGroups";
import { basenameOfPath } from "../lib/paths";
import { fileSummaries, toolVerb } from "../lib/toolOutput";
import { summarizeToolCallHeader } from "../lib/toolHeaderSummary";
import { QueuedSummaryContent } from "./QueuedSummaryContent";
import { TRANSCRIPT_ROW } from "./lib/transcriptRow";
import { cn } from "./lib/utils";
import ToolCallCard from "./ToolCallCard";

const SHELL_TOOLS = new Set(["bash", "powershell", "sudo_exec"]);

function stepCountLabel(n: number): string {
  return `${n} step${n === 1 ? "" : "s"}`;
}

export function formatWorkDuration(seconds: number): string {
  const s = Math.max(1, Math.round(seconds));
  if (s < 60) {
    return `${s} second${s === 1 ? "" : "s"}`;
  }
  const mins = Math.floor(s / 60);
  const rem = s % 60;
  if (rem === 0) {
    return `${mins} minute${mins === 1 ? "" : "s"}`;
  }
  return `${mins}m ${rem}s`;
}

function timestampSpanSeconds(messages: ToolCallMessage[]): number | undefined {
  if (messages.length < 2) return undefined;
  const firstAt = messages[0].at;
  const lastAt = messages[messages.length - 1].at;
  const diffMs = lastAt - firstAt;
  if (diffMs < 1000) return undefined;
  return Math.round(diffMs / 1000);
}

function summarizeLatestStep(msg: ToolCallMessage): {
  verb: string;
  detail: string | undefined;
  isMono: boolean;
} {
  const verb = toolVerb(msg.title, msg.status) ?? msg.title;
  const files = fileSummaries(msg.title, msg.rawInput);
  if (files.length > 0) {
    return { verb, detail: basenameOfPath(files[0].path), isMono: false };
  }
  const isShell = SHELL_TOOLS.has(msg.title);
  if (isShell && typeof msg.rawInput === "object" && msg.rawInput !== null) {
    const command = (msg.rawInput as Record<string, unknown>).command;
    if (typeof command === "string" && command !== "") {
      return { verb, detail: command, isMono: true };
    }
  }
  const summary = summarizeToolCallHeader(
    msg.title,
    msg.rawInput,
    msg.rawOutput,
  );
  return { verb, detail: summary, isMono: false };
}

/**
 * A `Working` / `Worked` group card: ≥2 consecutive non-special tool calls
 * folded into one collapsible transcript row.
 *
 * - While any member is `pending`: shows shimmering `Working` + `·` + the
 *   latest tool call rolling inline via `QueuedSummaryContent` (mirrors
 *   `ReasoningTrigger`'s streaming summary line). When expanded while running,
 *   shows `Working · N steps` so the latest row is not duplicated right above
 *   the list.
 * - Once all members settle: shows `Worked · N steps` (hiding the inline tool
 *   line, matching `Thought · N seconds`).
 * - Expanded: renders every member `ToolCallCard` indented under a left border
 *   (identical container rhythm to `ChangesGroupCard`).
 */
export default function WorkingGroupCard({
  messages,
}: {
  messages: ToolCallMessage[];
}) {
  const [open, setOpen] = useState(false);
  const anyPending = messages.some((m) => m.status === "pending");
  const anyFailed = messages.some((m) => m.status === "failed");
  const startTimeRef = useRef<number | null>(anyPending ? Date.now() : null);
  const [liveDurationSec, setLiveDurationSec] = useState<number | undefined>(
    undefined,
  );

  useEffect(() => {
    if (anyPending) {
      if (startTimeRef.current === null) {
        startTimeRef.current = Date.now();
      }
      return;
    }
    if (startTimeRef.current !== null) {
      const elapsedSec = Math.max(
        1,
        Math.round((Date.now() - startTimeRef.current) / 1000),
      );
      setLiveDurationSec(elapsedSec);
      startTimeRef.current = null;
    }
  }, [anyPending]);

  const durationSec = liveDurationSec ?? timestampSpanSeconds(messages);
  const latest = messages[messages.length - 1];
  const latestStep =
    anyPending && !open && latest ? summarizeLatestStep(latest) : null;

  return (
    <div className="flex w-full flex-col" data-working-group-row="">
      {/* Stays a raw <button> for the same ADR 0062 / `transcriptRow.test.tsx`
          no-`bg-*` reason as `ChangesGroupCard` and `ToolCallCardHeader`. */}
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        className={cn("group/tool-summary", TRANSCRIPT_ROW)}
      >
        <WrenchIcon className="size-4 shrink-0 text-row-icon" />
        <span
          className={cn(
            "shrink-0 whitespace-nowrap font-medium",
            anyPending ? "animated-gradient-text" : "text-row-verb",
          )}
        >
          {anyPending ? "Working" : "Worked"}
        </span>
        {anyFailed && (
          <XCircleIcon
            className="size-4 shrink-0 text-destructive"
            aria-label="Some steps failed"
          />
        )}
        {latestStep && latest ? (
          <>
            <span className="shrink-0 text-foreground-subtlest">·</span>
            <span
              className="min-w-0 flex-1 overflow-hidden whitespace-nowrap"
              data-working-latest="true"
            >
              <QueuedSummaryContent
                contentKey={`tool-step:${latest.id}`}
                contentRefreshVersion={`${latest.status}:${latestStep.detail ?? ""}`}
                primaryText={
                  <span className="inline-flex min-w-0 max-w-full items-center gap-1.5 overflow-hidden text-ui-sm">
                    <span className="shrink-0 text-foreground-subtle">
                      {latestStep.verb}
                    </span>
                    {latestStep.detail && (
                      <span
                        className={cn(
                          "min-w-0 truncate text-foreground-subtlest",
                          latestStep.isMono && "font-mono",
                        )}
                      >
                        {latestStep.detail}
                      </span>
                    )}
                  </span>
                }
                enabled
              />
            </span>
          </>
        ) : (
          <>
            <span className="shrink-0 text-foreground-subtlest">·</span>
            <span className="shrink-0 whitespace-nowrap text-foreground-subtlest">
              {stepCountLabel(messages.length)}
            </span>
            {!anyPending && durationSec !== undefined && (
              <>
                <span className="shrink-0 text-foreground-subtlest">·</span>
                <span className="shrink-0 whitespace-nowrap text-foreground-subtlest">
                  {formatWorkDuration(durationSec)}
                </span>
              </>
            )}
          </>
        )}
        <ChevronRightIcon
          aria-hidden
          className={cn(
            "size-4 shrink-0 text-foreground-subtlest transition-transform duration-200 ease-out",
            open
              ? "rotate-90 opacity-100"
              : "rotate-0 opacity-0 group-hover/tool-summary:opacity-100",
          )}
        />
      </button>
      {open && (
        <div className="ml-2 mt-1 space-y-2 border-l border-border pl-3.5">
          {messages.map((m, i) => (
            <ToolCallCard
              key={m.id ?? i}
              title={m.title}
              status={m.status}
              diff={m.diff}
              rawInput={m.rawInput}
              rawOutput={m.rawOutput}
            />
          ))}
        </div>
      )}
    </div>
  );
}
