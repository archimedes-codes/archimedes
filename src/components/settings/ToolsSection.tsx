import { useState, type ReactElement } from "react";
import { CheckIcon, RotateCcwIcon, SearchIcon } from "lucide-react";
import type { AppSettings } from "@/lib/tauri";
import { cn } from "@/components/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { SettingsDataRow, SettingsGroupCard } from "./primitives";
import { SettingsPageHeader, SettingsSectionGroup } from "./SettingsLayout";
import { SECTION_HEADERS } from "./settingsSections";

export interface ToolsSectionProps {
  settings: AppSettings | null;
  tools: string[];
  onToggleTool: (name: string) => void;
  onResetAll?: () => void;
}

/**
 * Settings → Tools: the composed engine + host tool filter (`enabledTools`).
 * An empty list (`[]`) means all tools are enabled; selecting specific tools
 * narrows new sessions and agent definition tool lists (ADR 0127).
 */
export default function ToolsSection({
  settings,
  tools,
  onToggleTool,
  onResetAll,
}: ToolsSectionProps): ReactElement | null {
  const [query, setQuery] = useState("");
  if (settings === null) return null;

  const selectedCount = settings.enabledTools.length;
  const allEnabled = selectedCount === 0;
  const needle = query.trim().toLowerCase();
  const filteredTools =
    needle === ""
      ? tools
      : tools.filter((name) => name.toLowerCase().includes(needle));

  const statusText =
    tools.length === 0
      ? "Loading tools…"
      : allEnabled
        ? `All ${tools.length} tools enabled`
        : `${selectedCount} of ${tools.length} tools selected`;

  return (
    <div className="space-y-6">
      <SettingsPageHeader
        title={SECTION_HEADERS.tools.title}
        subtitle={SECTION_HEADERS.tools.subtitle}
        actions={
          !allEnabled && onResetAll ? (
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={onResetAll}
              className="gap-1.5"
            >
              <RotateCcwIcon className="size-3.5" aria-hidden="true" />
              Enable all tools
            </Button>
          ) : undefined
        }
      />

      <SettingsSectionGroup
        title="Enabled tools"
        description={
          allEnabled
            ? "Leave all unchecked to allow every built-in tool in new sessions."
            : "Only checked tools are exposed to new sessions and agent definitions."
        }
        action={
          <span className="text-ui-xs font-medium text-foreground-subtle">
            {statusText}
          </span>
        }
      >
        <SettingsGroupCard>
          <SettingsDataRow settingId="tools.enabledTools">
            <div className="space-y-3">
              {tools.length > 0 ? (
                <div className="relative max-w-sm">
                  <SearchIcon
                    className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-foreground-subtle"
                    aria-hidden="true"
                  />
                  <Input
                    type="search"
                    value={query}
                    onChange={(e) => setQuery(e.currentTarget.value)}
                    placeholder="Filter tools…"
                    aria-label="Filter tools"
                    className="pl-8"
                  />
                </div>
              ) : null}

              {tools.length === 0 ? (
                <div className="py-2 text-ui-sm text-foreground-subtlest">
                  Loading…
                </div>
              ) : filteredTools.length === 0 ? (
                <div className="py-2 text-ui-sm text-foreground-subtle">
                  No tools match "{query}".
                </div>
              ) : (
                <div className="flex flex-wrap gap-1.5">
                  {filteredTools.map((name) => {
                    const checked = settings.enabledTools.includes(name);
                    return (
                      <label
                        key={name}
                        className={cn(
                          "m3-morph-toggle inline-flex h-8 cursor-pointer select-none items-center gap-1.5 rounded-[8px] border px-3 text-ui-sm transition-[background-color,color,border-color,border-radius] duration-150 focus-within:ring-2 focus-within:ring-ring/50",
                          checked
                            ? "border-transparent bg-m3-secondary-container font-medium text-m3-on-secondary-container"
                            : "border-m3-outline-variant bg-m3-surface-low text-foreground hover:bg-hover",
                        )}
                      >
                        <input
                          type="checkbox"
                          checked={checked}
                          aria-label={`Enable tool ${name}`}
                          onChange={() => onToggleTool(name)}
                          className="sr-only"
                        />
                        {checked ? (
                          <CheckIcon
                            className="size-3.5 shrink-0"
                            aria-hidden="true"
                          />
                        ) : null}
                        <span className="font-mono text-ui-xs">{name}</span>
                      </label>
                    );
                  })}
                </div>
              )}
            </div>
          </SettingsDataRow>
        </SettingsGroupCard>
      </SettingsSectionGroup>
    </div>
  );
}
