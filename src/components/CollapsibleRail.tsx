import type { ReactNode } from "react";

/**
 * Indented left-bordered container shared by expanded `WorkingGroupCard` and
 * `SubagentDelegatingCard` blocks, with a clickable vertical rail along the
 * border so long expanded blocks can be collapsed from anywhere along their
 * height without scrolling back to the header.
 */
export function CollapsibleRail({
  onCollapse,
  label,
  dataDelegatingFlyout,
  children,
}: {
  onCollapse: () => void;
  label: string;
  dataDelegatingFlyout?: boolean;
  children: ReactNode;
}) {
  return (
    <div
      {...(dataDelegatingFlyout ? { "data-delegating-flyout": "" } : undefined)}
      className="relative ml-2 mt-1 border-l border-border pl-3.5"
    >
      <button
        type="button"
        onClick={onCollapse}
        aria-label={label}
        title={label}
        data-testid="collapsible-rail"
        className="group/rail absolute inset-y-0 -left-2 flex w-4 cursor-pointer justify-center focus-visible:outline-none"
      >
        <span
          aria-hidden
          className="h-full w-0.5 bg-transparent transition-colors group-hover/rail:bg-foreground-subtle group-focus-visible/rail:bg-foreground-subtle"
        />
      </button>
      <div className="space-y-2">{children}</div>
    </div>
  );
}
