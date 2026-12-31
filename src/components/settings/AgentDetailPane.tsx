import { useEffect, useState, type ReactElement } from "react";
import {
  AlertTriangleIcon,
  CheckIcon,
  ChevronDownIcon,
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
import { SettingsDisclosure, useSettingsHighlight } from "./SettingsLayout";

export function describeNote(note: AgentFrontmatterNote): string {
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

/**
 * Detail editor pane for one selected Agent definition inside Settings → Agents.
 * Keeps Configuration (Model, Thinking, Tools) crisp and scannable while moving
 * raw permissions, file paths, shadowed definitions, and file notes behind
 * progressive disclosure under Advanced.
 */
export function AgentDetailPane({
  row,
  needle,
  stored,
  models,
  providers,
  thinkingLevelUnion,
  tools,
  enabledTools,
  edited = NO_KEYS,
  reveal,
  revealToken,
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
  reveal?: string;
  revealToken?: number;
  onPatch: (
    name: string,
    field: keyof AgentOverride,
    value: string | string[] | undefined,
  ) => void;
  onReset: (name: string) => void;
}): ReactElement {
  const [toolsOpen, setToolsOpen] = useState(false);

  const modelHighlight = useSettingsHighlight<HTMLDivElement>("agents.model");
  const thinkingHighlight = useSettingsHighlight<HTMLDivElement>("agents.thinking");
  const toolsHighlight = useSettingsHighlight<HTMLDivElement>("agents.tools");

  // Reset inline tools drawer when switching agents.
  useEffect(() => {
    setToolsOpen(false);
  }, [row.path]);

  // Auto-open tools drawer on search reveal without slamming shut when reveal clears.
  useEffect(() => {
    if (reveal === "tools") setToolsOpen(true);
  }, [row.path, reveal, revealToken]);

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
  const pinDiff = storedPinDiff(row.name, row.override, stored, edited);

  const toolsSummary =
    row.toolsRefused.length > 0
      ? "Tools restricted by Tools settings"
      : hasToolsOverride
        ? selectedTools.length > 0
          ? `${selectedTools.length} selected (${selectedTools.join(", ")})`
          : "None selected"
        : fileTools.length > 0
          ? fileTools.join(", ")
          : "All enabled";

  const scopeLabel = row.scope === "user" ? "Global" : "Space";

  return (
    <div
      data-agent-card={row.name}
      className="flex flex-1 flex-col gap-6 p-6"
    >
      {/* Header */}
      <div className="space-y-2 border-b border-m3-outline-variant/80 pb-4">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0 flex-1">
            <h2 className="m3-title-large-emph text-foreground">{row.name}</h2>
            <p className="mt-0.5 text-ui-xs text-foreground-subtle">
              <span>{scopeLabel}</span>
              {hasAnyOverride ? (
                <>
                  {" · "}
                  <span className="font-medium text-primary">Customized</span>
                </>
              ) : null}
            </p>
          </div>
          {hasAnyOverride ? (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              aria-label={`Reset ${row.name} overrides`}
              onClick={() => onReset(row.name)}
              className="h-8 gap-1.5 text-ui-xs text-foreground-subtle hover:text-foreground"
            >
              <RotateCcwIcon className="size-3.5" aria-hidden="true" />
              Reset overrides
            </Button>
          ) : null}
        </div>
        {row.description !== "" ? (
          <p className="text-ui-sm leading-relaxed text-foreground-subtle">
            {row.description}
          </p>
        ) : null}
        {row.toolsRefused.length > 0 ? (
          <div className="flex items-start gap-2 rounded-xl border border-warning/40 bg-warning/10 px-3 py-2 text-ui-xs text-warning">
            <AlertTriangleIcon className="mt-0.5 size-3.5 shrink-0" aria-hidden="true" />
            <span>{toolsRefusedLabel(row.toolsRefused)}</span>
          </div>
        ) : null}
        {pinDiff.length > 0 ? (
          <MutedCaption
            as="p"
            data-testid="agent-stored-pin-diff"
            className="truncate text-warning"
          >
            stored pin the last fetch saw differs — {pinDiff.join(", ")}
          </MutedCaption>
        ) : null}
      </div>

      {/* CONFIGURATION */}
      <div className="space-y-3">
        <div className="m3-label-medium-emph uppercase tracking-[0.08em] text-foreground-subtle">
          Configuration
        </div>
        <div className="divide-y divide-m3-outline-variant/60 rounded-2xl border border-m3-outline-variant/80 bg-m3-surface-low/60">
          {/* Model */}
          <div
            ref={modelHighlight.ref}
            data-setting-id="agents.model"
            className={cn(
              "grid grid-cols-1 items-center gap-3 px-4 py-3.5 sm:grid-cols-[minmax(0,1fr)_240px]",
              modelHighlight.highlighted && "settings-focus-highlight",
            )}
          >
            <div className="min-w-0">
              <div className="text-ui-sm font-medium text-foreground">Model</div>
              <div
                data-field-resolved="model"
                className="mt-0.5 flex flex-wrap items-center gap-1.5 text-ui-xs text-foreground-subtle"
              >
                <span className="truncate">runs {row.effective.model ?? "—"}</span>
                <span>·</span>
                <span className="font-medium">
                  {sourceLabel(row.source.model, "model")}
                </span>
                {hasModelOverride && row.file.model ? (
                  <span className="truncate">
                    · file default: {row.file.model}
                  </span>
                ) : null}
              </div>
            </div>
            <ModelPicker
              label={`Model for ${row.name}`}
              value={stored?.model ?? ""}
              placeholder={
                row.file.model
                  ? `From file (${row.file.model})`
                  : "Session default"
              }
              triggerClassName="w-full"
              items={[
                ...modelItemsFromModelDtos(models, providers),
                {
                  value: "",
                  name: row.file.model
                    ? `From file (${row.file.model})`
                    : "Session default",
                },
                ...(staleModel !== null
                  ? [{ value: staleModel, name: staleModel, disabled: true }]
                  : []),
              ]}
              onSelect={(value) =>
                onPatch(row.name, "model", value === "" ? undefined : value)
              }
            />
          </div>

          {/* Thinking */}
          <div
            ref={thinkingHighlight.ref}
            data-setting-id="agents.thinking"
            className={cn(
              "grid grid-cols-1 items-center gap-3 px-4 py-3.5 sm:grid-cols-[minmax(0,1fr)_240px]",
              thinkingHighlight.highlighted && "settings-focus-highlight",
            )}
          >
            <div className="min-w-0">
              <div className="text-ui-sm font-medium text-foreground">
                Thinking
              </div>
              <div
                data-field-resolved="thinking"
                className="mt-0.5 flex flex-wrap items-center gap-1.5 text-ui-xs text-foreground-subtle"
              >
                <span className="truncate">
                  runs {row.effective.thinking ?? "—"}
                </span>
                <span>·</span>
                <span className="font-medium">
                  {sourceLabel(row.source.thinking, "thinking")}
                </span>
                {hasThinkingOverride && row.file.thinking ? (
                  <span className="truncate">
                    · file default: {row.file.thinking}
                  </span>
                ) : null}
              </div>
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
                      : "Session default"
                  }
                />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="">
                  {row.file.thinking
                    ? `From file (${row.file.thinking})`
                    : "Session default"}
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
          </div>

          {/* Tools */}
          <div
            ref={toolsHighlight.ref}
            data-setting-id="agents.tools"
            className={cn(
              "px-4 py-3.5",
              toolsHighlight.highlighted && "settings-focus-highlight",
            )}
          >
            <div className="flex items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-ui-sm font-medium text-foreground">
                  Tools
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
                  <MutedCaption
                    as="div"
                    data-field-resolved="tools"
                    className="mt-0.5 flex flex-wrap items-center gap-1.5"
                  >
                    <span className="truncate">
                      runs {(row.effective.tools ?? []).join(", ") || "—"}
                    </span>
                    <span>·</span>
                    <span className="font-medium">
                      {sourceLabel(row.source.tools, "tools")}
                    </span>
                  </MutedCaption>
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
              <div className="mt-3 space-y-2 border-t border-m3-outline-variant/60 pt-3">
                <MutedCaption as="p">
                  Choose tools to override this agent's default tool list.
                  Clearing all selections falls back to the file or session.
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
                            ? `${name} is disabled in Tools settings`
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
                            ? "border-transparent bg-m3-secondary-container text-m3-on-secondary-container hover:bg-m3-secondary-container/80"
                            : "border-m3-outline-variant bg-background/40 text-foreground-subtle hover:border-border-hover hover:text-foreground",
                          notEnabled && "opacity-60",
                        )}
                      >
                        {checked ? (
                          <CheckIcon
                            className="size-3 shrink-0"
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
        </div>
      </div>

      {/* ADVANCED (progressive disclosure) */}
      <div className="space-y-1">
        <div className="pb-1 m3-label-medium-emph uppercase tracking-[0.08em] text-foreground-subtle">
          Advanced
        </div>

        {declaredPermissions.length > 0 ? (
          <SettingsDisclosure
            label="File permissions"
            summary={`${declaredPermissions.length} ${declaredPermissions.length === 1 ? "tool" : "tools"}`}
            forceOpen={reveal === "file-permissions"}
            forceOpenToken={revealToken}
          >
            <div className="space-y-1.5">
              {declaredPermissions.map(([tool, rules], toolIndex) => {
                const name =
                  typeof tool === "string" ? tool : tool.unrecognized;
                if (rules.whole_tool) {
                  const action = rules.patterns[0]?.action ?? "—";
                  return (
                    <div
                      key={`${name}#${toolIndex}`}
                      className="flex items-center justify-between gap-3 rounded-lg bg-surface px-3 py-1.5 font-mono text-ui-xs"
                    >
                      <span className="text-foreground">{name}</span>
                      <span className="text-foreground-subtle">{action}</span>
                    </div>
                  );
                }
                if (rules.patterns.length === 0) {
                  return (
                    <div
                      key={`${name}#${toolIndex}`}
                      className="flex items-center justify-between gap-3 rounded-lg bg-surface px-3 py-1.5 font-mono text-ui-xs"
                    >
                      <span className="text-foreground">{name}</span>
                      <span className="text-warning">unreadable</span>
                    </div>
                  );
                }
                return rules.patterns.map((rule, ruleIndex) => (
                  <div
                    key={`${name}#${toolIndex}#${ruleIndex}`}
                    className="flex items-center justify-between gap-3 rounded-lg bg-surface px-3 py-1.5 font-mono text-ui-xs"
                  >
                    <span className="min-w-0 truncate text-foreground">
                      {name}({rule.pattern})
                    </span>
                    <span className="shrink-0 text-foreground-subtle">
                      → {rule.action}
                    </span>
                  </div>
                ));
              })}
            </div>
          </SettingsDisclosure>
        ) : null}

        <SettingsDisclosure
          label="Definition & source"
          summary={
            shadowed.length > 0
              ? `${scopeLabel} · ${shadowed.length} shadowed`
              : scopeLabel
          }
          forceOpen={reveal === "definition"}
          forceOpenToken={revealToken}
        >
          <dl className="grid grid-cols-1 gap-y-2 text-ui-xs sm:grid-cols-[110px_minmax(0,1fr)]">
            <dt className="text-foreground-subtle">File path</dt>
            <dd
              className="truncate font-mono text-foreground"
              title={row.path}
            >
              {row.path}
            </dd>
            <dt className="text-foreground-subtle">Scope</dt>
            <dd className="text-foreground">{scopeLabel}</dd>
            {shadowed.length > 0 ? (
              <>
                <dt className="text-foreground-subtle">Shadowed</dt>
                <dd className="space-y-1 font-mono text-foreground-subtle">
                  {shadowed.map((loser) => (
                    <div key={loser.path} className="truncate" title={loser.path}>
                      {loser.name} ({loser.path})
                    </div>
                  ))}
                </dd>
              </>
            ) : null}
          </dl>
        </SettingsDisclosure>

        {notes.length > 0 ? (
          <SettingsDisclosure
            label={`File notes (${notes.length})`}
            forceOpen={reveal === "file-notes"}
            forceOpenToken={revealToken}
          >
            <ul className="space-y-1.5 text-ui-xs text-foreground-subtle">
              {notes.map((note, idx) => (
                <li key={`note#${idx}`}>{describeNote(note)}</li>
              ))}
            </ul>
          </SettingsDisclosure>
        ) : null}
      </div>
    </div>
  );
}
