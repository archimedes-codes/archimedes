import {
  Select,
  SelectTrigger,
  SelectValue,
  SelectContent,
  SelectItem,
} from "@/components/ui/select";
import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  type ReactElement,
} from "react";
import {
  ArrowLeftIcon,
  ArrowRightIcon,
  Boxes,
  Cpu,
  PanelsTopLeft,
  WorkflowIcon,
  Sparkles,
  Palette,
  PlusIcon,
  XIcon,
} from "lucide-react";
import {
  getProviderBudget,
  listKnownProviders,
  listProviderStatuses,
  listSessions,
  type AppSettings,
  type KnownProvider,
  type ProviderBudgetRowDto,
  type ProviderConfig,
} from "@/lib/tauri";
import {
  buildAddProviderPatch,
  buildCommitProviderPatch,
  resolveThinkingLevelOptions,
  type AddProviderTemplate,
} from "@/lib/providerSettings";
import OnboardingModelStep from "./OnboardingModelStep";
import OnboardingWorkspaceStep from "./OnboardingWorkspaceStep";
import { ONBOARDING_STEPS, type OnboardingStepId } from "@/lib/onboarding";
import { useSettingsDocument } from "@/hooks/useSettingsDocument";
import { useModelCatalog } from "@/store/modelCatalog";
import { useSessions } from "@/store/sessions";
import { useOnboarding } from "@/store/onboarding";
import { Button } from "@/components/ui/button";
import { ArchimedesLogo } from "@/components/ArchimedesLogo";
import { cn } from "@/components/lib/utils";
import OnboardingProviderStep from "./OnboardingProviderStep";
import OnboardingThemeStep from "./OnboardingThemeStep";
import OnboardingWorkflowsStep from "./OnboardingWorkflowsStep";
import OnboardingSkillsStep from "./OnboardingSkillsStep";
import OnboardingSpaceStep from "./OnboardingSpaceStep";

const stepIcons = {
  providers: Boxes,
  model: Cpu,
  workspace: PanelsTopLeft,
  workflows: WorkflowIcon,
  skills: Sparkles,
  theme: Palette,
  space: PlusIcon,
};
const groups: Partial<Record<OnboardingStepId, string>> = {
  providers: "Get connected",
  workspace: "Discover",
  theme: "Make it yours",
};

interface OnboardingFlowProps {
  onFinish: () => void;
}

export default function OnboardingFlow({
  onFinish,
}: OnboardingFlowProps): ReactElement {
  const { settings, patch: update } = useSettingsDocument();
  const step = useOnboarding((s) => s.step);
  const setStep = useOnboarding((s) => s.setStep);
  const dismiss = useOnboarding((s) => s.dismiss);

  const catalog = useModelCatalog((s) => s.models);
  const models = useMemo(
    () =>
      catalog.filter((m) =>
        settings?.providers.some((p) => p.id === m.provider),
      ),
    [catalog, settings?.providers],
  );
  const selected = models.find(
    (m) => m.selectable && `${m.provider}/${m.id}` === settings?.defaultModel,
  );
  const [quick, setQuick] = useState(false);
  const [opening, setOpening] = useState(false);
  const completed = useOnboarding((s) => s.completed);
  const skillsSessionId = useOnboarding((s) => s.skillsSessionId);
  const walking = useSessions(
    (s) => !!skillsSessionId && !!s.inTurn[skillsSessionId],
  );
  const [knownProviders, setKnownProviders] = useState<KnownProvider[]>([]);
  const [providerStatuses, setProviderStatuses] = useState<
    Record<string, boolean>
  >({});
  const [budgets, setBudgets] = useState<
    Record<string, ProviderBudgetRowDto[] | undefined>
  >({});

  const refreshProviderStatuses = (): void => {
    void listProviderStatuses()
      .then(setProviderStatuses)
      .catch(() => {});
  };

  useEffect(() => {
    void useModelCatalog
      .getState()
      .loadModels()
      .then(refreshProviderStatuses);
    listKnownProviders()
      .then(setKnownProviders)
      .catch(() => setKnownProviders([]));
    getProviderBudget()
      .then((all) =>
        setBudgets(
          Object.fromEntries(all.map((dto) => [dto.providerId, dto.rows])),
        ),
      )
      .catch(() => {});
  }, []);

  const { thinkingLevelUnion, storedLevelOutsideUnion } = useMemo(
    () => resolveThinkingLevelOptions(models, settings?.defaultThinkingLevel),
    [models, settings?.defaultThinkingLevel],
  );

  const [saveFailed, setSaveFailed] = useState(false);
  const saveProvider = (changes: Partial<AppSettings>, id: string) => {
    update(changes, (ok) => {
      setSaveFailed(!ok);
      if (ok) {
        void useModelCatalog
          .getState()
          .loadModels(id)
          .then(refreshProviderStatuses);
      }
    });
  };

  const commitProviderField = (
    index: number,
    patch: Partial<ProviderConfig>,
  ) => {
    if (settings === null) return;
    const { nextSettings, providerId } = buildCommitProviderPatch(
      settings,
      index,
      patch,
    );
    saveProvider(nextSettings, providerId);
  };

  const addProvider = (template?: AddProviderTemplate) => {
    if (settings === null) return;
    const { nextSettings, addedId } = buildAddProviderPatch(settings, template);
    saveProvider(nextSettings, addedId);
  };

  const removeProvider = (id: string) => {
    if (settings === null) return;
    update({ providers: settings.providers.filter((p) => p.id !== id) });
  };

  const refreshProvider = (id: string): Promise<void> => {
    getProviderBudget(id)
      .then((all) =>
        setBudgets(
          Object.fromEntries(all.map((dto) => [dto.providerId, dto.rows])),
        ),
      )
      .catch(() => {});
    return useModelCatalog
      .getState()
      .loadModels(id)
      .then(refreshProviderStatuses)
      .then(() =>
        listSessions(true).then((rows) =>
          useSessions.getState().mergeRefreshedSessionRows(rows),
        ),
      )
      .catch(() => {});
  };

  const cleanupSkillsSpace = useCallback(async () => {
    const { skillsSessionCwd, skillsSpaceExistedBefore } =
      useOnboarding.getState();
    if (skillsSessionCwd !== null && !skillsSpaceExistedBefore) {
      try {
        await useSessions.getState().removeSpace(skillsSessionCwd);
      } catch {
        // Best-effort cleanup of the temporary ~/.agents tab.
      }
    }
  }, []);

  const close = async (pause: boolean) => {
    await cleanupSkillsSpace();
    if (pause) useOnboarding.getState().pause();
    else dismiss();
    onFinish();
  };
  const current = ONBOARDING_STEPS[step]!;
  const StepIcon = stepIcons[current.id];
  const live = current.id === "skills" && !!skillsSessionId;
  // Keep the live chat (including approval prompts and Stop) mounted until
  // the walkthrough settles. Closing removes its temporary Space.
  const locked = opening || walking;
  const go = (id: OnboardingStepId, shortcut = false) => {
    setQuick(shortcut);
    setStep(ONBOARDING_STEPS.findIndex((s) => s.id === id));
  };
  const next = ONBOARDING_STEPS[step + 1];
  const previous = ONBOARDING_STEPS[step - 1];
  return (
    <div
      className="m-1 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-2xl bg-background bg-[linear-gradient(var(--m3-surface-container),var(--m3-surface-container))] text-foreground"
      data-testid="onboarding-flow"
    >
      <header className="flex items-center justify-between gap-2 px-4 py-2 md:px-6">
        <div className="m3-title-medium-emph flex items-center gap-2.5">
          <ArchimedesLogo className="size-6 text-primary" /> Archimedes
        </div>
        <Button
          className="h-12 px-4 m3-label-large"
          variant="ghost"
          disabled={locked}
          onClick={() => void close(false)}
        >
          <XIcon className="size-4" />
          Skip setup
        </Button>
      </header>
      <div className="flex min-h-0 flex-1 flex-col md:flex-row">
        <nav
          aria-label="Onboarding steps"
          className="shrink-0 overflow-y-auto px-4 pb-2 md:w-60 md:px-3"
        >
          <div className="md:hidden">
            <Select
              disabled={locked}
              value={current.id}
              onValueChange={(value) => go(value as OnboardingStepId)}
            >
              <SelectTrigger
                aria-label="Setup step"
                className="m3-label-large h-12 w-full rounded-full px-4"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {ONBOARDING_STEPS.map(({ id, shortLabel }) => (
                  <SelectItem key={id} value={id}>
                    {shortLabel}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          {ONBOARDING_STEPS.map(({ id, shortLabel, title }) => {
            const Icon = stepIcons[id];
            return (
              <div key={id} className="hidden md:block">
                {groups[id] && (
                  <p className="m3-label-medium-emph mb-2 mt-5 px-4 text-foreground">
                    {groups[id]}
                  </p>
                )}
                <button
                  type="button"
                  disabled={locked}
                  title={title}
                  aria-current={current.id === id ? "step" : undefined}
                  className={cn(
                    "m3-morph-pill flex min-h-12 w-full items-center gap-3 rounded-full px-4 py-2 text-left focus-visible:outline-2 focus-visible:outline-primary",
                    current.id === id
                      ? "m3-label-large-emph bg-m3-secondary-container text-m3-on-secondary-container"
                      : "m3-label-large text-foreground hover:bg-hover",
                  )}
                  onClick={() => go(id)}
                >
                  <Icon aria-hidden="true" className="size-6 shrink-0" />
                  {shortLabel}
                </button>
              </div>
            );
          })}
        </nav>
        <main
          key={current.id}
          aria-labelledby="setup-heading"
          className="min-h-0 min-w-0 flex-1 overflow-y-auto rounded-[var(--m3-shape-xl)] bg-background md:mr-3"
        >
          <div
            className={cn(
              "mx-auto flex w-full flex-col gap-5 px-5 py-6 md:px-8",
              live ? "h-full min-h-[32rem] max-w-5xl" : "max-w-4xl md:py-10",
            )}
          >
            <div className="flex shrink-0 items-center gap-4">
              <span
                className={cn(
                  "grid size-12 shrink-0 place-items-center rounded-2xl",
                  current.id === "workflows"
                    ? "bg-m3-primary-container text-m3-on-primary-container"
                    : "bg-m3-tertiary-container text-m3-on-tertiary-container",
                )}
              >
                <StepIcon aria-hidden="true" className="size-6" />
              </span>
              <h2
                id="setup-heading"
                aria-live="polite"
                className="m3-headline-small-emph"
              >
                {current.title}
              </h2>
            </div>
            {saveFailed && (
              <p role="alert" className="text-destructive">
                Could not save the provider. Return to AI provider and retry
                your edit.
              </p>
            )}
            {current.id === "model" && settings && (
              <OnboardingModelStep
                models={models}
                selected={selected}
                settings={settings}
                onSave={update}
                onProviders={() => go("providers")}
              />
            )}
            {current.id === "workspace" && <OnboardingWorkspaceStep />}
            {current.id === "providers" && (
              <OnboardingProviderStep
                settings={settings}
                models={models}
                providerStatuses={providerStatuses}
                knownProviders={knownProviders}
                thinkingLevelUnion={thinkingLevelUnion}
                storedLevelOutsideUnion={storedLevelOutsideUnion}
                budgets={budgets}
                onSave={update}
                onCommitField={commitProviderField}
                onRefresh={refreshProvider}
                onRemove={removeProvider}
                onAdd={addProvider}
              />
            )}
            {current.id === "theme" && (
              <OnboardingThemeStep settings={settings} onSave={update} />
            )}
            {current.id === "workflows" && <OnboardingWorkflowsStep />}
            {current.id === "skills" && (
              <OnboardingSkillsStep
                hasModel={!!selected}
                onStarting={setOpening}
                onGoToModel={() => go("model")}
              />
            )}
            {current.id === "space" && (
              <OnboardingSpaceStep
                onCleanupSkillsSpace={cleanupSkillsSpace}
                onComplete={onFinish}
                hasModel={!!selected}
                onOpening={setOpening}
              />
            )}
          </div>
        </main>
      </div>
      <footer className="flex shrink-0 flex-wrap items-center gap-2 px-4 py-3 md:px-6">
        <Button
          variant="ghost"
          className="h-12 px-4 m3-label-large"
          disabled={!previous || locked}
          onClick={() => previous && go(quick ? "model" : previous.id)}
        >
          <ArrowLeftIcon aria-hidden="true" />
          Back
        </Button>
        <span className="mr-auto m3-label-medium m3-tabular">
          Step {step + 1} of {ONBOARDING_STEPS.length}
        </span>
        {!completed && (
          <Button
            variant="ghost"
            disabled={locked}
            className="h-12 m3-label-large"
            onClick={() => void close(true)}
          >
            Finish later
          </Button>
        )}
        {current.id === "model" && (
          <Button
            variant="tonal"
            className="h-12 px-4 m3-label-large"
            onClick={() => go("space", true)}
          >
            Skip tour
          </Button>
        )}
        {next && (
          <Button
            disabled={locked}
            className="h-12 gap-2 px-6 m3-label-large-emph"
            onClick={() => go(next.id)}
          >
            Continue <ArrowRightIcon aria-hidden="true" />
          </Button>
        )}
      </footer>
    </div>
  );
}
