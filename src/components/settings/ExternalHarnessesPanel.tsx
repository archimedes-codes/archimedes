import { ANTIGRAVITY_PRESET } from "./harnessPresets";
import { CODEX_ID, CodexPathField, isManagedCodex, useCodexSetup } from "./useCodexSetup";
import type { ReactElement } from "react";
import { RefreshCwIcon, TrashIcon } from "lucide-react";
import type { AppSettings, ExternalHarnessConfig, ModelDto } from "@/lib/tauri";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { Field, TextField } from "./controls";
import { SettingsBadge, SettingsGroupCard, SettingsRow } from "./primitives";

interface ExternalHarnessesPanelProps {
  settings: AppSettings | null;
  models: ModelDto[];
  onSave: (patch: Partial<AppSettings>, onSaved?: (ok: boolean) => void) => void;
  onRefresh: (id: string) => Promise<void>;
}

export function parseShellArgs(raw: string): string[] {
  const out: string[] = [];
  let cur = "";
  let quote: "'" | '"' | null = null;
  let escape = false;
  let hasToken = false;

  for (let i = 0; i < raw.length; i += 1) {
    const ch = raw[i];
    if (escape) {
      cur += ch;
      escape = false;
      hasToken = true;
      continue;
    }
    if (ch === "\\" && quote !== "'") {
      escape = true;
      hasToken = true;
      continue;
    }
    if (quote) {
      if (ch === quote) {
        quote = null;
      } else {
        cur += ch;
      }
      continue;
    }
    if (ch === "'" || ch === '"') {
      quote = ch;
      hasToken = true;
      continue;
    }
    if (/\s/.test(ch)) {
      if (hasToken) {
        out.push(cur);
        cur = "";
        hasToken = false;
      }
      continue;
    }
    cur += ch;
    hasToken = true;
  }
  if (hasToken) {
    out.push(cur);
  }
  return out;
}

export function formatShellArgs(args: string[]): string {
  return args
    .map((arg) => {
      if (arg.length === 0) return '""';
      if (!/[\s"'\\]/.test(arg)) return arg;
      return `"${arg.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"`;
    })
    .join(" ");
}

function makeCustomHarness(existing: ExternalHarnessConfig[]): ExternalHarnessConfig {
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

/**
 * External ACP Harnesses panel inside Settings → Providers.
 *
 * Each enabled harness spawns over ACP stdio JSON-RPC 2.0 and contributes its
 * discovered models into the unified model picker under `<id>/<modelId>`.
 */
export default function ExternalHarnessesPanel({
  settings,
  models,
  onSave,
  onRefresh,
}: ExternalHarnessesPanelProps): ReactElement {
  const harnesses = settings?.externalHarnesses ?? [];
  const setup = useCodexSetup({
    harnesses, onSave, onRefresh,
  });
  const hasCodex = setup.busy || harnesses.some((h) => h.id === CODEX_ID);
  const hasAntigravity = harnesses.some((h) => h.id === ANTIGRAVITY_PRESET.id);

  const commit = (next: ExternalHarnessConfig[]) => {
    onSave({ externalHarnesses: next });
  };

  const updateAt = (index: number, patch: Partial<ExternalHarnessConfig>) => {
    const next = harnesses.map((h, i) => (i === index ? { ...h, ...patch } : h));
    commit(next);
  };

  const removeAt = (index: number) => {
    commit(harnesses.filter((_, i) => i !== index));
  };

  const addPreset = (preset: ExternalHarnessConfig) => {
    if (harnesses.some((h) => h.id === preset.id)) return;
    // Discovery reads the saved settings file.
    onSave({ externalHarnesses: [...harnesses, { ...preset }] }, (saved) => {
      if (saved) void onRefresh(preset.id);
    });
  };

  const addCustom = () => {
    commit([...harnesses, makeCustomHarness(harnesses)]);
  };

  return (
    <div className="space-y-3 pt-2">
      <div className="space-y-1 px-0.5">
        <h3 className="m3-title-medium-emph text-foreground">External harnesses (ACP)</h3>
        <p className="text-ui-sm text-foreground-subtle">
          Adding Codex downloads a private copy of Node.js, Codex and its ACP adapter. Sign in through your browser if prompted.
        </p>
      </div>
      {setup.notice}
      <SettingsGroupCard>
        {harnesses.length === 0 ? (
          <SettingsRow
            label="No external harnesses configured"
            description="Add Codex, Antigravity or another ACP-compatible CLI below."
            control={null}
          />
        ) : (
          harnesses.map((harness, idx) => {
            const count = models.filter((m) => m.provider === harness.id).length;
            return (
              <div
                key={`${harness.id}-${idx}`}
                className="space-y-3 border-b border-border/60 px-4 py-3 last:border-b-0"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <span className="text-sm font-medium">{harness.name || harness.id}</span>
                    <SettingsBadge>
                      {count} {count === 1 ? "model" : "models"}
                    </SettingsBadge>
                  </div>
                  <div className="flex items-center gap-3">
                    <label className="flex items-center gap-1.5 text-xs text-muted-foreground">
                      <span>Enabled</span>
                      <Switch
                        aria-label={`Enable ${harness.name || harness.id}`}
                        checked={harness.enabled}
                        onCheckedChange={(checked) => updateAt(idx, { enabled: checked })}
                      />
                    </label>
                    <label className="flex items-center gap-1.5 text-xs text-muted-foreground">
                      <span>Auto-approve</span>
                      <Switch
                        aria-label={`Auto-approve ${harness.name || harness.id}`}
                        checked={harness.autoApprove}
                        onCheckedChange={(checked) => updateAt(idx, { autoApprove: checked })}
                      />
                    </label>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={`Refresh ${harness.name || harness.id} models`}
                      onClick={() => void onRefresh(harness.id)}
                    >
                      <RefreshCwIcon className="h-3.5 w-3.5" />
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={`Remove ${harness.name || harness.id}`}
                      onClick={() => removeAt(idx)}
                    >
                      <TrashIcon className="h-3.5 w-3.5" />
                    </Button>
                  </div>
                </div>

                {setup.manage(harness)}
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  <Field label="Name">
                    <TextField
                      ariaLabel={`Harness ${idx + 1} name`}
                      value={harness.name}
                      onCommit={(name) => updateAt(idx, { name })}
                    />
                  </Field>
                  <Field label="ID">
                    <TextField
                      ariaLabel={`Harness ${idx + 1} id`}
                      value={harness.id}
                      onCommit={(id) => updateAt(idx, { id: id.trim() })}
                    />
                  </Field>
                  {isManagedCodex(harness) ? (
                    <CodexPathField harness={harness} onUpdate={patch => updateAt(idx, patch)} />
                  ) : (
                    <>
                      <Field label="Command">
                        <TextField
                          ariaLabel={`Harness ${idx + 1} command`}
                          value={harness.command}
                          placeholder="agy"
                          onCommit={(command) => updateAt(idx, { command: command.trim() })}
                        />
                      </Field>
                      <Field label="Arguments">
                        <TextField
                          ariaLabel={`Harness ${idx + 1} args`}
                          value={formatShellArgs(harness.args)}
                          placeholder={harness.command === "codex-acp" ? "No arguments" : "acp"}
                          onCommit={(raw) =>
                            updateAt(idx, {
                              args: parseShellArgs(raw),
                            })
                          }
                        />
                      </Field>
                    </>
                  )}
                </div>
              </div>
            );
          })
        )}
      </SettingsGroupCard>

      <div className="flex flex-wrap items-center gap-2">
        <Button
          variant="tonal"
          disabled={hasAntigravity}
          onClick={() => addPreset(ANTIGRAVITY_PRESET)}
        >
          Add Antigravity (agy acp)
        </Button>
        <Button variant="tonal" disabled={hasCodex} onClick={setup.add}>
          Add Codex (codex-acp)
        </Button>
        <Button variant="outline" onClick={addCustom}>
          Custom ACP harness
        </Button>
      </div>
    </div>
  );
}
