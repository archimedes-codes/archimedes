import type { ReactNode } from "react";
import type { AppView } from "../lib/appView";
import type { AppMode } from "../store/appMode";
import { LEFT_PANE_WIDTH } from "./SpacesList";
import ModeSwitcher from "./ModeSwitcher";

export interface LeftSidebarShellProps {
  mode: AppMode;
  currentView: AppView;
  /** Forwarded to `ModeSwitcher`: the mode rendered first. */
  primaryMode: AppMode;
  /** Forwarded to `ModeSwitcher`: whether the Mail segment exists at all. */
  mailEnabled: boolean;
  unreadMailCount?: number;
  onSelectSpaces: () => void;
  onSelectMail: () => void;
  onToggleSettings: () => void;
  children: ReactNode;
}

export default function LeftSidebarShell({
  mode,
  currentView,
  primaryMode,
  mailEnabled,
  unreadMailCount,
  onSelectSpaces,
  onSelectMail,
  onToggleSettings,
  children,
}: LeftSidebarShellProps) {
  return (
    <aside
      style={{ width: LEFT_PANE_WIDTH }}
      className="relative flex shrink-0 flex-col overflow-hidden bg-frame"
    >
      <div className="flex min-h-0 flex-1 flex-col">{children}</div>
      <ModeSwitcher
        mode={mode}
        currentView={currentView}
        primaryMode={primaryMode}
        mailEnabled={mailEnabled}
        unreadMailCount={unreadMailCount}
        onSelectSpaces={onSelectSpaces}
        onSelectMail={onSelectMail}
        onToggleSettings={onToggleSettings}
      />
    </aside>
  );
}
