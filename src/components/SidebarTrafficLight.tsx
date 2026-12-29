import { TRAFFIC_LIGHT_BG_CLASS } from "../hooks/trafficLight";
import { cn } from "./lib/utils";

/** The sidebar's traffic-light vocabulary, including its deliberate idle state.
 *
 * This is intentionally separate from the shared tab `TrafficLightIndicator`
 * type: tabs still have only `working` and `attention`, while every sidebar
 * session row also needs a muted `idle` dot. */
export type SidebarTrafficLightIndicator =
  | "working"
  | "attention"
  | "idle";

/** A small, decorative session-state dot for sidebar rows only.
 *
 * The active/waiting states reuse the tab colours. Idle is muted rather than
 * green or blue so an inactive session does not look like work in progress. */
export function SidebarTrafficLight({
  indicator,
}: {
  indicator: SidebarTrafficLightIndicator;
}) {
  return (
    <span
      data-testid="sidebar-session-indicator"
      data-indicator={indicator}
      aria-hidden="true"
      className={cn(
        "pointer-events-none size-2 shrink-0 rounded-full",
        indicator === "idle"
          ? "bg-current/30"
          : TRAFFIC_LIGHT_BG_CLASS[indicator],
      )}
    />
  );
}
