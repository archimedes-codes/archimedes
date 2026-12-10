import type { ReactNode } from "react";
import type { AppView } from "../lib/appView";
import type { AppMode } from "../store/appMode";
import { LEFT_PANE_WIDTH } from "./SpacesList";
import ModeSwitcher, { type ModeIndicator } from "./ModeSwitcher";

export interface LeftSidebarShellProps {
  mode: AppMode;
  currentView: AppView;
  /** Forwarded to `ModeSwitcher`: the mode rendered first. */
  primaryMode: AppMode;
  /** Forwarded to `ModeSwitcher`: explicit workspace mode order (Settings → Modes). */
  modeOrder?: readonly AppMode[] | null;
  /** Forwarded to `ModeSwitcher`: whether the Mail segment exists at all. */
  mailEnabled: boolean;
  /** Forwarded to `ModeSwitcher`: whether the Chat segment exists at all. */
  chatEnabled: boolean;
  /** Forwarded to `ModeSwitcher`: traffic-light dot for Spaces. */
  spacesIndicator?: ModeIndicator | null;
  /** Forwarded to `ModeSwitcher`: traffic-light dot for Chat. */
  chatIndicator?: ModeIndicator | null;
  /** Forwarded to `ModeSwitcher`: traffic-light dot for Mail. */
  mailIndicator?: ModeIndicator | null;
  onSelectSpaces: () => void;
  onSelectMail: () => void;
  onSelectChat: () => void;
  onToggleSettings: () => void;
  children: ReactNode;
}

export default function LeftSidebarShell({
  mode,
  currentView,
  primaryMode,
  modeOrder,
  mailEnabled,
  chatEnabled,
  spacesIndicator,
  chatIndicator,
  mailIndicator,
  onSelectSpaces,
  onSelectMail,
  onSelectChat,
  onToggleSettings,
  children,
}: LeftSidebarShellProps) {
  return (
    <aside
      style={{ width: LEFT_PANE_WIDTH }}
      className="relative flex shrink-0 flex-col overflow-hidden bg-frame select-none"
    >
      {/* FIRST child, so the switcher sits directly under the chrome bar (the
          drag region and app icon live in `App`, ABOVE this `aside`). Still a
          SIBLING of the body div and never a child of it, which is what keeps it
          outside every mode's `overflow-y-auto` scroller -- ADR 0095's
          no-disappear-on-scroll guarantee, which the switcher's POSITION does not
          affect and this ordering preserves. Pinned by
          `LeftSidebarShell.test.tsx`. */}
      <ModeSwitcher
        mode={mode}
        currentView={currentView}
        primaryMode={primaryMode}
        modeOrder={modeOrder}
        mailEnabled={mailEnabled}
        chatEnabled={chatEnabled}
        spacesIndicator={spacesIndicator}
        chatIndicator={chatIndicator}
        mailIndicator={mailIndicator}
        onSelectSpaces={onSelectSpaces}
        onSelectMail={onSelectMail}
        onSelectChat={onSelectChat}
        onToggleSettings={onToggleSettings}
      />
      <div className="flex min-h-0 flex-1 flex-col">{children}</div>
    </aside>
  );
}
