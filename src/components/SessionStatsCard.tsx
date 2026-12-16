import { useEffect, useRef, useState } from "react";
import { ClockIcon, CoinsIcon } from "lucide-react";
import type { Message } from "../lib/sessionTypes";
import { costUsdOf } from "../lib/sessionCost";
import {
  computeActiveAgentDurationMs,
  formatCompactTokens,
  formatDurationMs,
} from "../lib/sessionDuration";
import { useInteractive, type CostUpdatePayload } from "../store/interactive";
import { useSessions } from "../store/sessions";
import { MutedCaption } from "./MutedCaption";
import { moneyOf } from "./SessionCostLine";

export interface SessionStatsCardProps {
  sessionId: string | null;
  messages: readonly Message[] | undefined;
}

/**
 * Structured session metrics card for the right-hand inspector (`SidePane`):
 * - **Cost** (reusing `moneyOf` from `SessionCostLine` so all money rules stay
 *   single-sourced) plus a compact token breakdown (`in / out / cached`) when
 *   the live cost accumulator has token counts.
 * - **Active time**: total active agent working time across turns, ticking live
 *   while `inTurn` is true.
 *
 * Renders `null` when NEITHER a cost figure NOR any active duration exists, so
 * the scroll column gains zero phantom gap-children.
 */
export function SessionStatsCard({
  sessionId,
  messages,
}: SessionStatsCardProps) {
  const entry = useInteractive((s) =>
    sessionId === null
      ? undefined
      : (s.cost[sessionId] as CostUpdatePayload | undefined),
  );
  const sessions = useSessions((s) => s.sessions);
  const historySessions = useSessions((s) => s.historySessions);
  const archivedSessions = useSessions((s) => s.archivedSessions);
  const inTurn = useSessions((s) =>
    sessionId ? Boolean(s.inTurn[sessionId]) : false,
  );

  // Track a live turn start timestamp if `inTurn` flips true before a user
  // message timestamp lands.
  const liveTurnStartedAtRef = useRef<number | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());

  useEffect(() => {
    if (!inTurn) {
      liveTurnStartedAtRef.current = null;
      return;
    }
    if (liveTurnStartedAtRef.current === null) {
      liveTurnStartedAtRef.current = Date.now();
    }
    setNowMs(Date.now());
    const id = window.setInterval(() => {
      setNowMs(Date.now());
    }, 1000);
    return () => window.clearInterval(id);
  }, [inTurn]);

  const money = moneyOf(
    costUsdOf(entry, { sessions, historySessions, archivedSessions }, sessionId),
  );
  const durationMs = computeActiveAgentDurationMs(
    messages,
    inTurn,
    nowMs,
    liveTurnStartedAtRef.current,
  );
  const durationLabel = formatDurationMs(durationMs);

  if (money === null && durationLabel === null) {
    return null;
  }

  const inputTokens = entry?.inputTokens ?? 0;
  const outputTokens = entry?.outputTokens ?? 0;
  const cacheReadTokens = entry?.cacheReadTokens ?? 0;
  const hasTokens = inputTokens > 0 || outputTokens > 0 || cacheReadTokens > 0;

  return (
    <div
      data-testid="session-stats"
      className="flex flex-col gap-1.5 rounded-2xl border border-card-border bg-panel/70 px-3 py-2.5"
    >
      {money !== null && (
        <div className="flex flex-col gap-0.5">
          <div className="flex items-center justify-between gap-2 text-ui-sm">
            <span className="flex items-center gap-1.5 text-foreground-subtle">
              <CoinsIcon className="size-3.5 shrink-0" aria-hidden="true" />
              Cost
            </span>
            <span
              data-testid="session-cost"
              className="font-mono font-medium text-foreground tabular-nums"
            >
              {money}
            </span>
          </div>
          {hasTokens && (
            <MutedCaption
              as="div"
              data-testid="session-tokens"
              className="flex flex-wrap items-center justify-end gap-x-2 tabular-nums"
            >
              {inputTokens > 0 && (
                <span>{formatCompactTokens(inputTokens)} in</span>
              )}
              {outputTokens > 0 && (
                <span>{formatCompactTokens(outputTokens)} out</span>
              )}
              {cacheReadTokens > 0 && (
                <span>{formatCompactTokens(cacheReadTokens)} cached</span>
              )}
            </MutedCaption>
          )}
        </div>
      )}

      {durationLabel !== null && (
        <div className="flex items-center justify-between gap-2 text-ui-sm">
          <span className="flex items-center gap-1.5 text-foreground-subtle">
            <ClockIcon className="size-3.5 shrink-0" aria-hidden="true" />
            Active time
          </span>
          <span
            data-testid="session-duration"
            className="font-mono font-medium text-foreground tabular-nums"
          >
            {durationLabel}
          </span>
        </div>
      )}
    </div>
  );
}
