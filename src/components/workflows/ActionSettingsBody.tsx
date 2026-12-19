import { useRef, useState, type ReactElement } from "react";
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

  // THE LAST SAVED CONFIG, keyed on the action id. The PROP is a lagging copy of it:
  // `action.configJson` only changes once `updateAction` has gone to storage AND the
  // graph refresh has landed, and `patchConfig` spreads whatever it reads — so saving
  // `maxTasks` and then `ceilingUsd` inside that window rewrote `maxTasks` back to the
  // value the render still held. A second save therefore silently undid the first.
  //
  // A REF updated by `patchConfig` and RESET when the prop's own text changes: the ref
  // is authoritative between a write and the refresh that confirms it, and the prop is
  // authoritative again the moment storage tells us something new. The key is the action
  // id because the panel's shell keys on the selection — but a re-select of the SAME
  // action must not inherit the previous action's draft, and an id compare is what says
  // so.
  const savedConfigRef = useRef<{ id: string; raw: string; cfg: PullNextConfig }>({
    id: action.id,
    raw: action.configJson,
    cfg,
  });
  if (savedConfigRef.current.id !== action.id || savedConfigRef.current.raw !== action.configJson) {
    savedConfigRef.current = { id: action.id, raw: action.configJson, cfg };
  }
  const currentConfig = (): PullNextConfig => savedConfigRef.current.cfg;

  const patchConfig = (patch: Partial<PullNextConfig>) => {
    const next: PullNextConfig = { ...currentConfig(), ...patch };
    // THE REF MOVES WITH THE WRITE, not with the refresh, so the next patch in the same
    // window builds on this one instead of on the render that started it.
    savedConfigRef.current = {
      id: action.id,
      raw: JSON.stringify(next),
      cfg: next,
    };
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
            {/* THE `htmlFor` / `id` PAIRING the Label field above already ships.
                `MutedCaption` renders a `<span>`, so an input under one of these had NO
                accessible name at all — and all three are spend/loop bounds, i.e. the
                fields whose value decides how much money an unattended loop may burn.
                The ceiling's label says it is a USD bound rather than leaning on the
                `No cap` placeholder, which is not a name and disappears on focus. */}
            <label
              htmlFor="action-max-tasks-input"
              className="mb-1 block text-ui-xs text-foreground-subtle"
            >
              Max tasks
            </label>
            <Input
              id="action-max-tasks-input"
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
            <label
              htmlFor="action-ceiling-usd-input"
              className="mb-1 block text-ui-xs text-foreground-subtle"
            >
              USD ceiling
            </label>
            <Input
              id="action-ceiling-usd-input"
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
          <label
            htmlFor="action-max-failures-input"
            className="mb-1 block text-ui-xs text-foreground-subtle"
          >
            Stop after consecutive failures
          </label>
          <Input
            id="action-max-failures-input"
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
