import { Bot } from "lucide-react";
import { cn } from "./lib/utils";
import { Button } from "./ui/button";

/** Shared container classes for the expanded floating assistant window
 *  (Task Assistant): ~50% viewport width and ~78% viewport height, anchored
 *  to the bottom-right corner on opaque `bg-popover`. */
export const FLOATING_ASSISTANT_WINDOW_CLASS =
  "fixed bottom-4 right-4 z-30 flex h-[clamp(560px,78vh,calc(100vh-5rem))] w-[clamp(520px,50vw,calc(100vw-2rem))] flex-col overflow-hidden rounded-[28px] border border-m3-outline-variant bg-popover shadow-2xl";

/**
 * Co-planar M3 Expressive Standard Side Sheet for the Task Assistant.
 *
 * From M3 (`containment.md`): on expanded desktop windows, a Standard Side Sheet
 * sits co-planar beside the workspace (max width 400dp) so opening it reflows
 * the Kanban board instead of floating over cards.
 *
 * Uses opaque `bg-popover` and `rounded-[20px]` island geometry matching
 * `TasksBoard`, `SidePane`, and `MenuPanel`.
 */
export const COPLANAR_ASSISTANT_SHEET_CLASS =
  "fixed inset-y-2 right-2 z-30 flex w-[min(388px,calc(100vw-1rem))] flex-col overflow-hidden rounded-[20px] border border-m3-outline-variant bg-popover shadow-2xl xl:static xl:inset-auto xl:z-auto xl:m-1 xl:ml-0 xl:min-h-0 xl:w-[388px] xl:max-w-[400px] xl:shrink-0 xl:shadow-sm";

export interface FloatingAssistantFabProps {
  testId: string;
  label: string;
  title: string;
  disabled?: boolean;
  working?: boolean;
  onClick: () => void;
}

/**
 * M3 Expressive Floating Action Button (`56×56dp`, `16dp` CornerLarge radius,
 * `24dp` icon) using the Tertiary container role so the AI Assistant stands out
 * warmly without competing with primary board CTAs.
 */
export function FloatingAssistantFab({
  testId,
  label,
  title,
  disabled = false,
  working = false,
  onClick,
}: FloatingAssistantFabProps) {
  return (
    <Button
      type="button"
      variant="tertiary"
      size="icon"
      data-testid={testId}
      aria-label={label}
      title={title}
      disabled={disabled}
      onClick={onClick}
      className={cn(
        "m3-morph-fab fixed bottom-4 right-4 z-30 size-14 rounded-[16px] border-0 bg-m3-tertiary-container text-m3-on-tertiary-container shadow-lg transition-[transform,border-radius,filter] duration-200 hover:scale-[1.04] hover:brightness-105 active:scale-[0.96]",
      )}
    >
      <Bot className="size-6" />
      {working ? (
        <span
          aria-hidden="true"
          data-testid={`${testId}-working`}
          className="absolute right-2 top-2 size-2.5 rounded-full bg-emerald-400 ring-2 ring-m3-tertiary-container animate-pulse"
        />
      ) : null}
    </Button>
  );
}
