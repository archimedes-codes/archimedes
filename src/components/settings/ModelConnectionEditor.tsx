import { CodexPathField, isManagedCodex } from "./useCodexSetup";
import { useState, type ReactElement } from "react";
import {
  AlertTriangleIcon,
  EyeIcon,
  EyeOffIcon,
  RefreshCwIcon,
  TrashIcon,
  XIcon,
} from "lucide-react";
import type {
  ExternalHarnessConfig,
  ProviderAuthMode,
  ProviderBudgetRowDto,
  ProviderConfig,
  WireApi,
} from "@/lib/tauri";
import { externalOpen } from "@/lib/tauri";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Field, TextField } from "./controls";
import { SettingsBadge, closedSelectValue } from "./primitives";
import ProviderAuthSection from "./ProviderAuthSection";
import { formatShellArgs, parseShellArgs } from "./ExternalHarnessesPanel";

export const API_VALUES: WireApi[] = [
  "openai-completions",
  "anthropic-messages",
  "openai-responses",
  "litellm",
];

export const API_LABELS: Record<WireApi, string> = {
  "anthropic-messages": "Anthropic",
  "openai-responses": "OpenAI Responses",
  litellm: "LiteLLM",
  "openai-completions": "OpenAI-compatible",
};

export function apiLabel(api: WireApi): string {
  return API_LABELS[api];
}

export const AUTH_MODE_VALUES: ProviderAuthMode[] = [
  "api_key",
  "oauth",
  "oidc",
  "gcloud_adc",
];

export const AUTH_MODE_LABELS: Record<ProviderAuthMode, string> = {
  api_key: "API key (default)",
  oauth: "OAuth",
  oidc: "OIDC",
  gcloud_adc: "Google ADC",
};

/**
 * Editable form body for one configured model Provider.
 * Used inside the Models detail editor (on click) and inside Onboarding's
 * `providersOnly` step.
 */
export function ProviderEditorBody({
  provider,
  modelCount,
  reachable,
  budget,
  onCommitField,
  onRefresh,
  onRemove,
  onClose,
}: {
  provider: ProviderConfig;
  modelCount: number;
  reachable?: boolean;
  budget: ProviderBudgetRowDto[] | undefined;
  onCommitField: (patch: Partial<ProviderConfig>) => void;
  onRefresh: () => Promise<void>;
  onRemove: () => void;
  onClose?: () => void;
}): ReactElement {
  const [showKey, setShowKey] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const keyUrl = provider.keyUrl;

  const refresh = async () => {
    if (refreshing) return;
    setRefreshing(true);
    try {
      await onRefresh();
    } finally {
      setRefreshing(false);
    }
  };

  const status = refreshing
    ? "checking…"
    : modelCount > 0 || reachable
      ? `${modelCount} ${modelCount === 1 ? "model" : "models"}`
      : "unreachable";

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-m3-outline-variant/80 pb-3">
        <div className="min-w-0">
          <div className="m3-title-small-emph truncate text-foreground">
            {provider.name || "Untitled provider"}
          </div>
          <div className="text-ui-xs text-foreground-subtle">
            Provider · {apiLabel(closedSelectValue(provider.api, API_VALUES, "openai-completions") as WireApi)}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          <SettingsBadge>{status}</SettingsBadge>
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label="Refresh models"
            onClick={() => void refresh()}
          >
            <RefreshCwIcon className="size-3.5" />
          </Button>
          <AlertDialog>
            <AlertDialogTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                aria-label="Remove provider"
              >
                <TrashIcon className="size-3.5" />
              </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
              <AlertDialogHeader>
                <AlertDialogTitle>
                  Remove provider {provider.name || "Untitled"}?
                </AlertDialogTitle>
                <AlertDialogDescription>
                  Its {modelCount} models will no longer be selectable. Existing
                  sessions are unaffected.
                </AlertDialogDescription>
              </AlertDialogHeader>
              <AlertDialogFooter>
                <AlertDialogCancel>Cancel</AlertDialogCancel>
                <AlertDialogAction onClick={onRemove}>Remove</AlertDialogAction>
              </AlertDialogFooter>
            </AlertDialogContent>
          </AlertDialog>
          {onClose ? (
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              aria-label="Close editor"
              onClick={onClose}
            >
              <XIcon className="size-3.5" />
            </Button>
          ) : null}
        </div>
      </div>

      <div className="grid grid-cols-1 gap-x-4 gap-y-3 sm:grid-cols-2">
        <Field label="Name">
          <TextField
            value={provider.name}
            placeholder="Provider name"
            ariaLabel="Provider name"
            className="w-full"
            onCommit={(name) => onCommitField({ name })}
          />
        </Field>
        <Field label="Base URL">
          <TextField
            value={provider.baseUrl}
            placeholder="https://example.com/v1"
            ariaLabel="Base URL"
            className="w-full"
            onCommit={(baseUrl) => onCommitField({ baseUrl })}
          />
        </Field>
        <Field label="API key">
          <div className="flex items-center gap-2">
            <div className="relative flex-1">
              <TextField
                value={provider.apiKey}
                placeholder="No key (local gateway)"
                ariaLabel="API key"
                type={showKey ? "text" : "password"}
                className="w-full pr-8"
                onCommit={(apiKey) => onCommitField({ apiKey })}
              />
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                aria-label={showKey ? "Hide API key" : "Show API key"}
                className="absolute top-1/2 right-1.5 -translate-y-1/2"
                onClick={() => setShowKey((v) => !v)}
              >
                {showKey ? (
                  <EyeOffIcon className="size-3.5" />
                ) : (
                  <EyeIcon className="size-3.5" />
                )}
              </Button>
            </div>
            {keyUrl ? (
              <a
                href={keyUrl}
                className="shrink-0 text-ui-sm text-foreground-subtle hover:underline"
                onClick={(e) => {
                  e.preventDefault();
                  void externalOpen(keyUrl);
                }}
              >
                Get key
              </a>
            ) : null}
          </div>
        </Field>
        <Field label="API">
          <Select
            value={closedSelectValue(
              provider.api,
              API_VALUES,
              "openai-completions",
            )}
            onValueChange={(value) => onCommitField({ api: value as WireApi })}
          >
            <SelectTrigger aria-label="API" className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {API_VALUES.map((api) => (
                <SelectItem key={api} value={api}>
                  {apiLabel(api)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </Field>
        <Field label="Auth mode">
          <Select
            value={closedSelectValue(
              provider.authMode,
              AUTH_MODE_VALUES,
              "api_key",
            )}
            onValueChange={(value) =>
              onCommitField({ authMode: value as ProviderAuthMode })
            }
          >
            <SelectTrigger aria-label="Auth mode" className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {AUTH_MODE_VALUES.map((mode) => (
                <SelectItem key={mode} value={mode}>
                  {AUTH_MODE_LABELS[mode]}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </Field>
        <ProviderAuthSection
          provider={provider}
          budget={budget}
          onCommitField={onCommitField}
          className="sm:col-span-2"
        />
      </div>
    </div>
  );
}

/**
 * Editable form body for one configured External ACP Harness inside Models.
 */
export function HarnessEditorBody({
  harness,
  index,
  modelCount,
  onUpdate,
  onRefresh,
  onRemove,
  onClose,
}: {
  harness: ExternalHarnessConfig;
  index: number;
  modelCount: number;
  onUpdate: (patch: Partial<ExternalHarnessConfig>) => void;
  onRefresh: () => Promise<void>;
  onRemove: () => void;
  onClose?: () => void;
}): ReactElement {
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-m3-outline-variant/80 pb-3">
        <div className="min-w-0">
          <div className="m3-title-small-emph truncate text-foreground">
            {harness.name || harness.id}
          </div>
          <div className="text-ui-xs text-foreground-subtle">
            External harness · ACP
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          <SettingsBadge>
            {modelCount} {modelCount === 1 ? "model" : "models"}
          </SettingsBadge>
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label={`Refresh ${harness.name || harness.id} models`}
            onClick={() => void onRefresh()}
          >
            <RefreshCwIcon className="size-3.5" />
          </Button>
          <AlertDialog>
            <AlertDialogTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                aria-label={`Remove ${harness.name || harness.id}`}
              >
                <TrashIcon className="size-3.5" />
              </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
              <AlertDialogHeader>
                <AlertDialogTitle>
                  Remove external harness {harness.name || harness.id}?
                </AlertDialogTitle>
                <AlertDialogDescription>
                  Its {modelCount} models will no longer be selectable. Existing
                  sessions are unaffected.
                </AlertDialogDescription>
              </AlertDialogHeader>
              <AlertDialogFooter>
                <AlertDialogCancel>Cancel</AlertDialogCancel>
                <AlertDialogAction onClick={onRemove}>Remove</AlertDialogAction>
              </AlertDialogFooter>
            </AlertDialogContent>
          </AlertDialog>
          {onClose ? (
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              aria-label="Close editor"
              onClick={onClose}
            >
              <XIcon className="size-3.5" />
            </Button>
          ) : null}
        </div>
      </div>

      {harness.autoApprove ? (
        <div className="flex items-start gap-2 rounded-xl border border-warning/40 bg-warning/10 px-3 py-2 text-ui-xs text-warning">
          <AlertTriangleIcon
            className="mt-0.5 size-3.5 shrink-0"
            aria-hidden="true"
          />
          <span>
            Auto-approve is on — tool calls from this external harness execute
            without asking for confirmation.
          </span>
        </div>
      ) : null}

      <div className="flex flex-wrap items-center gap-6 rounded-xl border border-m3-outline-variant/80 bg-m3-surface-low/60 px-4 py-3">
        <label className="flex items-center gap-2 text-ui-sm text-foreground">
          <Switch
            aria-label={`Enable ${harness.name || harness.id}`}
            checked={harness.enabled}
            onCheckedChange={(checked) => onUpdate({ enabled: checked })}
          />
          <span>Enabled</span>
        </label>
        <label className="flex items-center gap-2 text-ui-sm text-foreground">
          <Switch
            aria-label={`Auto-approve ${harness.name || harness.id}`}
            checked={harness.autoApprove}
            onCheckedChange={(checked) => onUpdate({ autoApprove: checked })}
          />
          <span>Auto-approve tool calls</span>
        </label>
      </div>

      <div className="grid grid-cols-1 gap-x-4 gap-y-3 sm:grid-cols-2">
        <Field label="Name">
          <TextField
            ariaLabel={`Harness ${index + 1} name`}
            value={harness.name}
            onCommit={(name) => onUpdate({ name })}
          />
        </Field>
        <Field label="ID">
          <TextField
            ariaLabel={`Harness ${index + 1} id`}
            value={harness.id}
            onCommit={(id) => onUpdate({ id: id.trim() })}
          />
        </Field>
        {isManagedCodex(harness) ? (
          <CodexPathField harness={harness} onUpdate={onUpdate} />
        ) : (
          <>
            <Field label="Command">
              <TextField
                ariaLabel={`Harness ${index + 1} command`}
                value={harness.command}
                placeholder="agy"
                onCommit={(command) => onUpdate({ command: command.trim() })}
              />
            </Field>
            <Field label="Arguments">
              <TextField
                ariaLabel={`Harness ${index + 1} args`}
                value={formatShellArgs(harness.args)}
                placeholder={harness.command === "codex-acp" ? "No arguments" : "acp"}
                onCommit={(raw) => onUpdate({ args: parseShellArgs(raw) })}
              />
            </Field>
          </>
        )}
      </div>
    </div>
  );
}
