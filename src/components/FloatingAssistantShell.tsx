import { Bot } from "lucide-react";
import { cn } from "./lib/utils";
import { Button } from "./ui/button";

/** Shared container classes for the expanded floating assistant window
 *  (Task Assistant and Mail Assistant): ~50% viewport width and ~78% viewport
 *  height, anchored to the bottom-right corner. */
export const FLOATING_ASSISTANT_WINDOW_CLASS =
  "fixed bottom-4 right-4 z-30 flex h-[clamp(560px,78vh,calc(100vh-5rem))] w-[clamp(520px,50vw,calc(100vw-2rem))] flex-col overflow-hidden rounded-2xl border border-border bg-chat shadow-2xl";

export interface FloatingAssistantFabProps {
  testId: string;
  label: string;
  title: string;
  disabled?: boolean;
  working?: boolean;
  onClick: () => void;
}

/** Floating bottom-right launcher shown while an assistant is minimized. */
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
      variant="default"
      size="icon"
      data-testid={testId}
      aria-label={label}
      title={title}
      disabled={disabled}
      onClick={onClick}
      className={cn(
        "fixed bottom-4 right-4 z-30 size-12 rounded-full border-0 bg-primary text-primary-foreground shadow-lg transition-transform hover:scale-105 active:scale-95",
      )}
    >
      <Bot className="size-5" />
      {working ? (
        <span
          aria-hidden="true"
          data-testid={`${testId}-working`}
          className="absolute right-1.5 top-1.5 size-2.5 rounded-full bg-emerald-400 ring-2 ring-primary animate-pulse"
        />
      ) : null}
    </Button>
  );
}
