import type { ReactElement } from "react";
import { MAX_FONT_PX, MIN_FONT_PX } from "@/lib/settings";
import type { AppSettings } from "@/lib/tauri";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  SettingsDataRow,
  SettingsGroupCard,
  SettingsRow,
  closedSelectValue,
  openSelectItems,
} from "./primitives";
import {
  EMPTY_STATE_ANIMATION_OPTIONS,
  EmptyStateAnimationPicker,
  FontSizeInput,
  SpinnerStylePicker,
} from "./controls";
import PalettePicker from "./PalettePicker";
import {
  normalizeVariant,
  RANDOM_SPINNER_STYLE,
} from "@/lib/braille-loader";
import { SettingsPageHeader, SettingsSectionGroup } from "./SettingsLayout";
import { SECTION_HEADERS } from "./settingsSections";

const THEME_OPTIONS = [
  { value: "system", label: "System (follow the OS)" },
  { value: "dark", label: "Dark" },
  { value: "light", label: "Light" },
] as const;

const UI_FONT_OPTIONS = [
  { value: "default", label: "Default (Noto Sans)" },
  { value: "ui-serif, Georgia, serif", label: "Serif" },
  {
    value: "ui-monospace, SFMono-Regular, Menlo, monospace",
    label: "Monospace",
  },
  { value: '"Noto Sans"', label: "Noto Sans" },
  { value: '"Roboto Flex"', label: "Roboto Flex" },
  { value: '"Fira Sans"', label: "Fira Sans" },
  { value: '"Martel Sans"', label: "Martel Sans" },
] as const;

const CODE_FONT_OPTIONS = [
  { value: "default", label: "Default (Fira Code)" },
  { value: '"JetBrains Mono"', label: "JetBrains Mono" },
  { value: '"Fira Code"', label: "Fira Code" },
  { value: '"Cascadia Code"', label: "Cascadia Code" },
  { value: "Menlo", label: "Menlo" },
  { value: "Consolas", label: "Consolas" },
] as const;

const FILM_ANIMATION_VALUES = EMPTY_STATE_ANIMATION_OPTIONS.map(
  (option) => option.value,
);

interface AppearanceSectionProps {
  settings: AppSettings | null;
  onSave: (patch: Partial<AppSettings>) => void;
}

/**
 * Settings → Appearance: cleanly grouped into Theme & palette, Typography,
 * and Motion.
 */
export default function AppearanceSection({
  settings,
  onSave,
}: AppearanceSectionProps): ReactElement | null {
  if (settings === null) return null;
  const uiFont = openSelectItems(settings.font.uiFamily, UI_FONT_OPTIONS);
  const codeFont = openSelectItems(settings.font.codeFamily, CODE_FONT_OPTIONS);
  const themeValues = THEME_OPTIONS.map((option) => option.value);

  return (
    <div className="space-y-6">
      <SettingsPageHeader
        title={SECTION_HEADERS.appearance.title}
        subtitle={SECTION_HEADERS.appearance.subtitle}
      />

      <SettingsSectionGroup title="Theme & palette">
        <SettingsGroupCard>
          <SettingsRow
            label="Theme"
            settingId="appearance.theme"
            control={
              <Select
                value={closedSelectValue(settings.theme, themeValues, "light")}
                onValueChange={(value) =>
                  onSave({ theme: value as AppSettings["theme"] })
                }
              >
                <SelectTrigger aria-label="Theme" className="w-48">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {THEME_OPTIONS.map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            }
          />
          <SettingsDataRow settingId="appearance.palette" className="px-5 py-4">
            <div className="flex flex-col gap-3">
              <div>
                <div className="m3-title-small-emph text-foreground">
                  Palette
                </div>
                <div className="mt-1 text-ui-sm leading-5 text-foreground-subtle">
                  Which hues the app wears across Light and Dark themes.
                </div>
              </div>
              <PalettePicker
                theme={settings.theme}
                palette={settings.palette}
                onChange={(palette) => onSave({ palette })}
              />
            </div>
          </SettingsDataRow>
        </SettingsGroupCard>
      </SettingsSectionGroup>

      <SettingsSectionGroup title="Typography">
        <SettingsGroupCard>
          <SettingsRow
            label="Font size"
            description="Base interface text size (12–20px)."
            settingId="appearance.fontSize"
            control={
              <FontSizeInput
                value={settings.font.sizePx}
                min={MIN_FONT_PX}
                max={MAX_FONT_PX}
                ariaLabel="Font size"
                onChange={(sizePx) =>
                  onSave({ font: { ...settings.font, sizePx } })
                }
              />
            }
          />
          <SettingsRow
            label="UI font"
            settingId="appearance.uiFont"
            control={
              <Select
                value={uiFont.value}
                onValueChange={(value) =>
                  onSave({
                    font: {
                      ...settings.font,
                      uiFamily: value === "default" ? null : value,
                    },
                  })
                }
              >
                <SelectTrigger aria-label="UI font" className="w-48">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {uiFont.items.map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            }
          />
          <SettingsRow
            label="Code font"
            settingId="appearance.codeFont"
            control={
              <Select
                value={codeFont.value}
                onValueChange={(value) =>
                  onSave({
                    font: {
                      ...settings.font,
                      codeFamily: value === "default" ? null : value,
                    },
                  })
                }
              >
                <SelectTrigger aria-label="Code font" className="w-48">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {codeFont.items.map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            }
          />
        </SettingsGroupCard>
      </SettingsSectionGroup>

      <SettingsSectionGroup title="Motion">
        <SettingsGroupCard>
          <SettingsDataRow
            settingId="appearance.spinnerStyle"
            className="px-5 py-4"
          >
            <SpinnerStylePicker
              // `?? RANDOM_SPINNER_STYLE` mirrors the hook's own fallback: an unset
              // setting IS random, so the picker shows Random as selected without
              // writing anything to disk. Defaulting the DISPLAY here must not be
              // what decides the behaviour — `useSpinnerStyle` is the single source.
              // Retired and unknown fixed values use the same display fallback as
              // playback, so a visible radio matches the spinner actually running.
              value={
                settings.spinnerStyle == null ||
                settings.spinnerStyle === RANDOM_SPINNER_STYLE
                  ? RANDOM_SPINNER_STYLE
                  : normalizeVariant(settings.spinnerStyle)
              }
              onChange={(spinnerStyle) => onSave({ spinnerStyle })}
              header={
                <div>
                  <div className="m3-title-small-emph text-foreground">
                    Thinking spinner
                  </div>
                  <div className="mt-1 text-ui-sm leading-5 text-foreground-subtle">
                    Working indicator animation while the agent is busy. Random
                    rotates whenever thinking text changes.
                  </div>
                </div>
              }
            />
          </SettingsDataRow>
          <SettingsRow
            label="Empty-session animation"
            description="Background animation for empty sessions. System reduced-motion always disables it."
            settingId="appearance.emptyStateAnimation"
            controlLayout="wide"
            control={
              <EmptyStateAnimationPicker
                value={closedSelectValue(
                  settings.emptyStateAnimation,
                  FILM_ANIMATION_VALUES,
                  "animated",
                )}
                onChange={(emptyStateAnimation) =>
                  onSave({ emptyStateAnimation })
                }
              />
            }
          />
        </SettingsGroupCard>
      </SettingsSectionGroup>
    </div>
  );
}
