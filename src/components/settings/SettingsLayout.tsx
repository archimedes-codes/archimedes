import { useEffect, useRef, useState } from "react";
import type { ReactElement, ReactNode, RefObject } from "react";
import { ArrowLeftIcon, ChevronRightIcon } from "lucide-react";

import { cn } from "@/components/lib/utils";
import { Button } from "@/components/ui/button";
import { useSettingsNavigation } from "@/store/settingsNavigation";

const HIGHLIGHT_MS = 1800;

/**
 * Watches the Settings navigation store for a jump targeting `settingId`.
 * When matched, scrolls the element into view and sets `highlighted = true`
 * for a brief M3 tonal wash so the user immediately sees where search landed.
 */
export function useSettingsHighlight<T extends HTMLElement = HTMLDivElement>(
  settingId?: string,
): { ref: RefObject<T | null>; highlighted: boolean } {
  const ref = useRef<T | null>(null);
  const focusTarget = useSettingsNavigation((s) => s.focusTarget);
  const clearFocusTarget = useSettingsNavigation((s) => s.clearFocusTarget);
  const [highlighted, setHighlighted] = useState(false);

  const matchedToken =
    settingId && focusTarget?.controlId === settingId ? focusTarget.token : null;

  useEffect(() => {
    if (matchedToken === null) return;
    setHighlighted(true);
    const el = ref.current;
    if (el && typeof el.scrollIntoView === "function") {
      el.scrollIntoView({ block: "center", behavior: "smooth" });
    }
    const timer = window.setTimeout(() => {
      setHighlighted(false);
      // Clear only if no newer jump superseded this one.
      if (useSettingsNavigation.getState().focusTarget?.token === matchedToken) {
        clearFocusTarget();
      }
    }, HIGHLIGHT_MS);
    return () => window.clearTimeout(timer);
  }, [matchedToken, clearFocusTarget]);

  return { ref, highlighted };
}

/**
 * Consistent page header rendered at the top of every Settings section:
 * emphasized title + concise one-line subtitle on the left, optional action
 * controls (at most one primary action) aligned right, separated by a quiet
 * outline-variant rule.
 */
export function SettingsPageHeader({
  title,
  subtitle,
  actions,
}: {
  title: string;
  subtitle?: string;
  actions?: ReactNode;
}): ReactElement {
  return (
    <header className="mb-6 flex flex-wrap items-start justify-between gap-4 border-b border-m3-outline-variant pb-4">
      <div className="min-w-0 flex-1">
        <h1 className="m3-headline-small-emph text-foreground">{title}</h1>
        {subtitle ? (
          <p className="mt-1 text-ui-sm text-foreground-subtle">{subtitle}</p>
        ) : null}
      </div>
      {actions ? (
        <div className="flex shrink-0 flex-wrap items-center gap-2">{actions}</div>
      ) : null}
    </header>
  );
}

/**
 * A titled group of related preference rows or management controls.
 * Uses quiet uppercase M3 typography and generous spacing rather than nested boxes.
 */
export function SettingsSectionGroup({
  title,
  description,
  action,
  children,
  className,
}: {
  title: string;
  description?: ReactNode;
  action?: ReactNode;
  children: ReactNode;
  className?: string;
}): ReactElement {
  return (
    <section className={cn("space-y-2.5", className)}>
      <div className="flex flex-wrap items-baseline justify-between gap-2 px-1">
        <div className="min-w-0">
          <h2 className="m3-label-medium-emph uppercase tracking-[0.08em] text-foreground-subtle">
            {title}
          </h2>
          {description ? (
            <p className="mt-0.5 text-ui-sm text-foreground-subtle">
              {description}
            </p>
          ) : null}
        </div>
        {action ? <div className="shrink-0">{action}</div> : null}
      </div>
      {children}
    </section>
  );
}

/**
 * Progressive disclosure row for advanced configuration, diagnostics, or
 * secondary technical metadata (paths, raw permissions, file notes).
 * Supports external expansion when global search jumps to a hidden control.
 */
export function SettingsDisclosure({
  label,
  summary,
  defaultOpen = false,
  forceOpen,
  forceOpenToken,
  settingId,
  children,
  className,
}: {
  label: ReactNode;
  summary?: ReactNode;
  defaultOpen?: boolean;
  /** Forces the disclosure open (e.g. search jump). */
  forceOpen?: boolean;
  /** Monotonic token so repeating the same search jump reopens a closed disclosure. */
  forceOpenToken?: number;
  settingId?: string;
  children: ReactNode;
  className?: string;
}): ReactElement {
  const [open, setOpen] = useState(defaultOpen);
  const { ref, highlighted } = useSettingsHighlight<HTMLDivElement>(settingId);

  useEffect(() => {
    if (forceOpen) setOpen(true);
  }, [forceOpen, forceOpenToken]);

  return (
    <div
      ref={ref}
      data-setting-id={settingId}
      className={cn(
        "border-t border-m3-outline-variant/80 first:border-t-0",
        highlighted && "settings-focus-highlight",
        className,
      )}
    >
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="flex w-full items-center justify-between gap-3 py-2.5 text-left text-ui-sm text-foreground transition-colors hover:text-foreground"
      >
        <span className="flex min-w-0 items-center gap-2 font-medium">
          <ChevronRightIcon
            className={cn(
              "size-4 shrink-0 text-foreground-subtle transition-transform duration-150",
              open && "rotate-90",
            )}
            aria-hidden="true"
          />
          <span className="truncate">{label}</span>
        </span>
        {summary ? (
          <span className="shrink-0 text-ui-xs text-foreground-subtle">
            {summary}
          </span>
        ) : null}
      </button>
      {open ? <div className="pb-3.5 pl-6">{children}</div> : null}
    </div>
  );
}

export type StatusTone = "neutral" | "success" | "warning" | "destructive";

const DOT_TONES: Record<StatusTone, string> = {
  neutral: "bg-foreground-subtlest",
  success: "bg-success",
  warning: "bg-warning",
  destructive: "bg-destructive",
};

const TEXT_TONES: Record<StatusTone, string> = {
  neutral: "text-foreground-subtle",
  success: "text-success",
  warning: "text-warning",
  destructive: "text-destructive",
};

/** Restrained status indicator: small dot + crisp label, reserving strong hues for real states. */
export function SettingsStatusIndicator({
  tone = "neutral",
  children,
  title,
  className,
}: {
  tone?: StatusTone;
  children: ReactNode;
  title?: string;
  className?: string;
}): ReactElement {
  return (
    <span
      title={title}
      className={cn(
        "inline-flex items-center gap-1.5 text-ui-xs font-medium",
        TEXT_TONES[tone],
        className,
      )}
    >
      <span
        aria-hidden="true"
        className={cn("size-2 shrink-0 rounded-full", DOT_TONES[tone])}
      />
      <span>{children}</span>
    </span>
  );
}

/**
 * Responsive master-detail container shared by management surfaces (Agents,
 * Skills, Sources, Models). On desktop widths both panes sit side by side;
 * on narrow windows the detail pane replaces the list with a Back bar.
 */
export function SettingsSplitView({
  list,
  detail,
  hasSelection,
  onBack,
  backLabel = "Back",
  listWidthClass = "md:w-[290px] lg:w-[330px]",
  className,
}: {
  list: ReactNode;
  detail: ReactNode;
  /** Controls narrow-viewport switching: when true, detail replaces list on `< md`. */
  hasSelection: boolean;
  onBack?: () => void;
  backLabel?: string;
  listWidthClass?: string;
  className?: string;
}): ReactElement {
  return (
    <div
      className={cn(
        "flex min-h-[420px] flex-col overflow-hidden rounded-[20px] border border-card-border bg-panel md:flex-row",
        className,
      )}
    >
      <div
        className={cn(
          "flex min-w-0 shrink-0 flex-col md:border-r md:border-m3-outline-variant",
          listWidthClass,
          hasSelection ? "hidden md:flex" : "flex w-full",
        )}
      >
        {list}
      </div>
      <div
        className={cn(
          "min-w-0 flex-1 flex-col",
          hasSelection ? "flex" : "hidden md:flex",
        )}
      >
        {hasSelection && onBack ? (
          <div className="flex items-center border-b border-m3-outline-variant px-4 py-2 md:hidden">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={onBack}
              className="gap-1.5 px-2 text-ui-sm text-foreground-subtle hover:text-foreground"
            >
              <ArrowLeftIcon className="size-3.5" aria-hidden="true" />
              {backLabel}
            </Button>
          </div>
        ) : null}
        {detail}
      </div>
    </div>
  );
}
