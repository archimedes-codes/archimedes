import { useEffect, useRef, useState, type ReactElement } from "react";
import {
  ArrowRightIcon,
  ChevronRightIcon,
  PlusIcon,
  RefreshCwIcon,
} from "lucide-react";
import type {
  AppSettings,
  ExternalHarnessConfig,
  KnownProvider,
  ModelDto,
  ProviderBudgetRowDto,
  ProviderConfig,
  WireApi,
} from "@/lib/tauri";
import ModelPicker from "@/components/ModelPicker";
import { modelItemsFromCatalog } from "@/components/ModelPickerDialog";
import { cn } from "@/components/lib/utils";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useSettingsNavigation } from "@/store/settingsNavigation";
import {
  SettingsDataRow,
  SettingsGroupCard,
  SettingsRow,
  closedSelectValue,
} from "./primitives";
import {
  SettingsPageHeader,
  SettingsSectionGroup,
  SettingsStatusIndicator,
} from "./SettingsLayout";
import { SECTION_HEADERS, type SettingsSection } from "./settingsSections";
import {
  API_VALUES,
  HarnessEditorBody,
  ProviderEditorBody,
  apiLabel,
} from "./ModelConnectionEditor";
import {
  AddConnectionChoices,
  AddConnectionDialog,
} from "./AddConnectionDialog";

import { ANTIGRAVITY_PRESET } from "./harnessPresets";
import { CODEX_ID, useCodexSetup } from "./useCodexSetup";

function makeCustomHarness(
  existing: ExternalHarnessConfig[],
): ExternalHarnessConfig {
  const taken = new Set(existing.map((h) => h.id));
  let idx = 1;
  while (taken.has(`acp-${idx}`)) {
    idx += 1;
  }
  return {
    id: `acp-${idx}`,
    name: `External ACP ${idx}`,
    command: "",
    args: ["acp"],
    env: {},
    enabled: true,
    autoApprove: false,
    models: [],
  };
}

interface ProviderSectionProps {
  providersOnly?: boolean;
  settings: AppSettings | null;
  models: ModelDto[];
  providerStatuses?: Record<string, boolean>;
  knownProviders: KnownProvider[];
  onSave: (patch: Partial<AppSettings>, onSaved?: (ok: boolean) => void) => void;
  thinkingLevelUnion: string[];
  storedLevelOutsideUnion: string | null;
  onCommitField: (index: number, patch: Partial<ProviderConfig>) => void;
  budgets: Record<string, ProviderBudgetRowDto[] | undefined>;
  onRefresh: (id: string) => Promise<void>;
  onRemove: (id: string) => void;
  onAdd: (template?: {
    name?: string;
    baseUrl?: string;
    api?: WireApi;
    keyUrl?: string;
  }) => void;
  onNavigate?: (section: SettingsSection) => void;
}

/**
 * Settings → Models:
 * - New sessions defaults card (`Default model`, `Default thinking level`,
 *   plus a link to Chat settings).
 * - Unified Connections list (Providers + External ACP harnesses) showing
 *   what's configured first with status and warnings immediately visible;
 *   selecting a connection opens its editor panel.
 * - `+ Add connection` opens the quick-add dialog (or renders inline on empty
 *   state and during `providersOnly` Onboarding).
 */
export default function ProviderSection({
  providersOnly = false,
  settings,
  models,
  providerStatuses,
  knownProviders,
  onSave,
  thinkingLevelUnion,
  storedLevelOutsideUnion,
  onCommitField,
  budgets,
  onRefresh,
  onRemove,
  onAdd,
  onNavigate,
}: ProviderSectionProps): ReactElement | null {
  const focusTarget = useSettingsNavigation((s) => s.focusTarget);
  const clearFocusTarget = useSettingsNavigation((s) => s.clearFocusTarget);
  const lastHandledTokenRef = useRef<number | null>(null);
  const [selectedTarget, setSelectedTarget] = useState<
    | { kind: "provider"; id: string; index: number }
    | { kind: "harness"; id: string; index: number }
    | null
  >(null);
  const [addOpen, setAddOpen] = useState(false);
  const [refreshingIds, setRefreshingIds] = useState<Record<string, boolean>>(
    {},
  );
  const [pendingMinProviderCount, setPendingMinProviderCount] = useState<
    number | null
  >(null);

  const providers = settings?.providers ?? [];
  const harnesses = settings?.externalHarnesses ?? [];
  const setup = useCodexSetup({
    harnesses, onSave, onRefresh,
    select: index => setSelectedTarget({ kind: "harness", id: CODEX_ID, index }),
  });

  // Auto-open editor when jumping to a specific connection from global search.
  useEffect(() => {
    if (focusTarget?.section !== "models" || !focusTarget.itemId) return;
    if (lastHandledTokenRef.current === focusTarget.token) return;
    if (focusTarget.itemId.startsWith("provider:")) {
      const id = focusTarget.itemId.slice("provider:".length);
      const index = providers.findIndex((p) => p.id === id);
      if (index >= 0) {
        lastHandledTokenRef.current = focusTarget.token;
        setSelectedTarget({ kind: "provider", id, index });
        if (!focusTarget.controlId) clearFocusTarget();
      }
    } else if (focusTarget.itemId.startsWith("harness:")) {
      const id = focusTarget.itemId.slice("harness:".length);
      const index = harnesses.findIndex((h) => h.id === id);
      if (index >= 0) {
        lastHandledTokenRef.current = focusTarget.token;
        setSelectedTarget({ kind: "harness", id, index });
        if (!focusTarget.controlId) clearFocusTarget();
      }
    }
  }, [focusTarget, providers, harnesses, clearFocusTarget]);

  // After adding a provider via "+ Add connection", automatically open its editor.
  useEffect(() => {
    if (
      pendingMinProviderCount === null ||
      providers.length < pendingMinProviderCount
    ) {
      return;
    }
    const index = providers.length - 1;
    const newest = providers[index];
    if (newest) {
      setSelectedTarget({ kind: "provider", id: newest.id, index });
    }
    setPendingMinProviderCount(null);
  }, [pendingMinProviderCount, providers]);

  if (settings === null) return null;

  // Onboarding wizard (`providersOnly`): keep immediate editable cards +
  // prominent one-click logo buttons with no page header or ACP section.
  if (providersOnly) {
    return (
      <div className="space-y-4">
        {providers.length > 0 ? (
          <SettingsGroupCard>
            {providers.map((provider, index) => (
              <SettingsDataRow key={provider.id} className="px-5 py-4">
                <ProviderEditorBody
                  provider={provider}
                  modelCount={
                    models.filter((m) => m.provider === provider.id).length
                  }
                  reachable={providerStatuses?.[provider.id]}
                  budget={budgets[provider.id]}
                  onCommitField={(patch) => onCommitField(index, patch)}
                  onRefresh={() => onRefresh(provider.id)}
                  onRemove={() => onRemove(provider.id)}
                />
              </SettingsDataRow>
            ))}
          </SettingsGroupCard>
        ) : null}
        <AddConnectionChoices
          knownProviders={knownProviders}
          providersOnly
          onAddProvider={onAdd}
        />
      </div>
    );
  }

  const hasCodex = setup.busy || harnesses.some((h) => h.id === CODEX_ID);
  const hasAntigravity = harnesses.some((h) => h.id === ANTIGRAVITY_PRESET.id);
  const totalConnections = providers.length + harnesses.length;

  const updateHarnessAt = (
    index: number,
    patch: Partial<ExternalHarnessConfig>,
  ) => {
    const next = harnesses.map((h, i) =>
      i === index ? { ...h, ...patch } : h,
    );
    onSave({ externalHarnesses: next });
  };

  const removeHarnessAt = (index: number) => {
    const removed = harnesses[index];
    onSave({ externalHarnesses: harnesses.filter((_, i) => i !== index) });
    if (
      removed &&
      selectedTarget?.kind === "harness" &&
      selectedTarget.id === removed.id
    ) {
      setSelectedTarget(null);
    }
  };

  const addPreset = (preset: ExternalHarnessConfig) => {
    if (harnesses.some((h) => h.id === preset.id)) return;
    const next = [...harnesses, { ...preset }];
    onSave({ externalHarnesses: next }, (saved) => {
      if (saved) void onRefresh(preset.id);
    });
    setSelectedTarget({ kind: "harness", id: preset.id, index: next.length - 1 });
  };

  const addCustomHarness = () => {
    const created = makeCustomHarness(harnesses);
    const next = [...harnesses, created];
    onSave({ externalHarnesses: next });
    setSelectedTarget({
      kind: "harness",
      id: created.id,
      index: next.length - 1,
    });
  };

  const handleAddProvider = (template?: {
    name?: string;
    baseUrl?: string;
    api?: WireApi;
    keyUrl?: string;
  }) => {
    setPendingMinProviderCount(providers.length + 1);
    if (template === undefined) {
      onAdd();
    } else {
      onAdd(template);
    }
  };

  const handleQuickRefresh = async (id: string) => {
    if (refreshingIds[id]) return;
    setRefreshingIds((prev) => ({ ...prev, [id]: true }));
    try {
      await onRefresh(id);
    } finally {
      setRefreshingIds((prev) => ({ ...prev, [id]: false }));
    }
  };

  // Resolve selected provider/harness by id first, falling back to index so
  // renaming a provider (which derives a new id) keeps its editor open smoothly.
  const selectedProviderIndex =
    selectedTarget?.kind === "provider"
      ? (() => {
          const byId = providers.findIndex((p) => p.id === selectedTarget.id);
          if (byId >= 0) return byId;
          return selectedTarget.index < providers.length
            ? selectedTarget.index
            : -1;
        })()
      : -1;
  const selectedProvider =
    selectedProviderIndex >= 0 ? providers[selectedProviderIndex] : null;

  const selectedHarnessIndex =
    selectedTarget?.kind === "harness"
      ? (() => {
          const byId = harnesses.findIndex((h) => h.id === selectedTarget.id);
          if (byId >= 0) return byId;
          return selectedTarget.index < harnesses.length
            ? selectedTarget.index
            : -1;
        })()
      : -1;
  const selectedHarness =
    selectedHarnessIndex >= 0 ? harnesses[selectedHarnessIndex] : null;

  const hasOpenEditor = selectedProvider !== null || selectedHarness !== null;

  return (
    <div className="space-y-6">
      <SettingsPageHeader
        title={SECTION_HEADERS.models.title}
        subtitle={SECTION_HEADERS.models.subtitle}
        actions={
          <Button type="button" onClick={() => setAddOpen(true)}>
            <PlusIcon className="size-4" aria-hidden="true" />
            Add connection
          </Button>
        }
      />

      {setup.notice}
      {/* New sessions defaults */}
      <SettingsSectionGroup title="New sessions">
        <div data-testid="model-defaults-card">
          <SettingsGroupCard>
            <SettingsRow
              label="Default model"
              description="Model new sessions start with (system default when unset)."
              settingId="models.defaultModel"
              control={
                <ModelPicker
                  label="Default model"
                  value={settings.defaultModel ?? ""}
                  placeholder="System default"
                  items={[
                    ...modelItemsFromCatalog(
                      models.map((model) => `${model.provider}/${model.id}`),
                      providers,
                    ),
                    { value: "", name: "System default" },
                  ]}
                  onSelect={(value) =>
                    onSave({ defaultModel: value === "" ? null : value })
                  }
                />
              }
            />
            <SettingsRow
              label="Default thinking level"
              description="Thinking level new sessions start with (model default when unset)."
              settingId="models.defaultThinkingLevel"
              control={
                <Select
                  value={settings.defaultThinkingLevel ?? ""}
                  onValueChange={(value) =>
                    onSave({
                      defaultThinkingLevel: value === "" ? null : value,
                    })
                  }
                >
                  <SelectTrigger
                    aria-label="Default thinking level"
                    className="w-48"
                  >
                    <SelectValue placeholder="Model default" />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="">Model default</SelectItem>
                    {thinkingLevelUnion.map((level) => (
                      <SelectItem key={level} value={level}>
                        {level}
                      </SelectItem>
                    ))}
                    {storedLevelOutsideUnion !== null && (
                      <SelectItem value={storedLevelOutsideUnion} disabled>
                        {storedLevelOutsideUnion}
                      </SelectItem>
                    )}
                  </SelectContent>
                </Select>
              }
            />
            {onNavigate ? (
              <div className="flex items-center justify-between gap-3 border-t border-border px-5 py-2.5 text-ui-xs text-foreground-subtle">
                <span>Chat can use a different default model and thinking level.</span>
                <Button
                  type="button"
                  variant="ghost"
                  size="xs"
                  onClick={() => onNavigate("chat")}
                  className="h-6 gap-1 px-2 text-ui-xs text-foreground-subtle hover:text-foreground"
                >
                  Chat settings
                  <ArrowRightIcon className="size-3" aria-hidden="true" />
                </Button>
              </div>
            ) : null}
          </SettingsGroupCard>
        </div>
      </SettingsSectionGroup>

      {/* Connections */}
      <SettingsSectionGroup
        title="Connections"
        description={
          totalConnections === 0
            ? "Add a model provider or external ACP harness to get started."
            : "Select a connection to edit credentials, endpoints, or harness options."
        }
      >
        {totalConnections === 0 ? (
          <SettingsGroupCard>
            <SettingsDataRow
              settingId="models.connections"
              className="space-y-4 px-5 py-5"
            >
              <div className="text-ui-sm text-foreground-subtle">
                No providers yet — add one to connect a model provider or
                external harness.
              </div>
              <AddConnectionChoices
                knownProviders={knownProviders}
                hasAntigravity={hasAntigravity}
                onAddProvider={handleAddProvider}
                onAddAntigravity={() => addPreset(ANTIGRAVITY_PRESET)}
                hasCodex={hasCodex}
                onAddCodex={setup.add}
                onAddCustomHarness={addCustomHarness}
              />
            </SettingsDataRow>
          </SettingsGroupCard>
        ) : (
          <div
            className={cn(
              "grid gap-4",
              hasOpenEditor
                ? "grid-cols-1 xl:grid-cols-[minmax(300px,420px)_minmax(0,1fr)]"
                : "grid-cols-1",
            )}
          >
            <SettingsGroupCard>
              {providers.map((provider, providerIndex) => {
                const isSelected = selectedProviderIndex === providerIndex;
                const modelCount = models.filter(
                  (m) => m.provider === provider.id,
                ).length;
                const reachable = providerStatuses?.[provider.id];
                const isRefreshing = Boolean(refreshingIds[provider.id]);
                const wire = closedSelectValue(
                  provider.api,
                  API_VALUES,
                  "openai-completions",
                ) as WireApi;

                return (
                  <SettingsDataRow
                    key={provider.id}
                    settingId={
                      provider === providers[0]
                        ? "models.connections"
                        : undefined
                    }
                    className={cn(
                      "px-4 py-3 transition-colors",
                      isSelected && "bg-m3-secondary-container/50",
                    )}
                  >
                    <div className="flex items-center justify-between gap-3">
                      <button
                        type="button"
                        aria-expanded={isSelected}
                        aria-label={`Edit provider ${provider.name || provider.id}`}
                        onClick={() =>
                          setSelectedTarget((cur) =>
                            cur?.kind === "provider" &&
                            selectedProviderIndex === providerIndex
                              ? null
                              : {
                                  kind: "provider",
                                  id: provider.id,
                                  index: providerIndex,
                                },
                          )
                        }
                        className="flex min-w-0 flex-1 items-center justify-between gap-3 text-left"
                      >
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="truncate text-ui-base font-medium text-foreground">
                              {provider.name || "Untitled"}
                            </span>
                            <span className="text-ui-xs text-foreground-subtle">
                              Provider · {apiLabel(wire)}
                            </span>
                          </div>
                        </div>
                        <div className="flex shrink-0 items-center gap-3">
                          {isRefreshing ? (
                            <SettingsStatusIndicator tone="neutral">
                              checking…
                            </SettingsStatusIndicator>
                          ) : modelCount > 0 || reachable ? (
                            <SettingsStatusIndicator
                              tone="success"
                              title={
                                modelCount === 0
                                  ? "Connected — 0 models available"
                                  : undefined
                              }
                            >
                              {modelCount}{" "}
                              {modelCount === 1 ? "model" : "models"}
                            </SettingsStatusIndicator>
                          ) : (
                            <SettingsStatusIndicator tone="warning">
                              unreachable
                            </SettingsStatusIndicator>
                          )}
                          <ChevronRightIcon
                            className={cn(
                              "size-4 text-foreground-subtlest transition-transform",
                              isSelected && "rotate-90 text-foreground",
                            )}
                            aria-hidden="true"
                          />
                        </div>
                      </button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon-sm"
                        aria-label={`Refresh ${provider.name || provider.id} models`}
                        onClick={() => void handleQuickRefresh(provider.id)}
                      >
                        <RefreshCwIcon
                          className={cn(
                            "size-3.5",
                            isRefreshing && "animate-spin",
                          )}
                          aria-hidden="true"
                        />
                      </Button>
                    </div>
                  </SettingsDataRow>
                );
              })}

              {harnesses.map((harness, idx) => {
                const isSelected = selectedHarnessIndex === idx;
                const modelCount = models.filter(
                  (m) => m.provider === harness.id,
                ).length;
                const isRefreshing = Boolean(refreshingIds[harness.id]);

                return (
                  <SettingsDataRow
                    key={`${harness.id}-${idx}`}
                    settingId={
                      providers.length === 0 && idx === 0
                        ? "models.connections"
                        : undefined
                    }
                    className={cn(
                      "px-4 py-3 transition-colors",
                      isSelected && "bg-m3-secondary-container/50",
                    )}
                  >
                    <div className="flex items-center justify-between gap-3">
                      <button
                        type="button"
                        aria-expanded={isSelected}
                        aria-label={`Edit harness ${harness.name || harness.id}`}
                        onClick={() =>
                          setSelectedTarget((cur) =>
                            cur?.kind === "harness" &&
                            selectedHarnessIndex === idx
                              ? null
                              : { kind: "harness", id: harness.id, index: idx },
                          )
                        }
                        className="flex min-w-0 flex-1 items-center justify-between gap-3 text-left"
                      >
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="truncate text-ui-base font-medium text-foreground">
                              {harness.name || harness.id}
                            </span>
                            <span className="text-ui-xs text-foreground-subtle">
                              External harness
                            </span>
                          </div>
                        </div>
                        <div className="flex shrink-0 flex-wrap items-center gap-3">
                          {harness.autoApprove ? (
                            <SettingsStatusIndicator tone="warning">
                              Auto-approve on
                            </SettingsStatusIndicator>
                          ) : null}
                          {!harness.enabled ? (
                            <SettingsStatusIndicator tone="neutral">
                              Disabled
                            </SettingsStatusIndicator>
                          ) : (
                            <SettingsStatusIndicator
                              tone={modelCount > 0 ? "success" : "neutral"}
                            >
                              {modelCount}{" "}
                              {modelCount === 1 ? "model" : "models"}
                            </SettingsStatusIndicator>
                          )}
                          <ChevronRightIcon
                            className={cn(
                              "size-4 text-foreground-subtlest transition-transform",
                              isSelected && "rotate-90 text-foreground",
                            )}
                            aria-hidden="true"
                          />
                        </div>
                      </button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon-sm"
                        aria-label={`Refresh ${harness.name || harness.id} models`}
                        onClick={() => void handleQuickRefresh(harness.id)}
                      >
                        <RefreshCwIcon
                          className={cn(
                            "size-3.5",
                            isRefreshing && "animate-spin",
                          )}
                          aria-hidden="true"
                        />
                      </Button>
                    </div>
                  </SettingsDataRow>
                );
              })}
            </SettingsGroupCard>

            {selectedProvider !== null ? (
              <SettingsGroupCard>
                <div
                  data-testid={`provider-editor-${selectedProvider.id}`}
                  className="p-5"
                >
                  <ProviderEditorBody
                    key={selectedProviderIndex}
                    provider={selectedProvider}
                    modelCount={
                      models.filter((m) => m.provider === selectedProvider.id)
                        .length
                    }
                    reachable={providerStatuses?.[selectedProvider.id]}
                    budget={budgets[selectedProvider.id]}
                    onCommitField={(patch) =>
                      onCommitField(selectedProviderIndex, patch)
                    }
                    onRefresh={() => onRefresh(selectedProvider.id)}
                    onRemove={() => {
                      onRemove(selectedProvider.id);
                      setSelectedTarget(null);
                    }}
                    onClose={() => setSelectedTarget(null)}
                  />
                </div>
              </SettingsGroupCard>
            ) : selectedHarness !== null ? (
              <SettingsGroupCard>
                <div
                  data-testid={`harness-editor-${selectedHarness.id}`}
                  className="p-5"
                >
                  {setup.manage(selectedHarness)}
                  <HarnessEditorBody
                    harness={selectedHarness}
                    index={selectedHarnessIndex}
                    modelCount={
                      models.filter((m) => m.provider === selectedHarness.id)
                        .length
                    }
                    onUpdate={(patch) =>
                      updateHarnessAt(selectedHarnessIndex, patch)
                    }
                    onRefresh={() => onRefresh(selectedHarness.id)}
                    onRemove={() => removeHarnessAt(selectedHarnessIndex)}
                    onClose={() => setSelectedTarget(null)}
                  />
                </div>
              </SettingsGroupCard>
            ) : null}
          </div>
        )}
      </SettingsSectionGroup>

      <AddConnectionDialog
        open={addOpen}
        onClose={() => setAddOpen(false)}
        knownProviders={knownProviders}
        hasAntigravity={hasAntigravity}
        onAddProvider={handleAddProvider}
        onAddAntigravity={() => addPreset(ANTIGRAVITY_PRESET)}
        hasCodex={hasCodex}
        onAddCodex={setup.add}
        onAddCustomHarness={addCustomHarness}
      />
    </div>
  );
}
