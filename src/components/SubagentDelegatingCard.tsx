import { useEffect, useState } from "react";
import { ChevronRightIcon } from "lucide-react";
import { useSubagents, type SubagentEntry } from "../store/subagents";
import { useModelCatalog } from "../store/modelCatalog";
import { useSubagentSelection } from "../store/subagentSelection";
import { useInteractive } from "../store/interactive";
import { useSessions, type ToolCallUiStatus } from "../store/sessions";
import {
  cleanModelName,
  extractThinkingFromModel,
  formatDuration,
  formatThinkingIndicator,
  formatTokens,
  getModelContextWindow,
} from "../lib/toolOutput";
import {
  estimateTokensFromMessages,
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

/**
 * C7: the subagent DIRECTORY row (the one clickable row inside the card's
 * expanded list) is a `<Button variant="ghost" size="default">`.
 */
const DIRECTORY_ROW_WALL =
  "border-0 h-auto justify-start whitespace-normal select-auto transition-none text-[length:inherit]";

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

/** One-line plain preview shown beside the collapsed "Response" toggle. */
function firstLinePreview(markdown: string): string {
  for (const raw of markdown.split("\n")) {
    const cleaned = raw.replace(/^\s*#+\s*/, "").replace(/\s+/g, " ").trim();
    if (cleaned) return cleaned;
  }
  return "";
}

/**
 * One clickable subagent row inside the expanded `SubagentDelegatingCard`.
 *
 * Subscribes ONLY to its own child `sessionId`'s messages and cost (never to
 * the whole `useSessions((s) => s.messages)` map), so parent-session token
 * streaming does not re-render subagent rows, and collapsed cards subscribe to
 * nothing at all.
 */
function SubagentRow({
  row,
  now,
  toolCallAt,
  onSelect,
}: {
  row: SubagentRowDescriptor;
  now: number;
  toolCallAt?: number;
  onSelect: (sessionId: string) => void;
}) {
  const [responseOpen, setResponseOpen] = useState(false);
  const catalog = useModelCatalog((s) => s.models);
  const sessionMessages = useSessions((s) =>
    row.sessionId ? s.messages[row.sessionId] : undefined,
  );
  const interactiveCost = useInteractive((s) =>
    row.sessionId
      ? (s.cost[row.sessionId] as
          | {
              inputTokens?: number;
              outputTokens?: number;
              tokens?: number;
              cost?: number | null;
              percent?: number;
              contextPercent?: number;
            }
          | undefined)
      : undefined,
  );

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

  const estimatedTokens =
    sessionMessages && sessionMessages.length > 0
      ? estimateTokensFromMessages(sessionMessages)
      : undefined;

  const tokens =
    (explicitTokens && explicitTokens > 0 ? explicitTokens : undefined) ??
    estimatedTokens;

  const modelContextWindow = getModelContextWindow(row.rawModel, catalog);
  const calculatedPct =
    tokens && modelContextWindow > 0
      ? (tokens / modelContextWindow) * 100
      : undefined;

  const contextPercent =
    progress?.percent ??
    progress?.contextPercent ??
    interactiveCost?.percent ??
    interactiveCost?.contextPercent ??
    calculatedPct;

  // Live `null` is a REPORT, not a gap (issue #107).
  const liveCost =
    interactiveCost !== undefined ? (interactiveCost.cost ?? null) : undefined;
  const cost =
    progress?.cost ??
    liveCost ??
    (liveCost === undefined
      ? (result?.usage?.cost ?? storeEntry?.metrics?.cost)
      : undefined);

  const sessionToolCount = sessionMessages
    ? sessionMessages.filter((m) => m.kind === "tool-call").length
    : undefined;
  const toolCount =
    (sessionToolCount && sessionToolCount > 0 ? sessionToolCount : undefined) ??
    progress?.toolCount ??
    result?.progressSummary?.toolCount;

  const isRunning = row.status === "running";
  const durationMs = isRunning
    ? (storeEntry?.startedAt ? now - storeEntry.startedAt : progress?.durationMs)
    : (result?.progressSummary?.durationMs ??
      storeEntry?.metrics?.durationMs ??
      (storeEntry?.endedAt && storeEntry?.startedAt
        ? storeEntry.endedAt - storeEntry.startedAt
        : undefined));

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

  const metadataParts: Array<{ text: string; className: string }> = [];
  if (row.model) {
    metadataParts.push({
      text: row.model,
      className: "text-foreground-subtle",
    });
  }
  if (row.thinkingLevel) {
    const formatted = formatThinkingIndicator(row.thinkingLevel);
    metadataParts.push({
      text: formatted ?? row.thinkingLevel,
      className: "text-foreground-subtle",
    });
  }
  if (tokens !== undefined && tokens > 0) {
    const pctStr =
      contextPercent !== undefined && !Number.isNaN(contextPercent)
        ? ` (${contextPercent >= 1 ? `${Math.round(contextPercent)}%` : `${contextPercent.toFixed(1)}%`})`
        : "";
    metadataParts.push({
      text: `${formatTokens(tokens)} tok${pctStr}`,
      className: "text-foreground-subtle",
    });
  } else if (contextPercent !== undefined && !Number.isNaN(contextPercent)) {
    metadataParts.push({
      text: `${Math.round(contextPercent)}%`,
      className: "text-foreground-subtle",
    });
  }
  if (toolCount !== undefined && toolCount > 0) {
    metadataParts.push({
      text: `${toolCount} tool${toolCount !== 1 ? "s" : ""}`,
      className: "",
    });
  }
  if (durationMs !== undefined && durationMs > 0) {
    metadataParts.push({
      text: formatDuration(durationMs),
      className: "",
    });
  }
  if (cost !== undefined && cost !== null) {
    const formattedCost = moneyOf(cost);
    if (formattedCost) {
      metadataParts.push({
        text: formattedCost,
        className: "text-foreground-subtle",
      });
    }
  }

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

  const responsePreview = activity?.isFinalMessage
    ? firstLinePreview(activity.text)
    : "";

  return (
    <div className="flex w-full flex-col">
      <div
        data-testid="subagent-card-bubble"
        className="rounded-xl bg-composer p-1.5"
      >
        <Button
          type="button"
          variant="ghost"
          size="default"
          onClick={() => row.sessionId && onSelect(row.sessionId)}
          aria-label={`Open ${row.agentName} transcript`}
          className={cn(
            DIRECTORY_ROW_WALL,
            "flex w-full items-start gap-2.5 rounded-lg px-2.5 py-2 text-left hover:bg-surface-hover focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring",
          )}
        >
          <span className="mt-0.5 shrink-0">
            <StatusIcon status={row.status} />
          </span>
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            {/* Line 1: Agent name + task preview */}
            <div className="flex min-w-0 items-center">
              <span className="shrink-0 font-medium text-ui-base text-foreground">
                {row.agentName}
              </span>
              {row.task && (
                <>
                  <span className="mr-1.5 text-ui-base text-foreground-subtle">:</span>
                  <span className="min-w-0 truncate text-ui-base text-foreground-subtle">
                    {row.task}
                  </span>
                </>
              )}
              {row.nameResolution === "unmatched" && (
                <MutedCaption
                  className="ml-1.5 shrink-0 text-warning"
                  title={unmatchedAgentTooltip(row.agentName)}
                >
                  no matching Agent
                </MutedCaption>
              )}
            </div>

            {/* Line 2: Model · Thinking · Context/Tokens · Stats */}
            {metadataParts.length > 0 && (
              <MutedCaption
                as="div"
                className="flex min-w-0 items-center gap-1.5 truncate font-mono"
              >
                {metadataParts.map((part, i) => (
                  <span key={i} className="flex shrink-0 items-center gap-1.5">
                    {i > 0 && <span className="opacity-50">·</span>}
                    <span className={part.className}>{part.text}</span>
                  </span>
                ))}
              </MutedCaption>
            )}

            {/* Line 3: Live / failed / empty-done one-line activity */}
            {activity && !activity.isFinalMessage && (
              <p className={cn("truncate font-mono text-ui-xs", activity.colorClass)}>
                {activity.glyph && <span className="mr-1">{activity.glyph}</span>}
                <span>{activity.text}</span>
                {activity.duration && (
                  <span className="opacity-75">{activity.duration}</span>
                )}
              </p>
            )}
          </div>
        </Button>
        {/* Subagent final markdown response — minimized by default behind a
            compact toggle row, expanding cleanly inside the bubble on click. */}
        {activity?.isFinalMessage && (
          <div className="border-t border-border/40 px-2.5 py-1.5">
            <button
              type="button"
              aria-expanded={responseOpen}
              data-testid="subagent-response-toggle"
              onClick={() => setResponseOpen((prev) => !prev)}
              className="flex w-full min-w-0 items-center gap-1.5 text-left text-ui-xs text-foreground-subtle transition-colors hover:text-foreground"
            >
              <ChevronRightIcon
                aria-hidden
                className={cn(
                  "size-3.5 shrink-0 transition-transform duration-150",
                  responseOpen && "rotate-90",
                )}
              />
              <span className="shrink-0 font-medium">Response</span>
              {!responseOpen && responsePreview && (
                <span className="min-w-0 truncate text-foreground-subtlest">
                  {responsePreview}
                </span>
              )}
            </button>
            {responseOpen && (
              <div
                data-testid="subagent-final-message"
                className="mt-2 px-0.5 pb-1 text-ui-base text-foreground"
              >
                <AgentMarkdown text={activity.text} />
              </div>
            )}
          </div>
        )}
      </div>
      {/* OUTSIDE and BELOW the bg-composer bubble, aligned with the inner text
          padding (`pl-3`) — matching `AgentText`'s bottom-left action bar. */}
      {activity?.isFinalMessage && (
        <MessageActionFooter
          text={activity.text}
          at={finalMessageAt}
          className="mt-1.5 pl-3"
        />
      )}
    </div>
  );
}

/**
 * The `subagent` tool's card (the "Delegating" card): the standard
 * `ToolCallCardHeader` + the subagents delegated by THIS tool call.
 *
 * - Expanded by default (while running, failed, and once completed so the
 *   subagent's final markdown reply is visible inline without an extra click),
 *   and collapsible on click at any time.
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
      />
      {open && rows.length > 0 && (
        <div className="mt-1.5 flex flex-col gap-2">
          {rows.map((row) => (
            <SubagentRow
              key={row.key}
              row={row}
              now={now}
              toolCallAt={at}
              onSelect={select}
            />
          ))}
        </div>
      )}
      {open && rows.length === 0 && (
        <p className="font-mono text-ui-base text-foreground-subtle">
          No subagents yet.
        </p>
      )}
    </div>
  );
}
