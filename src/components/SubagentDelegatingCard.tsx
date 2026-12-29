import { Fragment, useEffect, useState } from "react";
import { ArrowUpRightIcon } from "lucide-react";
import { useSubagents, type SubagentEntry } from "../store/subagents";
import { useModelCatalog } from "../store/modelCatalog";
import { useSubagentSelection } from "../store/subagentSelection";
import { useInteractive } from "../store/interactive";
import { useSessions, type ToolCallUiStatus } from "../store/sessions";
import {
  cleanModelName,
  extractThinkingFromModel,
  formatDuration,
  getModelContextWindow,
  type ContextWindowCatalogEntry,
} from "../lib/toolOutput";
import {
  currentTool,
  extractFinalOutputText,
  extractTargetInfo,
  getActivityDisplay,
  unmatchedAgentTooltip,
} from "../lib/subagentActivity";

type SubagentTargetInfo = ReturnType<typeof extractTargetInfo>;
type SubagentProgress = SubagentTargetInfo["progressList"][number];
type SubagentResult = SubagentTargetInfo["resultsList"][number];
import { StatusIcon } from "./SubagentStatusIcon";
import { AgentMarkdown } from "./AgentMarkdown";
import { MessageActionFooter } from "./chat/MessageActionFooter";
import { MutedCaption } from "./MutedCaption";
import { moneyOf } from "./SessionCostLine";
import { cn } from "./lib/utils";
import { Button } from "./ui/button";
import { ToolCallCardHeader } from "./ToolCallCardHeader";
import { DelegatingRecentSteps } from "./DelegatingRecentSteps";
import { CollapsibleRail } from "./CollapsibleRail";

/**
 * C7: the subagent transcript link / multi-row directory row is a
 * `<Button variant="ghost" size="default">`.
 */
const DIRECTORY_ROW_WALL =
  "border-0 h-auto justify-start whitespace-normal select-auto transition-none text-[length:inherit]";

/** Segment 1 of the collapsed header's aggregate. Bounded so a long agent name
 *  cannot push the informative chips behind it out of view. */
const AGENT_NAME_BUDGET = 24;

interface SubagentCostSnapshot {
  tokens?: number;
  inputTokens?: number;
  outputTokens?: number;
  cost?: number | null;
  costUsd?: number | null;
  percent?: number;
  contextPercent?: number;
}

interface SubagentRowDescriptor {
  key: string;
  sessionId: string | undefined;
  agentName: string;
  task: string;
  status: "running" | "completed" | "failed";
  rawModel: string | undefined;
  model: string | undefined;
  thinkingLevel: string | undefined;
  error: string | undefined;
  reason: SubagentEntry["reason"];
  nameResolution: SubagentEntry["nameResolution"];
  progress: SubagentProgress | undefined;
  result: SubagentResult | undefined;
  storeEntry: SubagentEntry | undefined;
  finalMessage: string | undefined;
}

/** Strip the leading `provider/` prefix for compact display in the header. */
function displayModelName(model: string): string {
  const slash = model.indexOf("/");
  return slash >= 0 ? model.slice(slash + 1) : model;
}

/** The child's elapsed span in ms, shared across header and expanded views. */
function childDurationMs(row: SubagentRowDescriptor, now: number): number | undefined {
  const { storeEntry, progress, result } = row;
  return row.status === "running"
    ? storeEntry?.startedAt
      ? now - storeEntry.startedAt
      : progress?.durationMs
    : (result?.progressSummary?.durationMs ??
      storeEntry?.metrics?.durationMs ??
      (storeEntry?.endedAt && storeEntry?.startedAt
        ? storeEntry.endedAt - storeEntry.startedAt
        : undefined));
}

/**
 * Derive reported context percentage and cost for one subagent row.
 *
 * Precedence preserves issue #107 (a live `interactiveCost` carrying `null` is
 * an explicit "unpriced" report and suppresses closed metrics cost) and issue
 * #85 (context window prefers the live model catalog over the fallback table).
 */
function deriveSubagentMetrics(
  row: SubagentRowDescriptor,
  interactiveCost: SubagentCostSnapshot | undefined,
  sessionContextUsage: { used: number; window: number } | undefined,
  catalog: readonly ContextWindowCatalogEntry[],
): { contextPercent: number | undefined; cost: number | null | undefined } {
  const { progress, result, storeEntry } = row;

  const explicitTokens =
    progress?.tokens ??
    (interactiveCost &&
    (interactiveCost.inputTokens !== undefined ||
      interactiveCost.outputTokens !== undefined ||
      interactiveCost.tokens !== undefined)
      ? (interactiveCost.tokens ??
        (interactiveCost.inputTokens ?? 0) +
          (interactiveCost.outputTokens ?? 0))
      : undefined) ??
    (result?.usage
      ? (result.usage.input ?? 0) + (result.usage.output ?? 0)
      : undefined) ??
    result?.progressSummary?.tokens ??
    (storeEntry?.metrics &&
    (storeEntry.metrics.inputTokens > 0 || storeEntry.metrics.outputTokens > 0)
      ? storeEntry.metrics.inputTokens + storeEntry.metrics.outputTokens
      : undefined);

  const tokens =
    explicitTokens && explicitTokens > 0 ? explicitTokens : undefined;
  const modelContextWindow = getModelContextWindow(
    row.model ?? row.rawModel,
    catalog,
  );
  const calculatedPct =
    tokens && modelContextWindow > 0
      ? (tokens / modelContextWindow) * 100
      : undefined;

  const sessionContextPct =
    sessionContextUsage && sessionContextUsage.window > 0
      ? Math.min(100, (sessionContextUsage.used / sessionContextUsage.window) * 100)
      : undefined;

  const contextPercent =
    progress?.percent ??
    progress?.contextPercent ??
    sessionContextPct ??
    interactiveCost?.percent ??
    interactiveCost?.contextPercent ??
    calculatedPct;

  // Live `null` is a REPORT, not a gap (issue #107).
  const liveCost =
    interactiveCost !== undefined
      ? interactiveCost.costUsd !== undefined
        ? interactiveCost.costUsd
        : (interactiveCost.cost ?? null)
      : undefined;
  const cost =
    progress?.cost ??
    liveCost ??
    (liveCost === undefined
      ? (result?.usage?.cost ?? storeEntry?.metrics?.cost)
      : undefined);

  return { contextPercent, cost };
}

/**
 * One subagent's expanded body inside `SubagentDelegatingCard`'s `Working`-style
 * left-bordered rail.
 *
 * Subscribes ONLY to its own child `sessionId`'s messages (never to the whole
 * `useSessions((s) => s.messages)` map), so parent-session token streaming does
 * not re-render subagent rows.
 */
function SubagentRow({
  row,
  now,
  toolCallAt,
  multiRow,
  onSelect,
}: {
  row: SubagentRowDescriptor;
  now: number;
  toolCallAt?: number;
  multiRow: boolean;
  onSelect: (sessionId: string) => void;
}) {
  const sessionMessages = useSessions((s) =>
    row.sessionId ? s.messages[row.sessionId] : undefined,
  );

  const { progress, result, storeEntry } = row;
  const isRunning = row.status === "running";
  const hasWorkSteps = Boolean(
    isRunning &&
      sessionMessages?.some(
        (m) =>
          m.kind === "agent-thought" ||
          (m.kind === "tool-call" && m.title !== "subagent"),
      ),
  );

  const activity = getActivityDisplay(
    {
      status: row.status,
      error: row.error,
      reason: row.reason,
      progress,
      result,
      finalMessage: row.finalMessage,
    },
    sessionMessages,
    now,
  );

  const lastChildAgentTextAt = (() => {
    if (!sessionMessages) return undefined;
    for (let i = sessionMessages.length - 1; i >= 0; i--) {
      const m = sessionMessages[i];
      if (m.kind === "agent-text" && m.text.trim() !== "") {
        return m.at;
      }
    }
    return undefined;
  })();
  const finalMessageAt =
    lastChildAgentTextAt ??
    storeEntry?.endedAt ??
    toolCallAt ??
    storeEntry?.startedAt;

  const isFailed = row.status === "failed" || Boolean(row.error || row.reason);
  const showActivityLine =
    activity && !activity.isFinalMessage && (!hasWorkSteps || isFailed);

  const openTranscriptButton =
    !multiRow && row.sessionId ? (
      <Button
        type="button"
        variant="ghost"
        size="default"
        onClick={() => row.sessionId && onSelect(row.sessionId)}
        aria-label={`Open ${row.agentName} transcript`}
        className={cn(
          DIRECTORY_ROW_WALL,
          "inline-flex self-start items-center gap-1 px-0 py-0 text-ui-xs leading-none text-foreground-subtle hover:bg-transparent hover:text-foreground focus-visible:outline-none focus-visible:ring-0",
        )}
      >
        <ArrowUpRightIcon className="size-3 shrink-0" aria-hidden />
        <span>Open full transcript</span>
      </Button>
    ) : null;

  return (
    <div className="flex w-full flex-col gap-2">
      {multiRow && (
        <Button
          type="button"
          variant="ghost"
          size="default"
          onClick={() => row.sessionId && onSelect(row.sessionId)}
          aria-label={`Open ${row.agentName} transcript`}
          className={cn(
            DIRECTORY_ROW_WALL,
            "flex w-full items-center gap-2 px-0 py-0 text-left hover:bg-transparent focus-visible:outline-none focus-visible:ring-0",
          )}
        >
          <span className="shrink-0">
            <StatusIcon status={row.status} />
          </span>
          <span className="shrink-0 font-medium text-ui-base text-foreground">
            {row.agentName}
          </span>
          {row.task && (
            <>
              <span className="shrink-0 text-ui-base text-foreground-subtlest">·</span>
              <span className="min-w-0 truncate text-ui-base text-foreground-subtle">
                {row.task}
              </span>
            </>
          )}
        </Button>
      )}
      {row.nameResolution === "unmatched" && (
        <MutedCaption
          as="div"
          className="text-warning"
          title={unmatchedAgentTooltip(row.agentName)}
        >
          no matching Agent
        </MutedCaption>
      )}
      {isRunning && (
        <DelegatingRecentSteps
          messages={sessionMessages}
          isStreaming
        />
      )}
      {showActivityLine && (
        <p className={cn("truncate text-ui-sm", activity.colorClass)}>
          {activity.glyph && <span className="mr-1">{activity.glyph}</span>}
          <span>{activity.text}</span>
          {activity.duration && (
            <span className="opacity-75">{activity.duration}</span>
          )}
        </p>
      )}
      {activity?.isFinalMessage && (
        <div>
          <div
            data-testid="subagent-final-message"
            className="w-fit max-w-full rounded-[20px] bg-composer px-4 py-2.5 text-ui-base text-foreground"
          >
            <AgentMarkdown text={activity.text} />
          </div>
          <MessageActionFooter
            text={activity.text}
            at={finalMessageAt}
            className="mt-1.5 pl-3"
          >
            {openTranscriptButton && (
              <>
                <span
                  aria-hidden
                  className="text-ui-xs leading-none text-foreground-subtlest"
                >
                  ·
                </span>
                {openTranscriptButton}
              </>
            )}
          </MessageActionFooter>
        </div>
      )}
      {!activity?.isFinalMessage && openTranscriptButton}
    </div>
  );
}

/**
 * The `subagent` tool's card (the "Delegating" card): `ToolCallCardHeader`
 * with dot-separated status chips, expanding into a `WorkingGroupCard`-style
 * left-bordered scrollable list of the subagent's work steps.
 */
export default function SubagentDelegatingCard({
  title,
  status,
  rawInput,
  rawOutput,
  sessionId,
  at,
}: {
  title: string;
  status: ToolCallUiStatus;
  rawInput?: unknown;
  rawOutput?: unknown;
  sessionId: string;
  at?: number;
}) {
  const entries = useSubagents((s) => s.entries);
  const select = useSubagentSelection((s) => s.select);
  const [open, setOpen] = useState(false);
  const [now, setNow] = useState(() => Date.now());

  const { targetTasks, targetSessionIds, inputItems, progressList, resultsList } =
    extractTargetInfo(rawInput, rawOutput);

  const allSessionEntries = Object.values(entries).filter(
    (e) => e.parentSessionId === sessionId,
  );

  const hasSpecificTargets = targetTasks.length > 0 || targetSessionIds.length > 0;

  const matchingStoreEntries = hasSpecificTargets
    ? allSessionEntries.filter(
        (e) =>
          targetSessionIds.includes(e.sessionId) ||
          targetTasks.includes(e.task),
      )
    : allSessionEntries;

  const taskKeys: string[] = [];
  if (inputItems.length > 0) {
    for (const item of inputItems) {
      if (item.task && !taskKeys.includes(item.task)) taskKeys.push(item.task);
    }
  }
  for (const p of progressList) {
    if (p.task && !taskKeys.includes(p.task)) taskKeys.push(p.task);
  }
  for (const r of resultsList) {
    if (r.task && !taskKeys.includes(r.task)) taskKeys.push(r.task);
  }
  for (const e of matchingStoreEntries) {
    if (e.task && !taskKeys.includes(e.task)) taskKeys.push(e.task);
  }

  const rawInputObj =
    typeof rawInput === "object" && rawInput !== null
      ? (rawInput as Record<string, unknown>)
      : undefined;

  const entryForTask = (taskKey: string): SubagentEntry | undefined =>
    matchingStoreEntries.find(
      (e) =>
        e.task === taskKey ||
        (e.sessionId &&
          resultsList.some(
            (r) => r.task === taskKey && r.childSessionId === e.sessionId,
          )),
    );

  const rowSources: Array<{ task: string; entry?: SubagentEntry }> = taskKeys.map(
    (task) => ({
      task,
      entry: entryForTask(task),
    }),
  );
  const claimedSessionIds = new Set(
    rowSources
      .map((source) => source.entry?.sessionId)
      .filter((id): id is string => Boolean(id)),
  );
  for (const e of matchingStoreEntries) {
    if (e.task) continue;
    if (e.sessionId && claimedSessionIds.has(e.sessionId)) continue;
    rowSources.push({ task: "", entry: e });
  }

  const singleRowFinalMessage =
    rowSources.length === 1 ? extractFinalOutputText(rawOutput) : undefined;

  const rows: SubagentRowDescriptor[] = rowSources.map((source, idx) => {
    const taskKey = source.task;
    const storeEntry = source.entry;
    const progress =
      taskKey === "" ? undefined : progressList.find((p) => p.task === taskKey);
    const result = resultsList.find(
      (r) =>
        (taskKey !== "" && r.task === taskKey) ||
        (storeEntry !== undefined && r.childSessionId === storeEntry.sessionId),
    );
    const rawInputItem =
      taskKey === "" ? undefined : inputItems.find((i) => i.task === taskKey);

    const resolvedSessionId = storeEntry?.sessionId ?? result?.childSessionId;
    const agentCandidate =
      (progress?.agent && progress.agent.trim()) ||
      (result?.agent && result.agent.trim()) ||
      (storeEntry?.agentName && storeEntry.agentName.trim()) ||
      (rawInputItem?.agent && rawInputItem.agent.trim()) ||
      (typeof rawInputObj?.agent === "string" && rawInputObj.agent.trim());
    const agentName = agentCandidate || "subagent";

    const subStatus: "running" | "completed" | "failed" =
      result?.exitCode !== undefined
        ? result.exitCode === 0
          ? "completed"
          : "failed"
        : (storeEntry?.status ??
          progress?.status ??
          (status === "completed" ? "completed" : "running"));

    const rawModel =
      progress?.model ??
      result?.model ??
      storeEntry?.model ??
      rawInputItem?.model ??
      (typeof rawInputObj?.model === "string" ? rawInputObj.model : undefined);

    const thinkingLevel =
      storeEntry?.thinkingLevel ??
      rawInputItem?.thinking ??
      (typeof rawInputObj?.thinking === "string"
        ? rawInputObj.thinking
        : undefined) ??
      extractThinkingFromModel(rawModel);

    return {
      key: resolvedSessionId ?? `${taskKey || "entry"}-${idx}`,
      sessionId: resolvedSessionId,
      agentName,
      task: taskKey,
      status: subStatus,
      rawModel,
      model: cleanModelName(rawModel),
      thinkingLevel,
      error: storeEntry?.error ?? result?.error ?? progress?.error,
      reason: storeEntry?.reason,
      nameResolution: storeEntry?.nameResolution,
      progress,
      result,
      storeEntry,
      finalMessage: singleRowFinalMessage,
    };
  });

  const hasRunning =
    status === "pending" || rows.some((r) => r.status === "running");

  useEffect(() => {
    if (!hasRunning) return;
    const interval = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(interval);
  }, [hasRunning]);

  // ── THE COLLAPSED HEADER'S CHIPS ───────────────────────────────────────────
  // `Delegating · name · model:reasoning · context% · cost · total_time · todo · current_tool · current_tool_time`
  const soleRow = rows.length === 1 ? rows[0] : undefined;
  const summaryRow = soleRow?.sessionId ? soleRow : undefined;
  const summaryKey = summaryRow?.sessionId;

  const board = useInteractive((s) =>
    summaryKey ? s.todos[summaryKey] : undefined,
  );
  const isRunningChild = summaryRow?.status === "running";
  const childMessages = useSessions((s) =>
    summaryKey && isRunningChild ? s.messages[summaryKey] : undefined,
  );
  const sessionContextUsage = useSessions((s) =>
    summaryKey ? s.contextUsage[summaryKey] : undefined,
  );
  const catalog = useModelCatalog((s) => s.models);
  const interactiveCost = useInteractive((s) =>
    summaryKey
      ? (s.cost[summaryKey] as SubagentCostSnapshot | undefined)
      : undefined,
  );

  const headerTool = isRunningChild ? currentTool(childMessages) : undefined;
  const headerDurationMs = summaryRow
    ? childDurationMs(summaryRow, now)
    : undefined;
  const { contextPercent: headerContextPercent, cost: headerCost } = summaryRow
    ? deriveSubagentMetrics(
        summaryRow,
        interactiveCost,
        sessionContextUsage,
        catalog,
      )
    : { contextPercent: undefined, cost: undefined };

  const headerChips = (() => {
    if (!summaryRow) return undefined;
    const row = summaryRow;
    const parts: string[] = [
      row.agentName.length > AGENT_NAME_BUDGET
        ? row.agentName.slice(0, AGENT_NAME_BUDGET - 1) + "…"
        : row.agentName,
    ];
    if (row.model) {
      const modelLabel = displayModelName(row.model);
      parts.push(
        row.thinkingLevel ? `${modelLabel}:${row.thinkingLevel}` : modelLabel,
      );
    }
    if (
      headerContextPercent !== undefined &&
      Number.isFinite(headerContextPercent)
    ) {
      parts.push(
        `${headerContextPercent >= 1 ? Math.round(headerContextPercent) : headerContextPercent.toFixed(1)}%`,
      );
    }
    if (headerCost !== undefined && headerCost !== null) {
      const formattedCost = moneyOf(headerCost);
      if (formattedCost) parts.push(formattedCost);
    }
    if (headerDurationMs !== undefined && headerDurationMs > 0) {
      parts.push(formatDuration(headerDurationMs));
    }
    if (board && board.length > 0) {
      const completed = board.filter((item) => item.status === "completed").length;
      parts.push(`Todo: ${completed}/${board.length}`);
    }
    const lastChildMessage =
      isRunningChild && childMessages && childMessages.length > 0
        ? childMessages[childMessages.length - 1]
        : undefined;
    const activeThought =
      !headerTool && lastChildMessage?.kind === "agent-thought"
        ? lastChildMessage
        : undefined;
    const activeToolName =
      headerTool?.title ??
      (activeThought ? "thinking" : undefined) ??
      (isRunningChild ? row.progress?.currentTool : undefined);
    const activeToolStartedAt = headerTool
      ? (headerTool.startedAt ?? headerTool.at)
      : activeThought
        ? activeThought.at
        : isRunningChild
          ? row.progress?.currentToolStartedAt
          : undefined;
    if (activeToolName) {
      parts.push(activeToolName);
      if (activeToolStartedAt !== undefined && activeToolStartedAt > 0) {
        const toolDuration = now - activeToolStartedAt;
        if (toolDuration > 0 && toolDuration < 24 * 60 * 60 * 1000) {
          parts.push(formatDuration(toolDuration));
        }
      }
    }
    return (
      <>
        {parts.map((part, idx) => (
          <Fragment key={idx}>
            <span className="shrink-0 text-foreground-subtlest">·</span>
            <span className="shrink-0 whitespace-nowrap text-foreground-subtlest">
              {part}
            </span>
          </Fragment>
        ))}
      </>
    );
  })();

  return (
    <div className="flex w-full flex-col">
      <ToolCallCardHeader
        title={title}
        status={status}
        rawInput={rawInput}
        rawOutput={rawOutput}
        open={open}
        onToggle={() => setOpen((prev) => !prev)}
        files={[]}
        stat={undefined}
        range={undefined}
        isShell={false}
        command={undefined}
        headerChips={headerChips}
      />
      {open && (
        <CollapsibleRail
          onCollapse={() => setOpen(false)}
          label={hasRunning ? "Collapse Delegating" : "Collapse Delegated"}
          dataDelegatingFlyout
        >
          {rows.length > 0 ? (
            rows.map((row) => (
              <SubagentRow
                key={row.key}
                row={row}
                now={now}
                toolCallAt={at}
                multiRow={rows.length > 1}
                onSelect={select}
              />
            ))
          ) : (
            <p className="text-ui-sm text-foreground-subtlest">
              No subagents yet.
            </p>
          )}
        </CollapsibleRail>
      )}
    </div>
  );
}
