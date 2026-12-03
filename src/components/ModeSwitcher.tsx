import { useSyncExternalStore } from "react";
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

export default function ModeSwitcher({
  mode,
  currentView,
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

  return (
    <div
      data-testid="mode-switcher"
      className="flex shrink-0 items-center justify-center border-t border-transparent px-3 py-2"
    >
      <div className="grid w-full grid-cols-3 gap-1 rounded-full bg-surface p-1">
        <button
          type="button"
          aria-label="Spaces"
          title="Spaces"
          aria-pressed={spacesActive}
          onClick={onSelectSpaces}
          className={cn(
            SEGMENT_BASE,
            spacesActive ? SEGMENT_ACTIVE : SEGMENT_INACTIVE,
          )}
        >
          <Code2 className="size-4" />
        </button>
        <button
          type="button"
          aria-label="Mail"
          title="Mail"
          aria-pressed={mailActive}
          onClick={onSelectMail}
          className={cn(
            SEGMENT_BASE,
            mailActive ? SEGMENT_ACTIVE : SEGMENT_INACTIVE,
          )}
        >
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
        </button>
        <button
          type="button"
          aria-label="Settings"
          title="Settings"
          aria-pressed={settingsActive}
          onClick={onToggleSettings}
          className={cn(
            SEGMENT_BASE,
            settingsActive ? SEGMENT_ACTIVE : SEGMENT_INACTIVE,
          )}
        >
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
        </button>
      </div>
    </div>
  );
}
