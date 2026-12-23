import type { ReactNode } from "react";
import type { AppView } from "../lib/appView";
import type { AppMode } from "../store/appMode";
import { LEFT_PANE_WIDTH } from "./SpacesList";
import ModeSwitcher, { type ModeIndicator } from "./ModeSwitcher";
import TargetSwitcher from "./TargetSwitcher";

export interface LeftSidebarShellProps {
  mode: AppMode;
  currentView: AppView;
  /** Forwarded to `ModeSwitcher`: the mode rendered first. */
  primaryMode: AppMode;
  /** Forwarded to `ModeSwitcher`: explicit workspace mode order (Settings → Modes). */
  modeOrder?: readonly AppMode[] | null;
  /** Forwarded to `ModeSwitcher`: whether the Chat segment exists at all. */
  chatEnabled: boolean;
  /** Forwarded to `ModeSwitcher`: traffic-light dot for Spaces. */
  spacesIndicator?: ModeIndicator | null;
  /** Forwarded to `ModeSwitcher`: traffic-light dot for Chat. */
  chatIndicator?: ModeIndicator | null;
  onSelectSpaces: () => void;
  onSelectChat: () => void;
  onToggleSettings: () => void;
  children: ReactNode;
}

export default function LeftSidebarShell({
  mode,
  currentView,
  primaryMode,
  modeOrder,
  chatEnabled,
  spacesIndicator,
  chatIndicator,
  onSelectSpaces,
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
        chatEnabled={chatEnabled}
        spacesIndicator={spacesIndicator}
        chatIndicator={chatIndicator}
        onSelectSpaces={onSelectSpaces}
        onSelectChat={onSelectChat}
        onToggleSettings={onToggleSettings}
      />
      {/* The TargetSwitcher sits DIRECTLY BELOW the ModeSwitcher and ABOVE the
          sidebar body. `LeftSidebarShell.test.tsx` pins the ModeSwitcher as the
          FIRST child (directly under the chrome bar's drag region), so this
          mount goes after it — the switcher's index assertion stays green —
          and the body is still the last child. The dropdown lives in the
          sidebar, below the `data-tauri-drag-region="deep"` chrome bar, so it
          cannot collide with the window drag region; its trigger still carries
          `data-tauri-drag-region="false"` for the `SpaceTabs` precedent. */}
      <TargetSwitcher />
      <div className="flex min-h-0 flex-1 flex-col">{children}</div>
    </aside>
  );
}
