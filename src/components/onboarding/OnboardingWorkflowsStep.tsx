import { useState, type ReactElement } from "react";
import {
  ArrowRightIcon,
  BookmarkCheckIcon,
  BookmarkPlusIcon,
  SparklesIcon,
  TerminalIcon,
  ZapIcon,
} from "lucide-react";
import { DEFAULT_WORKFLOW_DOCUMENT } from "@/lib/onboarding";
import { useWorkflows } from "@/store/workflows";
import { useOnboarding } from "@/store/onboarding";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { cn } from "@/components/lib/utils";

const darkModeExample: Record<string, string> = {
  backlog:
    "Capture the request: add a dark theme that follows the system setting.",
  research: "Find where the app defines colors and how it saves preferences.",
  approved: "Plan the palette, theme switch and contrast checks.",
  doing: "Implement the switch and test both themes.",
  done: "Review the delivered change against the plan.",
  archive: "Keep the completed task and its decisions for future reference.",
};

export default function OnboardingWorkflowsStep(): ReactElement {
  const applyDefaultWorkflow = useOnboarding((s) => s.applyDefaultWorkflow);
  const setApplyDefaultWorkflow = useOnboarding(
    (s) => s.setApplyDefaultWorkflow,
  );
  const presets = useWorkflows((s) => s.presets);
  const savePreset = useWorkflows((s) => s.savePreset);

  const [selectedNodeId, setSelectedNodeId] = useState<string>("research");

  const alreadySaved = presets.some(
    (p) =>
      p.name.toLowerCase() === DEFAULT_WORKFLOW_DOCUMENT.name.toLowerCase(),
  );

  const selectedNode =
    DEFAULT_WORKFLOW_DOCUMENT.nodes.find((n) => n.id === selectedNodeId) ??
    DEFAULT_WORKFLOW_DOCUMENT.nodes[0]!;
  const outgoingEdges = DEFAULT_WORKFLOW_DOCUMENT.edges.filter(
    (e) => e.from === selectedNode.id,
  );
  const outgoingLabels = outgoingEdges
    .map(
      (edge) =>
        DEFAULT_WORKFLOW_DOCUMENT.nodes.find((n) => n.id === edge.to)?.label ??
        edge.to,
    )
    .filter(Boolean);

  return (
    <div className="space-y-6" data-testid="onboarding-step-workflows">
      <p className="text-ui-base leading-6">
        Imagine adding dark mode to a project. A Task card holds your goal,
        sessions and plans. Its Workflow tells Archimedes what to do at each
        stage. Select a stage to follow the example.
      </p>

      {/* Default workflow interactive preview */}
      <div className="rounded-[var(--m3-shape-xl)] bg-m3-surface-low p-4 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <div className="flex items-center gap-2">
              <h3 className="m3-title-medium-emph text-foreground">
                Default workflow
              </h3>
              <Badge variant="outline">
                {DEFAULT_WORKFLOW_DOCUMENT.nodes.length} stages ·{" "}
                {DEFAULT_WORKFLOW_DOCUMENT.edges.length} edges
              </Badge>
            </div>
            <p className="mt-1 text-ui-sm text-foreground-subtle">
              {DEFAULT_WORKFLOW_DOCUMENT.description}
            </p>
          </div>
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() =>
              savePreset(
                DEFAULT_WORKFLOW_DOCUMENT.name,
                DEFAULT_WORKFLOW_DOCUMENT,
              )
            }
          >
            {alreadySaved ? (
              <>
                <BookmarkCheckIcon className="size-3.5 text-primary" />
                Saved in library
              </>
            ) : (
              <>
                <BookmarkPlusIcon className="size-3.5" />
                Save to library
              </>
            )}
          </Button>
        </div>

        {/* Visual pipeline */}
        <div
          className="flex flex-wrap items-center gap-2"
          role="listbox"
          aria-label="Default workflow stages"
        >
          {DEFAULT_WORKFLOW_DOCUMENT.nodes.map((node, idx) => {
            const isSelected = node.id === selectedNode.id;
            return (
              <div key={node.id} className="flex items-center gap-2">
                <button
                  type="button"
                  role="option"
                  aria-selected={isSelected}
                  onClick={() => setSelectedNodeId(node.id)}
                  className={cn(
                    "m3-morph-pill flex min-h-12 flex-col justify-center gap-1.5 rounded-xl px-3 py-2 text-left",
                    isSelected
                      ? "bg-m3-primary-container text-m3-on-primary-container"
                      : "bg-background text-foreground hover:bg-hover",
                  )}
                >
                  <span className="text-ui-sm font-medium">{node.label}</span>
                  <div className="flex flex-wrap items-center gap-1">
                    {node.auto && (
                      <span className="inline-flex items-center gap-0.5 rounded bg-panel px-1.5 py-0.5 text-[11px] text-foreground-subtle">
                        <ZapIcon className="size-3 text-primary" />
                        Auto
                      </span>
                    )}
                    {node.skill && (
                      <span className="inline-flex items-center gap-0.5 rounded bg-panel px-1.5 py-0.5 font-mono text-[11px] text-foreground-subtle">
                        <SparklesIcon className="size-3 text-primary" />$
                        {node.skill}
                      </span>
                    )}
                    {node.promptPrefix && (
                      <span className="inline-flex items-center gap-0.5 rounded bg-panel px-1.5 py-0.5 text-[11px] text-foreground-subtle">
                        <TerminalIcon className="size-3" />
                        Prompt
                      </span>
                    )}
                  </div>
                </button>
                {idx < DEFAULT_WORKFLOW_DOCUMENT.nodes.length - 1 && (
                  <ArrowRightIcon
                    className="size-3.5 shrink-0 text-foreground-subtle"
                    aria-hidden="true"
                  />
                )}
              </div>
            );
          })}
        </div>

        {/* Selected stage inspector */}
        <div
          className="rounded-xl bg-background p-4 text-ui-sm"
          data-testid="default-workflow-stage-detail"
          aria-live="polite"
        >
          <p className="m3-title-medium-emph mb-3">
            {darkModeExample[selectedNode.id]}
          </p>
          <div className="flex flex-wrap items-center gap-2 font-medium text-foreground">
            <span>{selectedNode.label}</span>
            <span className="font-mono text-foreground-subtle">
              ({selectedNode.id})
            </span>
            {outgoingLabels.length > 0 && (
              <span className="text-foreground-subtle">
                → {outgoingLabels.join(", ")}
              </span>
            )}
          </div>
          <div className="mt-1.5 flex flex-wrap gap-x-4 gap-y-1 text-foreground-subtle">
            <span>
              Skill:{" "}
              <span className="font-mono text-foreground">
                {selectedNode.skill ? `$${selectedNode.skill}` : "None"}
              </span>
            </span>
            <span>
              Auto-advance:{" "}
              <span className="text-foreground">
                {selectedNode.auto ? "On" : "Off"}
              </span>
            </span>
            {selectedNode.promptPrefix && (
              <span>
                Extra prompt:{" "}
                <span className="font-mono text-foreground">
                  {selectedNode.promptPrefix}
                </span>
              </span>
            )}
          </div>
        </div>

        {/* Apply-to-first-space opt-in */}
        <label className="flex cursor-pointer items-center gap-2.5 text-ui-base text-foreground">
          <input
            type="checkbox"
            checked={applyDefaultWorkflow}
            onChange={(e) => setApplyDefaultWorkflow(e.target.checked)}
            className="size-4 accent-primary"
          />
          <span>
            Apply the <span className="font-medium">Default</span> workflow when
            I open a new Space
          </span>
        </label>
      </div>
    </div>
  );
}
