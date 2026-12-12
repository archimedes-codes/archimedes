import { useSyncExternalStore, type ReactNode } from "react";
import { Code2, Mail, MessageSquare, SettingsIcon } from "lucide-react";
import type { AppView } from "../lib/appView";
import { effectiveModeOrder, type AppMode } from "../store/appMode";
import {
  getUpdatePending,
  subscribe as subscribeUpdateStore,
} from "../lib/updateStore";
import { cn } from "./lib/utils";
import {
  TRAFFIC_LIGHT_BG_CLASS,
  type TrafficLightIndicator,
} from "../hooks/trafficLight";

/** Traffic-light status dot for each mode switcher segment:
 *  - `"working"` (green): a session in this mode is actively running
 *  - `"attention"` (blue): a person is needed (question, permission, update) OR
 *    something happened (unread mail, a session finished while away)
 *
 *  Two states, not three: the old orange `"action"` was redundant (see
 *  `trafficLight.ts`'s docblock for the 54-site census) and merged into
 *  `"attention"`. */
export type ModeIndicator = TrafficLightIndicator;

function ModeStatusDot({
  indicator,
  testId,
  ariaLabel,
}: {
  indicator: ModeIndicator | null | undefined;
  testId?: string;
  ariaLabel?: string;
}) {
  if (!indicator) return null;
  return (
    <span
      data-testid={testId}
      data-indicator={indicator}
      role={ariaLabel ? "img" : undefined}
      aria-label={ariaLabel}
      aria-hidden={ariaLabel ? undefined : true}
      className={cn(
        "pointer-events-none absolute -right-0.5 -top-0.5 size-2 rounded-full",
        TRAFFIC_LIGHT_BG_CLASS[indicator],
      )}
    />
  );
}

export interface ModeSwitcherProps {
  mode: AppMode;
  currentView: AppView;
  /** The mode rendered FIRST and (via `App`) opened in. Settings is always LAST. */
  primaryMode: AppMode;
  /** Explicit workspace mode order (Settings → Modes). `null`/`undefined` falls
   *  back to `primaryMode`-first ordering. */
  modeOrder?: readonly AppMode[] | null;
  /** Whether the Mail segment is offered at all (`settings.mailModeEnabled`). */
  mailEnabled: boolean;
  /** Whether the Chat segment is offered at all (`settings.chatEnabled`).
   *  REQUIRED rather than defaulted, for the reason the two props above are: a
   *  default here is a second copy of the backend's `default_true`, and the
   *  settings document is the only source that should decide. */
  chatEnabled: boolean;
  /** Convenience fallback for Mail's blue dot when `mailIndicator` is omitted. */
  unreadMailCount?: number;
  /** Traffic-light dot for Spaces (`working` / `attention`). */
  spacesIndicator?: ModeIndicator | null;
  /** Traffic-light dot for Chat (`working` / `attention`). */
  chatIndicator?: ModeIndicator | null;
  /** Traffic-light dot for Mail (`working` / `attention`). */
  mailIndicator?: ModeIndicator | null;
  onSelectSpaces: () => void;
  onSelectMail: () => void;
  onSelectChat: () => void;
  onToggleSettings: () => void;
}

const SEGMENT_BASE =
  "flex h-7 w-full items-center justify-center rounded-full transition-colors";
const SEGMENT_ACTIVE = "bg-selected text-foreground";
const SEGMENT_INACTIVE =
  "text-foreground-subtle hover:bg-surface-hover hover:text-foreground";

/** One rendered segment. `key` doubles as the accessible name so the label, the
 *  title and the test id can never drift apart from each other. */
type Segment = {
  key: "spaces" | "mail" | "chat" | "settings";
  label: string;
  active: boolean;
  onClick: () => void;
  icon: ReactNode;
};

export default function ModeSwitcher({
  mode,
  currentView,
  primaryMode,
  modeOrder,
  mailEnabled,
  chatEnabled,
  unreadMailCount,
  spacesIndicator = null,
  chatIndicator = null,
  mailIndicator,
  onSelectSpaces,
  onSelectMail,
  onSelectChat,
  onToggleSettings,
}: ModeSwitcherProps) {
  const updatePending = useSyncExternalStore(
    subscribeUpdateStore,
    getUpdatePending,
  );
  const spacesActive = currentView !== "settings" && mode === "spaces";
  const mailActive = currentView !== "settings" && mode === "mail";
  const chatActive = currentView !== "settings" && mode === "chat";
  const settingsActive = currentView === "settings";
  const rawMailIndicator: ModeIndicator | null =
    mailIndicator !== undefined
      ? mailIndicator
      : (unreadMailCount ?? 0) > 0
        ? "attention"
        : null;
  // The mode you are IN needs no dot: its own sidebar / tabs already show what
  // is happening there. Dots exist to report on the OTHER modes.
  const resolvedMailIndicator = mailActive ? null : rawMailIndicator;
  const shownSpacesIndicator = spacesActive ? null : spacesIndicator;
  const shownChatIndicator = chatActive ? null : chatIndicator;

  // ORDER IS THE SETTING. When `modeOrder` is configured (Settings → Modes),
  // workspace modes follow that order verbatim; otherwise `primaryMode` goes
  // FIRST and the remaining workspace modes follow `spaces, chat, mail`.
  // Settings is LAST in every configuration — it is not a workspace mode.
  //
  // The workspace segments are emitted in that order rather than being
  // reordered by CSS, so DOM order matches the visual order for keyboard focus
  // and for a screen reader.
  const spaces: Segment = {
    key: "spaces",
    label: "Spaces",
    active: spacesActive,
    onClick: onSelectSpaces,
    icon: (
      <span className="relative flex size-4 shrink-0 items-center justify-center">
        <Code2 className="size-4" />
        <ModeStatusDot
          indicator={shownSpacesIndicator}
          testId="spaces-mode-dot"
        />
      </span>
    ),
  };
  const mail: Segment = {
    key: "mail",
    label: "Mail",
    active: mailActive,
    onClick: onSelectMail,
    icon: (
      <span className="relative flex size-4 shrink-0 items-center justify-center">
        <Mail className="size-4" />
        <ModeStatusDot
          indicator={resolvedMailIndicator}
          testId="mail-mode-dot"
        />
      </span>
    ),
  };
  const chat: Segment = {
    key: "chat",
    label: "Chat",
    active: chatActive,
    onClick: onSelectChat,
    icon: (
      <span className="relative flex size-4 shrink-0 items-center justify-center">
        <MessageSquare className="size-4" />
        <ModeStatusDot
          indicator={shownChatIndicator}
          testId="chat-mode-dot"
        />
      </span>
    ),
  };
  const settings: Segment = {
    key: "settings",
    label: "Settings",
    active: settingsActive,
    onClick: onToggleSettings,
    icon: (
      <span className="relative flex size-4 shrink-0 items-center justify-center">
        <SettingsIcon className="size-4" />
        <ModeStatusDot
          indicator={updatePending ? "attention" : null}
          testId="settings-mode-dot"
          ariaLabel="Update available"
        />
      </span>
    ),
  };

  // The fixed order, then the primary moved to the front. A DISABLED mode is
  // ABSENT, not disabled-looking: a segment that cannot be entered has no
  // business occupying space in the switcher, and dropping it lets the grid
  // recompute its columns.
  //
  // The primary is moved by PARTITION and not by `sort`: an `Array#sort`
  // comparator has to be a consistent ordering, and "this one element is less
  // than everything" is not one — what it produces is implementation-defined.
  // A partition states the rule and cannot drift with the engine.
  //
  // A `primaryMode` naming a mode that is not in the list (it is disabled, or it
  // is a hand-edited value outside the three) matches nothing here, which is the
  // correct outcome: with one workspace mode there is nothing to order.
  const byKey: Record<AppMode, Segment> = { spaces, mail, chat };
  const workspace: Segment[] = effectiveModeOrder(modeOrder, primaryMode)
    .filter((key) =>
      key === "mail" ? mailEnabled : key === "chat" ? chatEnabled : true,
    )
    .map((key) => byKey[key]);
  const segments: Segment[] = [...workspace, settings];

  return (
    <div
      data-testid="mode-switcher"
      className="flex shrink-0 items-center justify-center border-t border-transparent px-3 py-2"
    >
      <div
        className={cn(
          "grid w-full gap-1 rounded-full bg-surface p-1",
          // The column count follows the segments ACTUALLY RENDERED, so the pill
          // never leaves an empty cell where a button used to be. This was the
          // BINARY `segments.length === 2 ? "grid-cols-2" : "grid-cols-3"`,
          // which could only ever answer "two" or "three" — a third workspace
          // mode therefore produced four buttons in a three-column grid, a
          // wrapped row with an empty cell, with a green build and a correct
          // DOM. The count is a count now.
          segments.length === 2
            ? "grid-cols-2"
            : segments.length === 3
              ? "grid-cols-3"
              : "grid-cols-4",
        )}
      >
        {segments.map((segment) => (
          <button
            key={segment.key}
            type="button"
            aria-label={segment.label}
            title={segment.label}
            aria-pressed={segment.active}
            onClick={segment.onClick}
            className={cn(
              SEGMENT_BASE,
              segment.active ? SEGMENT_ACTIVE : SEGMENT_INACTIVE,
            )}
          >
            {segment.icon}
          </button>
        ))}
      </div>
    </div>
  );
}
