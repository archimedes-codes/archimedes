import { useSyncExternalStore, type ReactNode } from "react";
import { Code2, Mail, SettingsIcon } from "lucide-react";
import type { AppView } from "../lib/appView";
import type { AppMode } from "../store/appMode";
import {
  getUpdatePending,
  subscribe as subscribeUpdateStore,
} from "../lib/updateStore";
import { cn } from "./lib/utils";

export interface ModeSwitcherProps {
  mode: AppMode;
  currentView: AppView;
  /** The mode rendered FIRST and (via `App`) opened in. Settings is always third. */
  primaryMode: AppMode;
  /** Whether the Mail segment is offered at all (`settings.mailModeEnabled`). */
  mailEnabled: boolean;
  unreadMailCount?: number;
  onSelectSpaces: () => void;
  onSelectMail: () => void;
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
  key: "spaces" | "mail" | "settings";
  label: string;
  active: boolean;
  onClick: () => void;
  icon: ReactNode;
};

export default function ModeSwitcher({
  mode,
  currentView,
  primaryMode,
  mailEnabled,
  unreadMailCount,
  onSelectSpaces,
  onSelectMail,
  onToggleSettings,
}: ModeSwitcherProps) {
  const updatePending = useSyncExternalStore(
    subscribeUpdateStore,
    getUpdatePending,
  );
  const spacesActive = currentView !== "settings" && mode === "spaces";
  const mailActive = currentView !== "settings" && mode === "mail";
  const settingsActive = currentView === "settings";
  const hasUnreadMail = (unreadMailCount ?? 0) > 0;

  // ORDER IS THE SETTING. The primary mode is first, the other workspace mode
  // second, Settings THIRD AND LAST always — it is not a workspace mode, so
  // `primaryMode` cannot select it and no setting can move it.
  //
  // The two workspace segments are emitted in `primaryMode` order rather than
  // being reordered by CSS, so DOM order matches the visual order for keyboard
  // focus and for a screen reader.
  const spaces: Segment = {
    key: "spaces",
    label: "Spaces",
    active: spacesActive,
    onClick: onSelectSpaces,
    icon: <Code2 className="size-4" />,
  };
  const mail: Segment = {
    key: "mail",
    label: "Mail",
    active: mailActive,
    onClick: onSelectMail,
    icon: (
      <span className="relative flex size-4 shrink-0 items-center justify-center">
        <Mail className="size-4" />
        {hasUnreadMail ? (
          <span
            data-testid="mail-unread-dot"
            aria-hidden="true"
            className="absolute -right-0.5 -top-0.5 size-2 rounded-full bg-brand"
          />
        ) : null}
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
        {updatePending ? (
          <span
            role="img"
            aria-label="Update available"
            className="absolute -right-0.5 -top-0.5 size-2 rounded-full bg-caution"
          />
        ) : null}
      </span>
    ),
  };

  // A disabled Mail is ABSENT, not disabled-looking: a segment that cannot be
  // entered has no business occupying space in the switcher, and dropping it
  // lets the grid fall back to two equal columns. `primaryMode` is then ignored
  // for ordering — with one workspace mode there is nothing to order.
  const workspace: Segment[] = mailEnabled
    ? primaryMode === "mail"
      ? [mail, spaces]
      : [spaces, mail]
    : [spaces];
  const segments: Segment[] = [...workspace, settings];

  return (
    <div
      data-testid="mode-switcher"
      className="flex shrink-0 items-center justify-center border-t border-transparent px-3 py-2"
    >
      <div
        className={cn(
          "grid w-full gap-1 rounded-full bg-surface p-1",
          // Two segments when Mail is hidden, three when it is not — the column
          // count follows the SEGMENTS actually rendered, so the pill never
          // leaves an empty third cell where the button used to be.
          segments.length === 2 ? "grid-cols-2" : "grid-cols-3",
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
