import { useState, type ReactElement } from "react";
import {
  CheckIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  RotateCcwIcon,
} from "lucide-react";
import type {
  AgentDefinitionReportDto,
  AgentFrontmatterNote,
  AgentOverride,
  ModelDto,
} from "@/lib/tauri";
import ModelPicker from "@/components/ModelPicker";
import { modelItemsFromModelDtos } from "@/components/ModelPickerDialog";
import { MutedCaption } from "@/components/MutedCaption";
import {
  NO_KEYS,
  sourceLabel,
  storedPinDiff,
  toolsRefusedLabel,
} from "@/components/agents/agentLabels";
import { cn } from "@/components/lib/utils";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";

function describeNote(note: AgentFrontmatterNote): string {
  if ("unknownKey" in note) return `Unknown frontmatter key: ${note.unknownKey}`;
  if ("unrecognizedToolKey" in note) {
    return `Unrecognised tool key: ${note.unrecognizedToolKey}`;
  }
  if ("unsupportedUnvalidatedMatcher" in note) {
    return note.unsupportedUnvalidatedMatcher === "bashPatternRules"
      ? "Bash pattern rules are parsed but not enforced"
      : note.unsupportedUnvalidatedMatcher === "pathPatternRules"
        ? "Path pattern rules are parsed but not enforced"
        : note.unsupportedUnvalidatedMatcher === "nonPathToolPatternRules"
          ? "Pattern rules are parsed but not enforced — this tool takes no path"
          : `Unsupported matcher: ${note.unsupportedUnvalidatedMatcher}`;
  }
  return `Unknown permission action: ${note.unknownAction}`;
}

function SourcePill({
  isOverride,
  hasFileValue,
}: {
  isOverride: boolean;
  hasFileValue: boolean;
}): ReactElement {
  return (
    <span
      className={cn(
        "rounded-full px-2 py-0.5 text-ui-xs font-medium leading-none",
        isOverride
          ? "bg-primary/15 text-primary"
          : "bg-surface text-foreground-subtle",
      )}
    >
      {isOverride ? "Override" : hasFileValue ? "From file" : "Inherits session"}
    </span>
  );
}

/**
 * One Agent definition card inside Settings → Agents.
 *
 * Designed for clarity at a glance:
 * - Header: agent name, scope pill (`Global` / `Space`), `Customized` pill +
 *   one-click `Reset` when any override is set, full description, and path.
 * - Body: aligned 2-column grid for **Model** and **Thinking** overrides,
 *   each paired with a single clear status pill (`Override` / `From file` /
 *   `Inherits session`).
 * - Tools: quiet summary row with an expandable toggle-chip picker (collapsed
 *   by default so the page stays scannable instead of showing 24 raw checkboxes
 *   on every agent).
 * - Footer details: only rendered when the definition declares permission rules,
 *   frontmatter notes, or shadowed files — notes/shadows sit behind a compact
 *   disclosure so diagnostics stay reachable without visual clutter.
 */
export function AgentCard({
  row,
  needle,
  stored,
  models,
  providers,
  thinkingLevelUnion,
  tools,
  enabledTools,
  edited = NO_KEYS,
  onPatch,
  onReset,
}: {
  row: AgentDefinitionReportDto;
  needle: string;
  stored: AgentOverride | undefined;
  models: ModelDto[];
  providers: { id: string; name: string }[];
  thinkingLevelUnion: string[];
  tools: string[];
  enabledTools: string[] | null;
  edited?: ReadonlySet<string>;
  onPatch: (
    name: string,
    field: keyof AgentOverride,
    value: string | string[] | undefined,
  ) => void;
  onReset: (name: string) => void;
}): ReactElement {
  const [toolsOpen, setToolsOpen] = useState(false);
  const [notesOpen, setNotesOpen] = useState(false);

  const hasModelOverride = stored?.model !== undefined;
  const hasThinkingOverride = stored?.thinking !== undefined;
  const hasToolsOverride = stored?.tools !== undefined;
  const hasAnyOverride =
    hasModelOverride || hasThinkingOverride || hasToolsOverride;

  const staleModel =
    stored?.model !== undefined &&
    !models.some((m) => `${m.provider}/${m.id}` === stored.model)
      ? stored.model
      : null;

  const staleLevel =
    stored?.thinking !== undefined &&
    stored.thinking !== "" &&
    !thinkingLevelUnion.includes(stored.thinking)
      ? stored.thinking
      : null;

  const fileTools = row.file.tools ?? [];
  const selectedTools = stored?.tools ?? [];
  const declaredPermissions = row.filePermission?.tools ?? [];
  const notes = row.frontmatterNotes ?? [];
  const shadowed = (row.shadowed ?? []).filter(
    (loser) => needle === "" || loser.name.toLowerCase().includes(needle),
  );
  const diagnosticCount = notes.length + shadowed.length;
  const pinDiff = storedPinDiff(row.name, row.override, stored, edited);

  const toolsSummary =
    row.toolsRefused.length > 0
      ? toolsRefusedLabel(row.toolsRefused)
      : hasToolsOverride
        ? selectedTools.length > 0
          ? selectedTools.join(", ")
          : "None selected"
        : fileTools.length > 0
          ? fileTools.join(", ")
          : "All enabled session tools";

  return (
    <div
      data-agent-card={row.name}
      className="overflow-hidden rounded-xl border border-border bg-panel"
    >
      {/* Header */}
      <div className="flex items-start justify-between gap-3 border-b border-border px-4 py-3">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-ui-base font-semibold text-foreground">
              {row.name}
            </span>
            <span className="rounded-full bg-surface px-2 py-0.5 text-ui-xs text-foreground-subtle">
              {row.scope === "user" ? "Global" : "Space"}
            </span>
            {hasAnyOverride ? (
              <span className="rounded-full bg-primary/15 px-2 py-0.5 text-ui-xs font-medium text-primary">
                Customized
              </span>
            ) : null}
          </div>
          {row.description !== "" ? (
            <p className="mt-1 text-ui-sm leading-relaxed text-foreground-subtle">
              {row.description}
            </p>
          ) : null}
          <MutedCaption
            as="p"
            className="mt-1 truncate font-mono"
            title={row.path}
          >
            {row.path}
          </MutedCaption>
          {pinDiff.length > 0 ? (
            <MutedCaption
              as="p"
              data-testid="agent-stored-pin-diff"
              className="mt-1 truncate"
            >
              stored pin the last fetch saw differs — {pinDiff.join(", ")}
            </MutedCaption>
          ) : null}
        </div>
        {hasAnyOverride ? (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            aria-label={`Reset ${row.name} overrides`}
            onClick={() => onReset(row.name)}
            className="h-7 shrink-0 gap-1.5 text-ui-xs text-foreground-subtle hover:text-foreground"
          >
            <RotateCcwIcon className="size-3.5" aria-hidden="true" />
            Reset
          </Button>
        ) : null}
      </div>

      {/* Model & Thinking grid */}
      <div className="grid grid-cols-1 gap-4 px-4 py-3.5 sm:grid-cols-2">
        <div className="flex min-w-0 flex-col gap-1.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-ui-sm font-medium text-foreground">Model</span>
            <SourcePill
              isOverride={hasModelOverride}
              hasFileValue={row.file.model !== null}
            />
          </div>
          <ModelPicker
            label={`Model for ${row.name}`}
            value={stored?.model ?? ""}
            placeholder={
              row.file.model
                ? `From file (${row.file.model})`
                : "Inherit from session"
            }
            triggerClassName="w-full"
            items={[
              ...modelItemsFromModelDtos(models, providers),
              {
                value: "",
                name: row.file.model
                  ? `From file (${row.file.model})`
                  : "Inherit from session",
              },
              ...(staleModel !== null
                ? [{ value: staleModel, name: staleModel, disabled: true }]
                : []),
            ]}
            onSelect={(value) =>
              onPatch(row.name, "model", value === "" ? undefined : value)
            }
          />
          {hasModelOverride && row.file.model ? (
            <MutedCaption className="truncate">
              File default: {row.file.model}
            </MutedCaption>
          ) : null}
          <div
            data-field-resolved="model"
            className="flex min-w-0 flex-wrap items-center gap-1.5"
          >
            <MutedCaption className="min-w-0 truncate">
              runs {row.effective.model ?? "—"}
            </MutedCaption>
            <MutedCaption className="shrink-0 rounded bg-surface px-1.5 py-0.5">
              {sourceLabel(row.source.model, "model")}
            </MutedCaption>
          </div>
        </div>

        <div className="flex min-w-0 flex-col gap-1.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-ui-sm font-medium text-foreground">
              Thinking
            </span>
            <SourcePill
              isOverride={hasThinkingOverride}
              hasFileValue={row.file.thinking !== null}
            />
          </div>
          <Select
            value={stored?.thinking ?? ""}
            onValueChange={(value) =>
              onPatch(row.name, "thinking", value === "" ? undefined : value)
            }
          >
            <SelectTrigger
              aria-label={`Thinking for ${row.name}`}
              className="w-full"
            >
              <SelectValue
                placeholder={
                  row.file.thinking
                    ? `From file (${row.file.thinking})`
                    : "Inherit from session"
                }
              />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="">
                {row.file.thinking
                  ? `From file (${row.file.thinking})`
                  : "Inherit from session"}
              </SelectItem>
              {thinkingLevelUnion.map((level) => (
                <SelectItem key={level} value={level}>
                  {level}
                </SelectItem>
              ))}
              {staleLevel !== null ? (
                <SelectItem value={staleLevel} disabled>
                  {staleLevel}
                </SelectItem>
              ) : null}
            </SelectContent>
          </Select>
          {hasThinkingOverride && row.file.thinking ? (
            <MutedCaption className="truncate">
              File default: {row.file.thinking}
            </MutedCaption>
          ) : null}
          <div
            data-field-resolved="thinking"
            className="flex min-w-0 flex-wrap items-center gap-1.5"
          >
            <MutedCaption className="min-w-0 truncate">
              runs {row.effective.thinking ?? "—"}
            </MutedCaption>
            <MutedCaption className="shrink-0 rounded bg-surface px-1.5 py-0.5">
              {sourceLabel(row.source.thinking, "thinking")}
            </MutedCaption>
          </div>
        </div>
      </div>

      {/* Tools row (expandable chip picker) */}
      <div className="border-t border-border px-4 py-3">
        <div className="flex items-center justify-between gap-3">
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-ui-sm font-medium text-foreground">
                Tools
              </span>
              <SourcePill
                isOverride={hasToolsOverride}
                hasFileValue={fileTools.length > 0}
              />
            </div>
            <p
              className={cn(
                "mt-0.5 truncate text-ui-xs",
                row.toolsRefused.length > 0
                  ? "text-warning"
                  : "text-foreground-subtle",
              )}
              title={toolsSummary}
            >
              {toolsSummary}
            </p>
            {row.toolsRefused.length === 0 ? (
              <div
                data-field-resolved="tools"
                className="mt-1 flex min-w-0 flex-wrap items-center gap-1.5"
              >
                <MutedCaption className="min-w-0 truncate">
                  runs {(row.effective.tools ?? []).join(", ") || "—"}
                </MutedCaption>
                <MutedCaption className="shrink-0 rounded bg-surface px-1.5 py-0.5">
                  {sourceLabel(row.source.tools, "tools")}
                </MutedCaption>
              </div>
            ) : null}
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            {hasToolsOverride ? (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                aria-label={`Clear tool overrides for ${row.name}`}
                onClick={() => onPatch(row.name, "tools", undefined)}
                className="h-7 text-ui-xs text-foreground-subtle hover:text-foreground"
              >
                Clear
              </Button>
            ) : null}
            <Button
              type="button"
              variant="outline"
              size="sm"
              aria-expanded={toolsOpen}
              aria-label={`Customize tools for ${row.name}`}
              onClick={() => setToolsOpen((open) => !open)}
              className="h-7 gap-1 text-ui-xs"
            >
              {toolsOpen ? "Done" : "Customize"}
              <ChevronDownIcon
                className={cn(
                  "size-3.5 transition-transform",
                  toolsOpen && "rotate-180",
                )}
                aria-hidden="true"
              />
            </Button>
          </div>
        </div>

        {toolsOpen ? (
          <div className="mt-3 flex flex-col gap-2">
            <MutedCaption as="p">
              Select tools to override this agent's default tool list. Clearing
              all selections falls back to the file or parent session.
            </MutedCaption>
            <div className="flex flex-wrap gap-1.5">
              {tools.map((name) => {
                const checked = selectedTools.includes(name);
                const notEnabled =
                  enabledTools !== null && !enabledTools.includes(name);
                return (
                  <Button
                    key={name}
                    type="button"
                    role="checkbox"
                    variant="outline"
                    size="xs"
                    aria-checked={checked}
                    aria-label={`Override tool ${name} for ${row.name}`}
                    title={
                      notEnabled
                        ? `${name} is disabled in General settings`
                        : undefined
                    }
                    onClick={() =>
                      onPatch(
                        row.name,
                        "tools",
                        checked
                          ? selectedTools.filter((t) => t !== name)
                          : [...selectedTools, name],
                      )
                    }
                    className={cn(
                      "h-7 gap-1.5 rounded-md px-2.5 font-mono text-ui-xs",
                      checked
                        ? "border-primary bg-primary/15 text-foreground hover:bg-primary/20"
                        : "border-border bg-background/40 text-foreground-subtle hover:border-border-hover hover:text-foreground",
                      notEnabled && "opacity-60",
                    )}
                  >
                    {checked ? (
                      <CheckIcon
                        className="size-3 text-primary"
                        aria-hidden="true"
                      />
                    ) : null}
                    <span>{name}</span>
                    {notEnabled ? (
                      <span className="font-sans text-[10px] text-foreground-subtle">
                        (off)
                      </span>
                    ) : null}
                  </Button>
                );
              })}
            </div>
          </div>
        ) : null}
      </div>

      {/* Declared file permissions (only when rules actually exist) */}
      {declaredPermissions.length > 0 ? (
        <div className="border-t border-border px-4 py-2.5">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-ui-xs font-medium text-foreground-subtle">
              File permissions
            </span>
            {declaredPermissions.map(([tool, rules], toolIndex) => {
              const name = typeof tool === "string" ? tool : tool.unrecognized;
              if (rules.whole_tool) {
                const action = rules.patterns[0]?.action ?? "—";
                return (
                  <span
                    key={`${name}#${toolIndex}`}
                    className="rounded-md bg-surface px-2 py-0.5 font-mono text-ui-xs text-foreground-subtle"
                  >
                    {name}: {action}
                  </span>
                );
              }
              if (rules.patterns.length === 0) {
                return (
                  <span
                    key={`${name}#${toolIndex}`}
                    className="rounded-md bg-surface px-2 py-0.5 font-mono text-ui-xs text-foreground-subtle"
                  >
                    {name}: unreadable
                  </span>
                );
              }
              return rules.patterns.map((rule, ruleIndex) => (
                <span
                  key={`${name}#${toolIndex}#${ruleIndex}`}
                  className="rounded-md bg-surface px-2 py-0.5 font-mono text-ui-xs text-foreground-subtle"
                >
                  {name}({rule.pattern}) → {rule.action}
                </span>
              ));
            })}
          </div>
        </div>
      ) : null}

      {/* File diagnostics & shadowed definitions (collapsible disclosure) */}
      {diagnosticCount > 0 ? (
        <div className="border-t border-border px-4 py-2">
          <button
            type="button"
            aria-expanded={notesOpen}
            onClick={() => setNotesOpen((open) => !open)}
            className="flex items-center gap-1 text-ui-xs text-foreground-subtle hover:text-foreground"
          >
            <ChevronRightIcon
              className={cn(
                "size-3.5 transition-transform",
                notesOpen && "rotate-90",
              )}
              aria-hidden="true"
            />
            <span>
              {notes.length > 0 && shadowed.length > 0
                ? `${notes.length} file ${notes.length === 1 ? "note" : "notes"} · ${shadowed.length} shadowed`
                : notes.length > 0
                  ? `${notes.length} file ${notes.length === 1 ? "note" : "notes"}`
                  : `Shadows ${shadowed.length} ${shadowed.length === 1 ? "definition" : "definitions"}`}
            </span>
          </button>
          {notesOpen ? (
            <div className="mt-1.5 flex flex-col gap-1 pl-4">
              {notes.map((note, idx) => (
                <MutedCaption key={`note#${idx}`} as="p">
                  {describeNote(note)}
                </MutedCaption>
              ))}
              {shadowed.map((loser) => (
                <MutedCaption
                  key={loser.path}
                  as="p"
                  className="truncate font-mono"
                  title={loser.path}
                >
                  Shadowed: {loser.name} ({loser.path})
                </MutedCaption>
              ))}
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
