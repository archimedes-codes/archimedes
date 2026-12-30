import {
  Select,
  SelectTrigger,
  SelectValue,
  SelectContent,
  SelectItem,
} from "@/components/ui/select";
import ModelPicker from "@/components/ModelPicker";
import { modelItemsFromModelDtos } from "@/components/ModelPickerDialog";
import { Button } from "@/components/ui/button";
import type { AppSettings, ModelDto } from "@/lib/tauri";

interface ModelStepProps {
  models: ModelDto[];
  selected?: ModelDto;
  settings: AppSettings;
  onSave: (patch: Partial<AppSettings>) => void;
  onProviders: () => void;
}

export default function OnboardingModelStep({
  models,
  selected,
  settings,
  onSave,
  onProviders,
}: ModelStepProps) {
  const levels = selected?.thinkingLevels ?? [];
  return (
    <div className="space-y-5">
      <p>
        Choose the default for new sessions. You can change it later in Settings
        → Models.
      </p>
      <div className="space-y-4 rounded-2xl bg-m3-surface-low p-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <span className="m3-title-medium-emph">Default model</span>
          <ModelPicker
            label="Default model"
            placeholder="Select a model"
            triggerClassName="h-12 max-w-full"
            value={settings.defaultModel ?? ""}
            items={modelItemsFromModelDtos(models, settings.providers)}
            disabled={!models.length}
            onSelect={(value) => {
              const model = models.find(
                (m) => `${m.provider}/${m.id}` === value,
              );
              if (!model?.selectable) return;
              const level = settings.defaultThinkingLevel;
              onSave({
                defaultModel: value,
                defaultThinkingLevel:
                  level && model.thinkingLevels.includes(level) ? level : null,
              });
            }}
          />
        </div>
        {selected ? (
          <>
            <div className="flex flex-wrap gap-2 m3-label-large" role="status">
              {selected.contextWindow > 0 && (
                <span className="rounded-full bg-m3-secondary-container px-4 py-2 text-m3-on-secondary-container">
                  {selected.contextWindow.toLocaleString()} token context
                </span>
              )}
              {selected.supportsTools && (
                <span className="rounded-full bg-m3-secondary-container px-4 py-2 text-m3-on-secondary-container">
                  Tools
                </span>
              )}
              {selected.supportsThinking && (
                <span className="rounded-full bg-m3-tertiary-container px-4 py-2 text-m3-on-tertiary-container">
                  Reasoning
                </span>
              )}
            </div>
            {levels.length > 0 && (
              <div className="flex flex-wrap items-center justify-between gap-2 m3-label-large">
                Reasoning effort
                <Select
                  value={settings.defaultThinkingLevel || "__default__"}
                  onValueChange={(level) =>
                    onSave({
                      defaultThinkingLevel:
                        level === "__default__" ? null : level,
                    })
                  }
                >
                  <SelectTrigger
                    aria-label="Reasoning effort"
                    variant="outline"
                    className="h-12 w-48 rounded-full px-4"
                  >
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="__default__">Model default</SelectItem>
                    {levels.map((level) => (
                      <SelectItem key={level} value={level}>
                        {level}
                      </SelectItem>
                    ))}
                    {settings.defaultThinkingLevel &&
                      !levels.includes(settings.defaultThinkingLevel) && (
                        <SelectItem
                          disabled
                          value={settings.defaultThinkingLevel}
                        >
                          {settings.defaultThinkingLevel} (unavailable)
                        </SelectItem>
                      )}
                  </SelectContent>
                </Select>
              </div>
            )}
          </>
        ) : (
          <p role="status">
            Select a supported model to run agent walkthroughs. You can still
            explore the workspace without one.
          </p>
        )}
      </div>
      <Button variant="tonal" className="h-12 px-5" onClick={onProviders}>
        Configure or refresh providers
      </Button>
    </div>
  );
}
