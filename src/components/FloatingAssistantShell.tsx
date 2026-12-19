import { useState } from "react";
import { Bot, MessageSquareIcon, PlusIcon } from "lucide-react";
import { cn } from "./lib/utils";
import { Button } from "./ui/button";

/** Shared container classes for the floating assistant popup (Task Assistant):
 *  taller and wider than the Mail Reply compose popup, anchored to the
 *  bottom-right corner on opaque `bg-popover` with M3 `CornerExtraLarge` (28px). */
/**
 * THE CLAMP FLOORS ARE BOUNDED BY THE VIEWPORT, and that is the fix rather than a
 * tweak to the numbers. `clamp(600px, 82vh, …)` cannot go below 600px, so in a window
 * shorter than that the box is taller than the viewport AND anchored 1.25rem off the
 * bottom — which pushes the header, and with it the expand and minimize controls, above
 * the top edge. The 560px width floor does the same thing horizontally.
 *
 * `min()` is the shape `COPLANAR_ASSISTANT_SHEET_CLASS` twelve lines below already uses
 * (`w-[min(388px,calc(100vw-1rem))]`), so this is the in-repo rule applied to the one
 * class that had no bound: the floor survives while the viewport allows it and yields
 * when it does not. The `max()` upper bound is unchanged, and `max-w`/`max-h` are kept
 * as well because a clamp's own preferred value is still not a ceiling a very wide or
 * very short viewport can be trusted to respect.
 */
export const FLOATING_ASSISTANT_WINDOW_CLASS =
  "fixed bottom-5 right-5 z-40 flex h-[min(clamp(600px,82vh,calc(100vh-3rem)),calc(100vh-2.5rem))] max-h-[calc(100vh-2.5rem)] w-[min(clamp(560px,54vw,840px),calc(100vw-2.5rem))] max-w-[calc(100vw-2.5rem)] flex-col overflow-hidden rounded-[28px] border border-m3-outline-variant bg-popover shadow-2xl transition-all duration-[var(--m3-dur-fast-spatial)] ease-[var(--m3-ease-fast-spatial)]";

/** Full-viewport expanded state for the floating assistant popup. */
export const FLOATING_ASSISTANT_EXPANDED_CLASS =
  "fixed inset-5 z-40 flex flex-col overflow-hidden rounded-[28px] border border-m3-outline-variant bg-popover shadow-2xl transition-all duration-[var(--m3-dur-fast-spatial)] ease-[var(--m3-ease-fast-spatial)]";

/**
 * Co-planar M3 Expressive Standard Side Sheet (retained for surfaces that dock
 * beside their workspace).
 */
export const COPLANAR_ASSISTANT_SHEET_CLASS =
  "fixed inset-y-2 right-2 z-30 flex w-[min(388px,calc(100vw-1rem))] flex-col overflow-hidden rounded-[20px] border border-m3-outline-variant bg-popover shadow-2xl xl:static xl:inset-auto xl:z-auto xl:m-1 xl:ml-0 xl:min-h-0 xl:w-[388px] xl:max-w-[400px] xl:shrink-0 xl:shadow-sm";

export interface RecentAssistantSessionItem {
  id: string;
  title: string;
  subtitle?: string;
}

export interface FloatingAssistantFabProps {
  testId: string;
  label: string;
  title: string;
  disabled?: boolean;
  working?: boolean;
  onClick: () => void;
  /** Up to 3 recent sessions shown as an M3 Expressive FAB menu above the FAB. */
  recentSessions?: readonly RecentAssistantSessionItem[];
  onHoverOpen?: () => void;
  onResumeSession?: (sessionId: string) => void;
  onNewSession?: () => void;
}

/**
 * M3 Expressive Floating Action Button (`56×56dp`, `16dp` CornerLarge radius,
 * `24dp` icon) using the Tertiary container role. When `onResumeSession` is
 * supplied, hovering expands a genuine **M3 Expressive FAB menu** (`fabs.md`):
 * trailing-aligned, content-hugging `CornerFull` (`rounded-full`) tonal pills
 * (`48dp` height, icon + label, `tertiary-container` fill) with the FAB itself
 * morphing to a contrasting `rounded-full` `tertiary` fill while open.
 */
export function FloatingAssistantFab({
  testId,
  label,
  title,
  disabled = false,
  working = false,
  onClick,
  recentSessions,
  onHoverOpen,
  onResumeSession,
  onNewSession,
}: FloatingAssistantFabProps) {
  const [hovered, setHovered] = useState(false);
  // THE KEYBOARD PATH, which the hover-only gate did not have. The items are real
  // `<button>`s, so they are already tabbable — but a menu that only a POINTER can
  // open is a menu a keyboard user cannot reach, and tabbing from the FAB into an
  // item would have closed it before the keypress landed. `focused` is focus-WITHIN
  // (not focus), so moving focus between the FAB and an item keeps the menu up and
  // only leaving the whole widget closes it.
  const [focused, setFocused] = useState(false);
  const items = recentSessions?.slice(0, 3) ?? [];
  const showMenu =
    !disabled &&
    (hovered || focused) &&
    Boolean(onResumeSession) &&
    (items.length > 0 || Boolean(onNewSession));

  return (
    <div
      className="fixed bottom-4 right-4 z-30 flex flex-col items-end"
      onMouseEnter={() => {
        if (disabled) return;
        setHovered(true);
        onHoverOpen?.();
      }}
      onMouseLeave={() => setHovered(false)}
      onFocus={() => {
        if (disabled) return;
        setFocused(true);
        onHoverOpen?.();
      }}
      onBlur={(e) => {
        // focus WITHIN: the widget closes only when focus leaves it entirely.
        // `relatedTarget` is null when focus goes to the document, which is also
        // a leave — both arms close it.
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
          setFocused(false);
        }
      }}
    >
      {showMenu && (
        // THE FOCUS STATE IS A BACKGROUND AND AN OUTLINE COLOUR, and not a ring,
        // because `src/styles/base.css` kills `outline` AND `box-shadow` with
        // `!important` on every element — a ring-based fix would not survive that
        // reset at all, and a `ring` utility IS a box-shadow in this codebase. What is
        // left that a keyboard user can see is a tonal change, which is also the M3
        // answer: `m3-secondary-container` is the state layer these pills already use
        // for hover. `outline-2` with no `outline: none` is the second half — the
        // global rule removes the outline's WIDTH-agnostic default, so an explicit
        // colour plus width is what actually paints.
        <div
          data-testid={`${testId}-recent-menu`}
          role="menu"
          aria-label="Recent sessions"
          className="flex flex-col items-end gap-2 pb-3"
        >
          {items.map((item) => (
            <button
              key={item.id}
              type="button"
              role="menuitem"
              data-testid={`${testId}-recent-item`}
              onClick={(e) => {
                e.stopPropagation();
                setHovered(false);
                onResumeSession?.(item.id);
              }}
              className="m3-morph-pill inline-flex h-12 max-w-[min(360px,calc(100vw-3rem))] cursor-pointer items-center gap-3 rounded-full bg-m3-tertiary-container px-5 text-left text-m3-on-tertiary-container shadow-lg transition-all duration-[var(--m3-dur-fast-spatial)] ease-[var(--m3-ease-fast-spatial)] hover:scale-[1.02] hover:brightness-110 active:scale-[0.98] focus-visible:bg-m3-secondary-container focus-visible:outline-2 focus-visible:outline-m3-outline"
            >
              <MessageSquareIcon className="size-4 shrink-0 opacity-85" />
              <span className="min-w-0 truncate m3-label-large-emph">
                {item.title}
              </span>
              {item.subtitle && (
                <span className="shrink-0 m3-label-medium opacity-75">
                  {item.subtitle}
                </span>
              )}
            </button>
          ))}

          {onNewSession && (
            <button
              type="button"
              role="menuitem"
              onClick={(e) => {
                e.stopPropagation();
                setHovered(false);
                onNewSession();
              }}
              className="m3-morph-pill inline-flex h-12 cursor-pointer items-center gap-2.5 rounded-full bg-m3-tertiary-container px-5 m3-label-large-emph text-m3-on-tertiary-container shadow-lg transition-all duration-[var(--m3-dur-fast-spatial)] ease-[var(--m3-ease-fast-spatial)] hover:scale-[1.02] hover:brightness-110 active:scale-[0.98] focus-visible:bg-m3-secondary-container focus-visible:outline-2 focus-visible:outline-m3-outline"
            >
              <PlusIcon className="size-4 shrink-0" />
              <span>New session</span>
            </button>
          )}
        </div>
      )}

      <Button
        type="button"
        variant="tertiary"
        size="icon"
        data-testid={testId}
        aria-label={label}
        title={title}
        aria-expanded={showMenu}
        aria-haspopup="menu"
        disabled={disabled}
        onClick={onClick}
        className={cn(
          "m3-morph-fab relative size-14 border-0 shadow-lg transition-[transform,border-radius,background-color,color,filter] duration-[var(--m3-dur-fast-spatial)] ease-[var(--m3-ease-fast-spatial)] hover:scale-[1.04] active:scale-[0.96]",
          showMenu
            ? "rounded-full bg-m3-tertiary text-m3-on-tertiary"
            : "rounded-[16px] bg-m3-tertiary-container text-m3-on-tertiary-container hover:brightness-105",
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
    </div>
  );
}
