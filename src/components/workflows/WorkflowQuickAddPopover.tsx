import { useState, type FormEvent, type ReactElement } from "react";
import {
  ArrowRightIcon,
  GitForkIcon,
  PlusIcon,
  RepeatIcon,
  SparklesIcon,
  XIcon,
} from "lucide-react";

import type { SkillInfo, StageDto } from "../../lib/tauri";
import { Button } from "../ui/button";
import { Input } from "../ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../ui/select";

export interface WorkflowQuickAddPopoverProps {
  anchor: { x: number; y: number };
  stages: StageDto[];
  skills: SkillInfo[];
  /** Exclude this stage from "Connect existing" (no self-loop). */
  excludeStageSlug?: string | null;
  /** Is there a SOURCE to connect from? `connectQuickAddStage` returns `null` when the
   *  quick-add was opened with no `sourceId` / `sourceKind` (the dock's own entry point
   *  does exactly that), and the caller's callback then closes the popover as though the
   *  connect had succeeded. Offering the section on that state is a control that can
   *  only do nothing, so the section is gated on this as well as on the candidate list. */
  canConnect?: boolean;
  onCreateStage: (label: string, skill: string | null) => Promise<void>;
  onConnectStage: (targetSlug: string) => Promise<void>;
  onCreateAction: (kind: "sequence" | "pull_next") => Promise<void>;
  onClose: () => void;
}

const NO_SKILL_VALUE = "__none__";

export function WorkflowQuickAddPopover({
  anchor,
  stages,
  skills,
  excludeStageSlug = null,
  canConnect = true,
  onCreateStage,
  onConnectStage,
  onCreateAction,
  onClose,
}: WorkflowQuickAddPopoverProps): ReactElement {
  const [name, setName] = useState("");
  const [skill, setSkill] = useState<string>(NO_SKILL_VALUE);
  const [busy, setBusy] = useState(false);

  const connectableStages = stages.filter((s) => s.slug !== excludeStageSlug);

  const handleSubmitNewStage = async (e: FormEvent) => {
    e.preventDefault();
    const trimmed = name.trim();
    if (!trimmed || busy) return;
    setBusy(true);
    try {
      await onCreateStage(trimmed, skill === NO_SKILL_VALUE ? null : skill);
      onClose();
    } finally {
      setBusy(false);
    }
  };

  // Clamp popover position inside the viewport so it never clips off-screen.
  const left = Math.min(Math.max(12, anchor.x), Math.max(12, window.innerWidth - 310));
  const top = Math.min(Math.max(12, anchor.y), Math.max(12, window.innerHeight - 380));

  return (
    <div
      style={{ position: "fixed", left, top, zIndex: 50 }}
      className="nodrag nopan w-72 rounded-2xl border border-card-border bg-inspector p-3 shadow-xl"
      role="dialog"
      aria-label="Add workflow step"
      onClick={(e) => e.stopPropagation()}
    >
      <div className="mb-2 flex items-center justify-between">
        <span className="text-ui-sm font-medium text-foreground">Add next step</span>
        <button
          type="button"
          onClick={onClose}
          aria-label="Close quick add"
          className="inline-flex size-6 items-center justify-center rounded-md text-foreground-subtle hover:bg-surface hover:text-foreground"
        >
          <XIcon className="size-3.5" />
        </button>
      </div>

      <form onSubmit={handleSubmitNewStage} className="space-y-2 border-b border-card-border pb-3">
        <div className="text-[11px] font-medium uppercase tracking-wide text-foreground-subtlest">
          New Stage
        </div>
        <Input
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder="Stage name (e.g. QA Review)"
          className="h-8 text-ui-sm"
          autoFocus
        />
        <div className="flex items-center gap-1.5">
          <Select value={skill} onValueChange={setSkill}>
            <SelectTrigger className="h-8 flex-1 text-ui-xs" aria-label="Skill for new stage">
              <SparklesIcon className="mr-1 size-3 text-foreground-subtlest" />
              <SelectValue placeholder="No skill" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={NO_SKILL_VALUE}>No skill</SelectItem>
              {skills.map((s) => (
                <SelectItem key={s.name} value={s.name}>
                  {s.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Button type="submit" size="sm" disabled={!name.trim() || busy} className="h-8 px-2.5">
            <PlusIcon className="mr-1 size-3.5" />
            Add
          </Button>
        </div>
      </form>

      <div className="mt-2.5 space-y-1.5 border-b border-card-border pb-3">
        <div className="text-[11px] font-medium uppercase tracking-wide text-foreground-subtlest">
          Actions (Ralph loop)
        </div>
        <button
          type="button"
          disabled={busy}
          onClick={async () => {
            setBusy(true);
            try {
              await onCreateAction("sequence");
              onClose();
            } finally {
              setBusy(false);
            }
          }}
          className="flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-left text-ui-xs text-foreground transition-colors hover:bg-surface"
        >
          <GitForkIcon className="size-3.5 shrink-0 text-brand" />
          <div className="min-w-0 flex-1">
            <div className="font-medium">Then (Sequence)</div>
            <div className="text-[11px] text-foreground-subtlest">
              2 ordered outputs (e.g. Archive, then Pull next)
            </div>
          </div>
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={async () => {
            setBusy(true);
            try {
              await onCreateAction("pull_next");
              onClose();
            } finally {
              setBusy(false);
            }
          }}
          className="flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-left text-ui-xs text-foreground transition-colors hover:bg-surface"
        >
          <RepeatIcon className="size-3.5 shrink-0 text-brand" />
          <div className="min-w-0 flex-1">
            <div className="font-medium">Pull next task</div>
            <div className="text-[11px] text-foreground-subtlest">
              Grab top Task from Backlog &amp; start it
            </div>
          </div>
        </button>
      </div>

      {canConnect && connectableStages.length > 0 && (
        <div className="mt-2.5 space-y-1">
          <div className="text-[11px] font-medium uppercase tracking-wide text-foreground-subtlest">
            Connect to existing Stage
          </div>
          <div className="max-h-32 space-y-0.5 overflow-y-auto">
            {connectableStages.map((s) => (
              <button
                key={s.slug}
                type="button"
                disabled={busy}
                onClick={async () => {
                  setBusy(true);
                  try {
                    await onConnectStage(s.slug);
                    onClose();
                  } finally {
                    setBusy(false);
                  }
                }}
                className="flex w-full items-center justify-between rounded-lg px-2 py-1 text-left text-ui-xs text-foreground transition-colors hover:bg-surface"
              >
                <span className="truncate">{s.label}</span>
                <ArrowRightIcon className="size-3 shrink-0 text-foreground-subtlest" />
              </button>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
