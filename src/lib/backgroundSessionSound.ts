import type { AppView } from "./appView";

export interface ViewedSessionContext {
  appMode: "spaces" | "chat";
  view: AppView;
  onboardingOpen: boolean;
  activeSessionId: string | null;
  activeSpacePath: string | null;
  scratchpadSessionsBySpace: Record<string, { sessionId: string } | undefined>;
  chatScratchpadOpen: boolean;
  chatScratchpadSessionId: string | null;
  activeChatSessionId: string | null;
}

/**
 * The ONE session id the user is actively looking at right now, or `null` when
 * they are on a non-session surface (Board, Workflows, Settings, Onboarding, or
 * an empty view). Any live session whose id differs from this is a background
 * session — in another Space, another tab, or another Session.
 */
export function resolveViewedSessionId(
  ctx: ViewedSessionContext,
): string | null {
  if (ctx.onboardingOpen || ctx.view === "settings") return null;
  if (ctx.appMode === "chat") {
    return ctx.chatScratchpadOpen
      ? ctx.chatScratchpadSessionId
      : ctx.activeChatSessionId;
  }
  if (ctx.view === "workspace") return ctx.activeSessionId;
  if (ctx.view === "scratchpad") {
    return ctx.activeSpacePath
      ? (ctx.scratchpadSessionsBySpace[ctx.activeSpacePath]?.sessionId ?? null)
      : null;
  }
  return null;
}

export interface BackgroundSoundInput {
  /** Whether local attention alerts are enabled (`!isRemoteTarget && attentionAlertsEnabled`). */
  enabled: boolean;
  /** Whether the app window currently has focus. When unfocused, the delayed OS
   *  notification + sound path (`attentionArm`) handles alerting instead. */
  windowFocused: boolean;
  /** The session currently being viewed by the user, or `null` if on another tab/surface. */
  viewedSessionId: string | null;
  /** Newly surfaced pause/finish events for this pass (already deduped and
   *  guarded against false finishes by `leverNotifyDecisions`). */
  events: readonly { kind: "question" | "finished"; sessionId: string }[];
}

/**
 * Decide whether to play an immediate in-app sound cue for an inactive
 * Space / tab / Session event.
 *
 * Returns `true` at most once per pass when at least one new `question` or
 * `finished` event belongs to a session the user is NOT actively viewing while
 * the window is focused.
 */
export function shouldPlayBackgroundSound(
  input: BackgroundSoundInput,
): boolean {
  if (!input.enabled || !input.windowFocused) return false;
  return input.events.some((ev) => ev.sessionId !== input.viewedSessionId);
}
