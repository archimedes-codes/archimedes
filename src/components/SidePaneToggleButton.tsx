import { PanelRightCloseIcon, PanelRightOpenIcon } from "lucide-react";
import { useSidePane } from "../store/sidePane";
import { Button } from "./ui/button";

export function SidePaneToggleButton({ visible }: { visible: boolean }) {
  const open = useSidePane((s) => s.open);
  const toggle = useSidePane((s) => s.toggle);

  if (!visible) return null;

  const label = open ? "Hide sidebar" : "Show sidebar";

  return (
    <Button
      type="button"
      variant="ghost"
      size="icon-sm"
      data-testid="toggle-side-pane"
      aria-label={label}
      aria-pressed={open}
      title={label}
      onClick={toggle}
      className="mr-1 shrink-0 text-foreground-subtle hover:bg-surface-hover hover:text-foreground"
    >
      {open ? (
        <PanelRightCloseIcon className="size-4" />
      ) : (
        <PanelRightOpenIcon className="size-4" />
      )}
    </Button>
  );
}
