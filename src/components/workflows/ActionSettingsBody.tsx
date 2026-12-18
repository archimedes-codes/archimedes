import { useState, type ReactElement } from "react";
import { PlusIcon, Trash2Icon } from "lucide-react";

import type { PullNextConfig, StageDto, WorkflowActionDto } from "../../lib/tauri";
import { useWorkflowGraph } from "../../store/workflowGraph";
import { MutedCaption } from "../MutedCaption";
import { Button } from "../ui/button";
import { Input } from "../ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../ui/select";
import { PANEL_SECTION } from "./settingsStyles";
import { parsePullNextConfig } from "./WorkflowActionNode";

export interface ActionSettingsBodyProps {
  spacePath: string;
  action: WorkflowActionDto;
  stages: StageDto[];
  onDeleted: () => void;
}

const DEFAULT_TARGET_VALUE = "__default__";

export function ActionSettingsBody({
  spacePath,
  action,
  stages,
  onDeleted,
}: ActionSettingsBodyProps): ReactElement {
  const updateAction = useWorkflowGraph((s) => s.updateAction);
  const deleteAction = useWorkflowGraph((s) => s.deleteAction);
  const [labelDraft, setLabelDraft] = useState<string | null>(null);

  const displayedLabel =
    labelDraft ?? action.label ?? (action.kind === "sequence" ? "Then" : "Pull next");

  const commitLabel = async () => {
    const draft = labelDraft;
    setLabelDraft(null);
    if (draft === null) return;
    await updateAction({ spacePath, actionId: action.id, label: draft });
  };

  if (action.kind === "sequence") {
    let portCount = 2;
    try {
      const parsed = JSON.parse(action.configJson) as { ports?: number };
      if (typeof parsed.ports === "number" && parsed.ports >= 2) {
        portCount = parsed.ports;
      }
    } catch {
      portCount = 2;
    }

    return (
      <div className="flex flex-col gap-4" data-testid="action-settings-body">
        <div className={PANEL_SECTION}>
          <label htmlFor="action-label-input" className="text-ui-sm font-medium text-foreground">
            Label
          </label>
          <Input
            id="action-label-input"
            value={displayedLabel}
            onChange={(e) => setLabelDraft(e.target.value)}
            onBlur={() => void commitLabel()}
            onKeyDown={(e) => {
              if (e.key === "Enter") void commitLabel();
            }}
            className="h-8 text-ui-sm"
          />
        </div>

        <div className={PANEL_SECTION}>
          <div className="text-ui-sm font-medium text-foreground">Ordered outputs</div>
          <MutedCaption>
            Runs each connected port in order (1, then 2, …). Connect Port 1 to a Stage
            (e.g. Archive) and Port 2 to a Pull next action for a Ralph loop.
          </MutedCaption>
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() =>
              void updateAction({
                spacePath,
                actionId: action.id,
                configJson: JSON.stringify({ ports: portCount + 1 }),
              })
            }
          >
            <PlusIcon className="mr-1.5 size-3.5" />
            Add output port ({portCount + 1})
          </Button>
        </div>

        <div className="border-t border-card-border pt-3">
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="w-full text-destructive hover:bg-destructive/10 hover:text-destructive"
            onClick={async () => {
              await deleteAction(spacePath, action.id);
              onDeleted();
            }}
          >
            <Trash2Icon className="mr-1.5 size-3.5" />
            Delete action
          </Button>
        </div>
      </div>
    );
  }

  const cfg = parsePullNextConfig(action.configJson);

  const patchConfig = (patch: Partial<PullNextConfig>) => {
    const next: PullNextConfig = { ...cfg, ...patch };
    void updateAction({
      spacePath,
      actionId: action.id,
      configJson: JSON.stringify(next),
    });
  };

  return (
    <div className="flex flex-col gap-4" data-testid="action-settings-body">
      <div className={PANEL_SECTION}>
        <label htmlFor="action-label-input" className="text-ui-sm font-medium text-foreground">
          Label
        </label>
        <Input
          id="action-label-input"
          value={displayedLabel}
          onChange={(e) => setLabelDraft(e.target.value)}
          onBlur={() => void commitLabel()}
          onKeyDown={(e) => {
            if (e.key === "Enter") void commitLabel();
          }}
          className="h-8 text-ui-sm"
        />
      </div>

      <div className={PANEL_SECTION}>
        <div className="text-ui-sm font-medium text-foreground">Pull from column</div>
        <Select
          value={cfg.sourceStageSlug}
          onValueChange={(slug) => patchConfig({ sourceStageSlug: slug })}
        >
          <SelectTrigger className="h-8 text-ui-sm" aria-label="Pull from column">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {stages.map((s) => (
              <SelectItem key={s.slug} value={s.slug}>
                {s.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>

      <div className={PANEL_SECTION}>
        <div className="text-ui-sm font-medium text-foreground">Launch into column</div>
        <Select
          value={cfg.targetStageSlug ?? DEFAULT_TARGET_VALUE}
          onValueChange={(val) =>
            patchConfig({ targetStageSlug: val === DEFAULT_TARGET_VALUE ? null : val })
          }
        >
          <SelectTrigger className="h-8 text-ui-sm" aria-label="Launch into column">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={DEFAULT_TARGET_VALUE}>
              Follow source&apos;s primary next step
            </SelectItem>
            {stages.map((s) => (
              <SelectItem key={s.slug} value={s.slug}>
                {s.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>

      <div className={PANEL_SECTION}>
        <label htmlFor="pull-tag-filter" className="text-ui-sm font-medium text-foreground">
          Tag filter (optional)
        </label>
        <Input
          id="pull-tag-filter"
          defaultValue={cfg.tagFilter ?? ""}
          onBlur={(e) => {
            const v = e.target.value.trim();
            patchConfig({ tagFilter: v.length > 0 ? v : null });
          }}
          placeholder="Any card in column"
          className="h-8 text-ui-sm"
        />
      </div>

      <div className={PANEL_SECTION}>
        <div className="text-ui-sm font-medium text-foreground">Ralph loop safety bounds</div>
        <div className="grid grid-cols-2 gap-2">
          <div>
            <MutedCaption className="mb-1">Max tasks</MutedCaption>
            <Input
              type="number"
              min={1}
              defaultValue={cfg.maxTasks ?? 10}
              onBlur={(e) => {
                const n = Number(e.target.value);
                patchConfig({ maxTasks: Number.isFinite(n) && n > 0 ? Math.floor(n) : 10 });
              }}
              className="h-8 text-ui-sm"
            />
          </div>
          <div>
            <MutedCaption className="mb-1">USD ceiling</MutedCaption>
            <Input
              type="number"
              min={0}
              step="0.5"
              defaultValue={cfg.ceilingUsd ?? ""}
              placeholder="No cap"
              onBlur={(e) => {
                const raw = e.target.value.trim();
                const n = Number(raw);
                patchConfig({
                  ceilingUsd: raw && Number.isFinite(n) && n > 0 ? n : null,
                });
              }}
              className="h-8 text-ui-sm"
            />
          </div>
        </div>
        <div>
          <MutedCaption className="mb-1">Stop after consecutive failures</MutedCaption>
          <Input
            type="number"
            min={1}
            defaultValue={cfg.maxConsecutiveFailures ?? 2}
            onBlur={(e) => {
              const n = Number(e.target.value);
              patchConfig({
                maxConsecutiveFailures: Number.isFinite(n) && n > 0 ? Math.floor(n) : 2,
              });
            }}
            className="h-8 text-ui-sm"
          />
        </div>
      </div>

      <div className="border-t border-card-border pt-3">
        <Button
          type="button"
          variant="outline"
          size="sm"
          className="w-full text-destructive hover:bg-destructive/10 hover:text-destructive"
          onClick={async () => {
            await deleteAction(spacePath, action.id);
            onDeleted();
          }}
        >
          <Trash2Icon className="mr-1.5 size-3.5" />
          Delete action
        </Button>
      </div>
    </div>
  );
}
