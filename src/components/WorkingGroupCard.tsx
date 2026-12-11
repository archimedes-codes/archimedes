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
import CodemodeCard from "./CodemodeCard";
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

/**
 * The group's elapsed work in whole seconds, or `undefined` when it is not
 * measurable — the segment is then OMITTED, never printed as `0 seconds`.
 *
 * Both ends are read from TOOL-CALL members only, and the span is the earliest
 * member START (`startedAt`, the engine's `tool_started_at` stamped on the
 * announce) to the latest member END. The END is `endedAt ?? at`, and the two
 * paths genuinely read different fields: a LIVE row records the settling frame's
 * arrival in `endedAt`, while a HYDRATED row carries no `endedAt` — the persisted
 * payload is the engine's merged wire frames and a settle frame has no timing key
 * — but its `at` is the row's last flush, which for a settled row is its end.
 * Reading only `at` on the live path is the regression this function's `endedAt`
 * arm exists to undo: `at` is stamped at the ANNOUNCE and the settle's `...prev`
 * spread never re-stamps it, so a group whose calls announce together and run long
 * differences two STARTS. Measured before the arm landed: two calls announced
 * 10 000 and 12 000 with the last settling at 42 000 printed `2 seconds` for a
 * 32-second span, while the code before it printed the frozen wall clock's correct
 * `32 seconds`.
 *
 * The function this replaces differenced two `at` stamps of ANY member: on a
 * hydrated row those are last-flush stamps of DIFFERENT calls, and on a live row
 * they are START stamps — one label, two quantities, neither of them the thing the
 * label names.
 *
 * On the BATCHED path (`applySessionUpdateBatch` in `reducer.ts`) ONE `at` is
 * stamped for the whole batch, so `endedAt` there is the batch drain instant rather
 * than the individual call's settle. Immaterial: the error it introduces is bounded
 * by the flush interval, not by how long the call ran. (This sentence previously
 * claimed the batch stamped `at` while the in-place arm did not. Measured false —
 * both arms leave `at` at the announce and assign it only when the id is unknown.)
 *
 * Why tool-call members only: a `WorkStepMessage` may be an `agent-thought`
 * (`toolGroups.ts`'s `isWorkMessage` admits one), and a thought's `at` is a
 * streamed CHUNK stamp rather than a settle, so including it would let a thought
 * that arrives after the last tool call drag the end forward to a stamp that is
 * no tool's end.
 *
 * Three `undefined` arms, and they are not interchangeable at the call site:
 *   - fewer than two members: nothing to span;
 *   - no member carries a `startedAt`, or no member carries a usable END: a row
 *     written before the field shipped, or an orphan whose announce never
 *     arrived, or a group whose settle never arrived at all;
 *   - a non-finite or non-positive span: a missing timestamp, or a clock that
 *     went backwards. `NaN < 1000` is `false`, so the OLD guard let `NaN`
 *     through and rendered `NaNm NaNs`.
 *
 * A sub-second duration is a REAL duration and is reported as 1 second, not
 * dropped: a fast call that prints nothing reads as a row of a different SHAPE
 * rather than a quick one. (`formatWorkDuration` also floors at 1, so the
 * formatter would floor anyway; the floor is stated here so the function's own
 * contract does not DEPEND on that — if the formatter's floor were ever removed
 * this function would still never return `0`.)
 */
function workSpanSeconds(messages: WorkStepMessage[]): number | undefined {
  if (messages.length < 2) return undefined;
  let startedAt: number | undefined;
  let endedAt: number | undefined;
  for (const m of messages) {
    if (m.kind !== "tool-call") continue;
    if (typeof m.startedAt === "number" && Number.isFinite(m.startedAt) && m.startedAt > 0) {
      if (startedAt === undefined || m.startedAt < startedAt) startedAt = m.startedAt;
    }
    // The END, and the two paths do not read the same field. A LIVE row records the settle's
    // own arrival in `endedAt`; a HYDRATED row has no `endedAt` at all (the persisted payload is
    // the merged wire frames and the settle carries no timing key) but its `at` IS the row's
    // last flush, which for a settled row is its end. `?? at` is therefore the fallback that
    // keeps a reloaded transcript measuring, not a convenience — and it must stay `??` rather
    // than `||`, so a `0` is still refused by the finite/positive guard below.
    const end = m.endedAt ?? m.at;
    if (typeof end === "number" && Number.isFinite(end) && end > 0) {
      if (endedAt === undefined || end > endedAt) endedAt = end;
    }
  }
  if (startedAt === undefined || endedAt === undefined) return undefined;
  const diffMs = endedAt - startedAt;
  if (!Number.isFinite(diffMs) || diffMs <= 0) return undefined;
  return Math.max(1, Math.round(diffMs / 1000));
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
 * - Expanded: renders every member indented under a left border (identical
 *   container rhythm to `ChangesGroupCard`) — a `Reasoning` block for an
 *   `agent-thought`, `CodemodeCard` for a `codemode` row, and `ToolCallCard` for
 *   everything else. The `codemode` branch is not cosmetic: its payload is the
 *   list of calls the script made (`rawOutput.details.calls`, the ONE key per
 *   `docs/features/codemode-transcript-contract.md`), and only `CodemodeCard`
 *   reads it, so the plain path would have dropped the nested rows the moment a
 *   codemode call joined a group.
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

  // RUNNING: the ticking wall clock — a partly-finished group has no end to
  // measure to. SETTLED: the measured work span, and only when there is one;
  // the frozen clock is the fallback for a group whose members carry no
  // `startedAt` (a row written before the engine release, or an orphan).
  //
  // NOTE THE ORDER, because it is the whole fix. The old shape was
  // `liveDurationSec ?? workSpanSeconds(messages)`, which reads as "the live
  // clock, and the measurement if there is no clock" — but `liveDurationSec` is
  // NOT undefined once a group has run: the effect above FREEZES it at
  // `elapsedSecondsSince(firstStartTimeRef)` on the pending→settled edge, i.e.
  // wall clock since the component first rendered. So with `??` in that position
  // a group that ran AND settled in the same process printed the frozen
  // wall-clock figure forever and never reached the measurement — the one case
  // this card is about. The measured span must WIN on the settled arm; the
  // frozen clock is the fallback, not the default.
  const durationSec = anyPending
    ? liveDurationSec
    : (workSpanSeconds(messages) ?? liveDurationSec);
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
            Only the FILES-CHANGED segment is gated on `!anyPending`; the elapsed
            one is not — see the ELAPSED CLOCK comment below, which is where the
            gate actually lives. */}
        <span className="shrink-0 whitespace-nowrap text-foreground-subtlest">
          ·
        </span>
        <span className="shrink-0 whitespace-nowrap text-foreground-subtlest">
          {stepCountLabel(toolMessages.length)}
        </span>
        {/* THE ELAPSED CLOCK — rendered while running AND once settled, and
            nothing gates it on `!anyPending`: the guard is
            `durationSec !== undefined` alone.

            While running the value is the live clock, seeded UNCONDITIONALLY on
            every running entry by THE CLOCK effect above (that is why the very
            first frame already reads its floor rather than no clock at all). Once
            settled it is `workSpanSeconds` — the group's measured work span, from
            its earliest tool `startedAt` to its latest tool `at` — and the frozen
            live clock is only the fallback for a group whose members carry no
            `startedAt`.

            TWO documents used to disagree about this block, so a reader could not
            trust either. The comment above the FACT SEGMENTS claimed "The elapsed
            segment stays gated on `!anyPending` — while a group is running the
            live timer has not been seeded (it is set when the group settles)".
            Both halves were false against the code beneath them: the render has
            no `!anyPending` gate, and the timer IS seeded on every running entry.
            `6ba731d6` ("feat(transcript): the Working header keeps its facts AND
            counts up while running") rewrote this render and left the comment
            behind. This block's own previous text then went stale in turn, saying
            the settled value "is now ticked by the effect above" — true while the
            effect supplied every settled value, false the moment the measured span
            started winning. */}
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
            ) : m.title === "codemode" ? (
              // THE NESTED-CALL CARD, and the reason this branch exists: a
              // codemode row's payload is the list of calls its SCRIPT made
              // (`rawOutput.details.calls` — the ONE key, per
              // `docs/features/codemode-transcript-contract.md`), and only
              // `CodemodeCard` reads it. Rendering this member as a plain
              // `ToolCallCard` dropped that list, which is precisely the detail
              // that makes routing MCP through a script worth doing: which MCP
              // tools the script called. `MessageBubble` dispatches on the same
              // title, so the two paths agree by construction.
              <CodemodeCard
                key={m.id ?? i}
                title={m.title}
                status={m.status}
                rawInput={m.rawInput}
                rawOutput={m.rawOutput}
                isStreaming={isStreaming && i === messages.length - 1}
              />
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
