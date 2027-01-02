import type { ReactElement } from "react";
import { CheckCircle2Icon } from "lucide-react";
import type {
  AppSettings,
  KnownProvider,
  ModelDto,
  ProviderBudgetRowDto,
  ProviderConfig,
} from "@/lib/tauri";
import type { AddProviderTemplate } from "@/lib/providerSettings";
import ProviderSection from "@/components/settings/ProviderSection";

interface OnboardingProviderStepProps {
  settings: AppSettings | null;
  models: ModelDto[];
  providerStatuses?: Record<string, boolean>;
  knownProviders: KnownProvider[];
  thinkingLevelUnion: string[];
  storedLevelOutsideUnion: string | null;
  budgets: Record<string, ProviderBudgetRowDto[] | undefined>;
  onSave: (patch: Partial<AppSettings>) => void;
  onCommitField: (index: number, patch: Partial<ProviderConfig>) => void;
  onRefresh: (id: string) => Promise<void>;
  onRemove: (id: string) => void;
  onAdd: (template?: AddProviderTemplate) => void;
}

export default function OnboardingProviderStep({
  settings,
  models,
  providerStatuses,
  knownProviders,
  thinkingLevelUnion,
  storedLevelOutsideUnion,
  budgets,
  onSave,
  onCommitField,
  onRefresh,
  onRemove,
  onAdd,
}: OnboardingProviderStepProps): ReactElement {
  const providerCount = settings?.providers.length ?? 0;
  const discoveredCount = models.length;

  return (
    <div className="space-y-5" data-testid="onboarding-step-providers">
      <p className="text-ui-base leading-6">
        Archimedes runs coding agents on your machine. Connect a provider to
        power your sessions, then choose a model. Your agent may share project
        content with that provider.
      </p>

      {providerCount > 0 ? (
        <div className="flex items-center gap-2 rounded-2xl bg-m3-surface-low px-3.5 py-2.5 text-ui-sm text-foreground">
          <CheckCircle2Icon
            className="size-4 shrink-0 text-primary"
            aria-hidden="true"
          />
          <span>
            {providerCount} {providerCount === 1 ? "provider" : "providers"}{" "}
            configured
            {discoveredCount > 0
              ? ` · ${discoveredCount} ${discoveredCount === 1 ? "model" : "models"} discovered`
              : " — paste your key or refresh to discover models"}
          </span>
        </div>
      ) : (
        <div className="rounded-2xl bg-m3-surface-low px-3.5 py-2.5 text-ui-sm text-foreground-subtle">
          Choose a provider or add a custom endpoint. External harnesses (ACP)
          are available later in{" "}
          <span className="font-medium text-foreground">Settings → Models</span>
          .
        </div>
      )}

      {settings === null ? (
        <div className="rounded-xl border border-card-border bg-card px-4 py-6 text-ui-base text-foreground-subtle">
          Loading provider settings…
        </div>
      ) : (
        <ProviderSection
          providersOnly
          settings={settings}
          models={models}
          providerStatuses={providerStatuses}
          knownProviders={knownProviders}
          onSave={onSave}
          thinkingLevelUnion={thinkingLevelUnion}
          storedLevelOutsideUnion={storedLevelOutsideUnion}
          onCommitField={onCommitField}
          budgets={budgets}
          onRefresh={onRefresh}
          onRemove={onRemove}
          onAdd={onAdd}
        />
      )}
    </div>
  );
}
