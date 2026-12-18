import { useState, type ReactElement } from "react";
import { Trash2Icon } from "lucide-react";

import type { SessionHandoffMode, WorkflowEdgeDto } from "../../lib/tauri";
import { useWorkflowGraph } from "../../store/workflowGraph";
import { MutedCaption } from "../MutedCaption";
import { Button } from "../ui/button";
import { Input } from "../ui/input";
import { Switch } from "../ui/switch";
import { cn } from "../lib/utils";
import { PANEL_ROW, PANEL_SECTION } from "./settingsStyles";

export interface EdgeSettingsBodyProps {
  spacePath: string;
  edge: WorkflowEdgeDto;
  sourceLabel: string;
  targetLabel: string;
  onDeleted: () => void;
}

const SESSION_MODES: { value: SessionHandoffMode; label: string; hint: string }[] = [
  {
    value: "new",
    label: "New session",
    hint: "Starts a fresh Session with clean context at the destination Stage.",
  },
  {
    value: "keep",
    label: "Keep session",
    hint: "Reuses the Task's Session, updates its Stage, and sends the next prompt.",
  },
  {
    value: "compact",
    label: "Keep & compact",
    hint: "Updates the Session's Stage, compacts history first, then sends the next prompt.",
  },
];

export function EdgeSettingsBody({
  spacePath,
  edge,
  sourceLabel,
  targetLabel,
  onDeleted,
}: EdgeSettingsBodyProps): ReactElement {
  const updateEdge = useWorkflowGraph((s) => s.updateEdge);
  const deleteEdge = useWorkflowGraph((s) => s.deleteEdge);
  const [outcomeDraft, setOutcomeDraft] = useState<string | null>(null);

  const displayedOutcome = outcomeDraft ?? edge.outcome ?? "";
  const activeModeMeta =
    SESSION_MODES.find((m) => m.value === edge.sessionMode) ?? SESSION_MODES[0];

  const commitOutcome = async (value: string) => {
    setOutcomeDraft(null);
    const trimmed = value.trim();
    const next = trimmed.length > 0 ? trimmed : null;
    if (next === edge.outcome) return;
    await updateEdge({ spacePath, edgeId: edge.id, outcome: next });
  };

  return (
    <div className="flex flex-col gap-4" data-testid="edge-settings-body">
      <div className={PANEL_SECTION}>
        <MutedCaption className="text-ui-xs">
          {sourceLabel}
          {edge.sourcePort !== "out" ? ` (port ${edge.sourcePort})` : ""} → {targetLabel}
        </MutedCaption>
      </div>

      {edge.sourceKind === "stage" && (
        <>
          <div className={PANEL_SECTION}>
            <div className={PANEL_ROW}>
              <label
                htmlFor="edge-auto-switch"
                className="text-ui-sm font-medium text-foreground"
              >
                Continue automatically
              </label>
              <Switch
                id="edge-auto-switch"
                checked={edge.auto}
                onCheckedChange={(checked) =>
                  void updateEdge({ spacePath, edgeId: edge.id, auto: checked })
                }
                aria-label="Continue automatically"
              />
            </div>
            <MutedCaption>
              {edge.auto
                ? "Automatically moves the Task along this connection when the Session finishes."
                : "Manual transition — waits for you to advance the Task on the board."}
            </MutedCaption>
          </div>

          <div className={PANEL_SECTION}>
            <div className="text-ui-sm font-medium text-foreground">Session handoff</div>
            <div className="grid grid-cols-1 gap-1.5" role="radiogroup" aria-label="Session handoff">
              {SESSION_MODES.map((m) => {
                const active = edge.sessionMode === m.value;
                return (
                  <button
                    key={m.value}
                    type="button"
                    role="radio"
                    aria-checked={active}
                    onClick={() =>
                      void updateEdge({
                        spacePath,
                        edgeId: edge.id,
                        sessionMode: m.value,
                      })
                    }
                    className={cn(
                      "rounded-lg border px-2.5 py-1.5 text-left text-ui-xs transition-colors",
                      active
                        ? "border-brand bg-brand/10 font-medium text-foreground"
                        : "border-card-border bg-background/50 text-foreground-subtle hover:border-border-hover hover:text-foreground",
                    )}
                  >
                    {m.label}
                  </button>
                );
              })}
            </div>
            <MutedCaption>{activeModeMeta.hint}</MutedCaption>
          </div>

          <div className={PANEL_SECTION}>
            <label
              htmlFor="edge-outcome-input"
              className="text-ui-sm font-medium text-foreground"
            >
              When to follow
            </label>
            <MutedCaption>
              Always follows by default. Pick a condition only if this Stage has multiple
              outgoing connections and should branch on what the agent reports.
            </MutedCaption>
            <div className="flex flex-wrap gap-1">
              <button
                type="button"
                onClick={() => void commitOutcome("")}
                className={cn(
                  "rounded-full border px-2 py-0.5 text-[11px] transition-colors",
                  edge.outcome === null
                    ? "border-brand bg-brand/15 font-medium text-foreground"
                    : "border-card-border text-foreground-subtle hover:border-border-hover",
                )}
              >
                Always (default)
              </button>
              {(["success", "failed", "blocked"] as const).map((suggestion) => (
                <button
                  key={suggestion}
                  type="button"
                  onClick={() => void commitOutcome(suggestion)}
                  className={cn(
                    "rounded-full border px-2 py-0.5 text-[11px] transition-colors",
                    edge.outcome === suggestion
                      ? "border-brand bg-brand/15 font-medium text-foreground"
                      : "border-card-border text-foreground-subtle hover:border-border-hover",
                  )}
                >
                  Only if {suggestion}
                </button>
              ))}
            </div>
            <Input
              id="edge-outcome-input"
              value={displayedOutcome}
              onChange={(e) => setOutcomeDraft(e.target.value)}
              onBlur={() => void commitOutcome(displayedOutcome)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void commitOutcome(displayedOutcome);
              }}
              placeholder="Custom outcome (leave blank for always)"
              className="h-8 text-ui-sm"
            />
          </div>
        </>
      )}

      <div className="border-t border-card-border pt-3">
        <Button
          type="button"
          variant="outline"
          size="sm"
          className="w-full text-destructive hover:bg-destructive/10 hover:text-destructive"
          onClick={async () => {
            await deleteEdge(spacePath, edge.id);
            onDeleted();
          }}
        >
          <Trash2Icon className="mr-1.5 size-3.5" />
          Delete connection
        </Button>
      </div>
    </div>
  );
}
