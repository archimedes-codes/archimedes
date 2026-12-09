import type { Message } from "./sessionTypes";

/**
 * Compute total **active agent time** (in milliseconds) for a session:
 * sums the duration of each agent turn — from a `user` message's timestamp
 * (`at`) to the last non-`user` message before the next `user` message.
 *
 * When `inTurn` is true, the open turn (started at the last `user` message, or
 * at `liveTurnStartedAt` if no user message timestamp is newer) extends up to
 * `nowMs`, allowing a live ticking counter while the agent is working.
 *
 * Returns `0` when no completed turn and no active turn exist.
 */
export function computeActiveAgentDurationMs(
  messages: readonly Message[] | undefined,
  inTurn: boolean,
  nowMs: number,
  liveTurnStartedAt?: number | null,
): number {
  let total = 0;
  let currentTurnStart: number | null = null;
  let currentTurnEnd: number | null = null;

  if (messages) {
    for (const msg of messages) {
      const ts = typeof msg.at === "number" && Number.isFinite(msg.at) ? msg.at : null;
      if (msg.kind === "user") {
        if (currentTurnStart !== null && currentTurnEnd !== null && currentTurnEnd > currentTurnStart) {
          total += currentTurnEnd - currentTurnStart;
        }
        currentTurnStart = ts;
        currentTurnEnd = null;
      } else if (currentTurnStart !== null && ts !== null) {
        if (currentTurnEnd === null || ts > currentTurnEnd) {
          currentTurnEnd = ts;
        }
      }
    }
  }

  if (inTurn) {
    const start = currentTurnStart ?? liveTurnStartedAt ?? null;
    if (start !== null && nowMs > start) {
      total += nowMs - start;
    } else if (currentTurnStart !== null && currentTurnEnd !== null && currentTurnEnd > currentTurnStart) {
      total += currentTurnEnd - currentTurnStart;
    }
  } else if (
    currentTurnStart !== null &&
    currentTurnEnd !== null &&
    currentTurnEnd > currentTurnStart
  ) {
    total += currentTurnEnd - currentTurnStart;
  }

  return total;
}

/**
 * Format a duration in milliseconds into a compact human-readable string:
 * `<1s`, `12s`, `4m 08s`, `1h 05m`. Returns `null` for `<= 0` or non-finite values.
 */
export function formatDurationMs(ms: number): string | null {
  if (!Number.isFinite(ms) || ms <= 0) return null;
  const totalSeconds = Math.floor(ms / 1000);
  if (totalSeconds < 1) return "<1s";
  if (totalSeconds < 60) return `${totalSeconds}s`;
  const totalMinutes = Math.floor(totalSeconds / 60);
  const seconds = totalSeconds % 60;
  if (totalMinutes < 60) {
    return `${totalMinutes}m ${String(seconds).padStart(2, "0")}s`;
  }
  const hours = Math.floor(totalMinutes / 60);
  const minutes = totalMinutes % 60;
  return `${hours}h ${String(minutes).padStart(2, "0")}m`;
}

/** Format a token count compactly: `850`, `1.4k`, `24k`, `1.2M`. */
export function formatCompactTokens(tokens: number): string {
  if (!Number.isFinite(tokens) || tokens < 0) return "0";
  if (tokens < 1000) return String(Math.round(tokens));
  if (tokens < 1_000_000) {
    const k = tokens / 1000;
    return k >= 10 ? `${Math.round(k)}k` : `${k.toFixed(1)}k`;
  }
  return `${(tokens / 1_000_000).toFixed(1)}M`;
}
