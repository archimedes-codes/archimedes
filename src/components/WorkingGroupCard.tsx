import { useEffect, useRef, useState } from "react";
import { ChevronRightIcon, WrenchIcon, XCircleIcon } from "lucide-react";
import type { ToolCallMessage, WorkStepMessage } from "../lib/toolGroups";
import { basenameOfPath } from "../lib/paths";
import { editChangeStat, fileSummaries, toolVerb } from "../lib/toolOutput";
import { summarizeToolCallHeader } from "../lib/toolHeaderSummary";
import DiffCount from "./DiffCount";
import { QueuedSummaryContent } from "./QueuedSummaryContent";
import {
  Reasoning,
  ReasoningContent,
  ReasoningTrigger,
  resolveReasoningStreamingSummary,
} from "./Reasoning";
import { TRANSCRIPT_ROW } from "./lib/transcriptRow";
import { cn } from "./lib/utils";
import ToolCallCard from "./ToolCallCard";

const SHELL_TOOLS = new Set(["bash", "powershell", "sudo_exec"]);
const CHANGE_TOOLS = new Set(["write", "edit"]);

function summarizeFileChanges(tools: ToolCallMessage[]): {
  fileCount: number;
  stat: { added: number; removed: number } | undefined;
} {
  const paths = new Set<string>();
  let added = 0;
  let removed = 0;
  for (const m of tools) {
    if (!CHANGE_TOOLS.has(m.title)) continue;
    for (const f of fileSummaries(m.title, m.rawInput)) {
      paths.add(f.path);
    }
    const s = editChangeStat(m.title, m.rawInput);
    if (s) {
      added += s.added;
      removed += s.removed;
    }
  }
  return {
    fileCount: paths.size,
    stat: added > 0 || removed > 0 ? { added, removed } : undefined,
  };
}

function stepCountLabel(n: number): string {
  return `${n} step${n === 1 ? "" : "s"}`;
}

/**
 * Whole seconds since `startedAt`, floored at 1.
 *
 * The floor is the same one `formatWorkDuration` applies, stated here so the
 * clock cannot read `0 seconds` for the first second of a run: a group that has
 * started HAS taken some time, and `0 seconds` reads as "nothing happened"
 * rather than "just now".
 */
function elapsedSecondsSince(startedAt: number): number {
  return Math.max(1, Math.round((Date.now() - startedAt) / 1000));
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

function timestampSpanSeconds(messages: WorkStepMessage[]): number | undefined {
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
  isStreaming = false,
}: {
  messages: WorkStepMessage[];
  isStreaming?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const toolMessages = messages.filter(
    (m): m is ToolCallMessage => m.kind === "tool-call",
  );
  const latest = messages[messages.length - 1];
  const anyPending =
    isStreaming || toolMessages.some((m) => m.status === "pending");
  const allFailed =
    !anyPending &&
    toolMessages.length > 0 &&
    toolMessages.every((m) => m.status === "failed");
  const firstStartTimeRef = useRef<number | null>(
    anyPending ? Date.now() : null,
  );
  const [liveDurationSec, setLiveDurationSec] = useState<number | undefined>(
    undefined,
  );

  // THE CLOCK. Seeded when the group starts running, ticked ONCE A SECOND while
  // it runs, and frozen at its final value when it settles.
  //
  // It used to render only once settled — the effect below computed the elapsed
  // span on the pending→settled edge and stored it, so a RUNNING row showed
  // `Working · 3 steps` with no time at all, which is the one moment the clock is
  // worth having. The header now renders `durationSec` while running too.
  //
  // ONE interval per running group, torn down on every edge: the effect returns
  // its cleanup, so a group that settles clears its own timer rather than
  // leaving N orphaned intervals across a long transcript. A transcript row that
  // re-renders on every streamed chunk must not stack timers.
  useEffect(() => {
    if (!anyPending) {
      // Settle: freeze the FINAL elapsed value, and clear whatever was ticking.
      if (firstStartTimeRef.current !== null) {
        setLiveDurationSec(elapsedSecondsSince(firstStartTimeRef.current));
      }
      return;
    }
    if (firstStartTimeRef.current === null) {
      firstStartTimeRef.current = Date.now();
    }
    // Seed the state on EVERY running entry, not only inside the null guard
    // above. `firstStartTimeRef` is initialised DURING RENDER
    // (`anyPending ? Date.now() : null`), so on the first render of a running
    // group it is ALREADY non-null and the guard never fires — leaving
    // `liveDurationSec` undefined and the clock invisible until the first tick a
    // second later. Setting it unconditionally is what makes the first frame
    // read its floor instead of showing no clock at all.
    setLiveDurationSec(elapsedSecondsSince(firstStartTimeRef.current));
    const id = setInterval(() => {
      const startedAt = firstStartTimeRef.current;
      if (startedAt !== null) {
        setLiveDurationSec(elapsedSecondsSince(startedAt));
      }
    }, 1_000);
    return () => clearInterval(id);
  }, [anyPending]);

  const durationSec = liveDurationSec ?? timestampSpanSeconds(messages);
  const fileChanges = summarizeFileChanges(toolMessages);
  const latestStep =
    anyPending && !open && latest
      ? latest.kind === "tool-call"
        ? {
            key: `tool-step:${latest.id}`,
            ...summarizeLatestStep(latest),
            refresh: `${latest.status}`,
          }
        : {
            key: `thought-step:${latest.messageId}`,
            verb: "Thinking",
            detail: resolveReasoningStreamingSummary(latest.text)?.text,
            isMono: false,
            refresh: latest.text,
          }
      : null;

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
        {allFailed && (
          <XCircleIcon
            className="size-4 shrink-0 text-destructive"
            aria-label="All steps failed"
          />
        )}
        {/* THE FACT SEGMENTS — count, elapsed, files changed. They come FIRST and
            are independent of the inline latest-step line, so a RUNNING group
            reads `Working · 3 steps · Ran: pnpm test` rather than choosing one or
            the other: the count is how far into a long run you are, and dropping
            it to make room for the prose was the wrong trade.
            The elapsed segment stays gated on `!anyPending` — while a group is
            running the live timer has not been seeded (it is set when the group
            settles), so a running row would print the span of START times, which
            is not elapsed time. See `timestampSpanSeconds`. */}
        <span className="shrink-0 whitespace-nowrap text-foreground-subtlest">
          ·
        </span>
        <span className="shrink-0 whitespace-nowrap text-foreground-subtlest">
          {stepCountLabel(toolMessages.length)}
        </span>
        {/* THE ELAPSED CLOCK — rendered while running AND once settled. It was
            gated on `!anyPending`, which hid it during the run; the value itself
            is now ticked by the effect above, so a running row counts up. */}
        {durationSec !== undefined && (
          <>
            <span className="shrink-0 text-foreground-subtlest">·</span>
            <span className="shrink-0 whitespace-nowrap text-foreground-subtlest">
              {formatWorkDuration(durationSec)}
            </span>
          </>
        )}
        {!anyPending && fileChanges.fileCount > 0 && (
          <>
            <span className="shrink-0 text-foreground-subtlest">·</span>
            <span className="shrink-0 whitespace-nowrap text-foreground-subtlest">
              {fileChanges.fileCount} file
              {fileChanges.fileCount === 1 ? "" : "s"} changed
            </span>
            {fileChanges.stat && <DiffCount stat={fileChanges.stat} />}
          </>
        )}
        {/* THE INLINE LATEST STEP — appended after the facts, and the only
            `flex-1` element in the row, so it is what truncates. Prose last is
            deliberate: a long command should lose its tail, never the count. */}
        {latestStep && latest ? (
          <>
            <span className="shrink-0 text-foreground-subtlest">·</span>
            <span
              className="min-w-0 flex-1 overflow-hidden whitespace-nowrap"
              data-working-latest="true"
            >
              <QueuedSummaryContent
                contentKey={latestStep.key}
                contentRefreshVersion={`${latestStep.refresh}:${latestStep.detail ?? ""}`}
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
        ) : null}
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
          {messages.map((m, i) =>
            m.kind === "agent-thought" ? (
              <Reasoning
                key={`thought:${m.messageId}:${i}`}
                isStreaming={isStreaming && i === messages.length - 1}
                autoCollapseKey={
                  isStreaming && i === messages.length - 1 ? null : "complete"
                }
              >
                <ReasoningTrigger streamingText={m.text} />
                <ReasoningContent>{m.text}</ReasoningContent>
              </Reasoning>
            ) : (
              <ToolCallCard
                key={m.id ?? i}
                title={m.title}
                status={m.status}
                diff={m.diff}
                rawInput={m.rawInput}
                rawOutput={m.rawOutput}
              />
            ),
          )}
        </div>
      )}
    </div>
  );
}
