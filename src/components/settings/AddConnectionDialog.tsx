import type { ReactElement } from "react";
import type { KnownProvider, WireApi } from "@/lib/tauri";
import { cn } from "@/components/lib/utils";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { FEATURED_PROVIDER_IDS, ProviderLogo } from "./providerLogos";
import { apiLabel } from "./ModelConnectionEditor";

export interface AddConnectionChoicesProps {
  knownProviders: KnownProvider[];
  providersOnly?: boolean;
  hasCodex?: boolean;
  onAddCodex?: () => void;
  hasAntigravity?: boolean;
  onAddProvider: (template?: {
    name?: string;
    baseUrl?: string;
    api?: WireApi;
    keyUrl?: string;
  }) => void;
  onAddAntigravity?: () => void;
  onAddCustomHarness?: () => void;
}

/**
 * Shared quick-add surface for Model providers (8 featured logos + More
 * providers + Custom provider) and External ACP harnesses (Antigravity +
 * Custom ACP harness). Rendered inline on empty state / Onboarding and inside
 * `AddConnectionDialog` once connections exist.
 */
export function AddConnectionChoices({
  knownProviders,
  providersOnly = false,
  hasCodex = false,
  onAddCodex,
  hasAntigravity = false,
  onAddProvider,
  onAddAntigravity,
  onAddCustomHarness,
}: AddConnectionChoicesProps): ReactElement {
  const addTemplate = (template: KnownProvider) =>
    onAddProvider({
      name: template.name,
      baseUrl: template.baseUrl,
      api: template.api,
      keyUrl: template.keyUrl,
    });

  const featured = FEATURED_PROVIDER_IDS.map((id) =>
    knownProviders.find((template) => template.id === id),
  ).filter((template): template is KnownProvider => template !== undefined);

  const others = knownProviders.filter(
    (template) =>
      !(FEATURED_PROVIDER_IDS as readonly string[]).includes(template.id),
  );

  return (
    <div className="space-y-5">
      <div className="space-y-3">
        {!providersOnly ? (
          <div className="m3-label-medium-emph uppercase tracking-[0.08em] text-foreground-subtle">
            Model providers
          </div>
        ) : null}
        <div className="flex flex-wrap items-center gap-2">
          {featured.map((template) => (
            <Button
              key={template.id}
              type="button"
              variant="outline"
              aria-label={`Add ${template.name}`}
              onClick={() => addTemplate(template)}
              className={cn(
                "border-m3-outline-variant bg-m3-surface-low hover:bg-m3-secondary-container/70 hover:text-m3-on-secondary-container",
                providersOnly && "m3-label-large-emph h-12 px-5",
              )}
            >
              <ProviderLogo id={template.id} />
              {template.name}
            </Button>
          ))}
          <Select
            value=""
            onValueChange={(id) => {
              const template = others.find((t) => t.id === id);
              if (template) addTemplate(template);
            }}
          >
            <SelectTrigger
              aria-label="More providers"
              className="w-56 rounded-full"
            >
              <SelectValue placeholder="More providers…" />
            </SelectTrigger>
            <SelectContent>
              {others.map((template) => (
                <SelectItem key={template.id} value={template.id}>
                  {`${template.name} — ${apiLabel(template.api)}`}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Button
            type="button"
            variant="tonal"
            onClick={() => onAddProvider()}
          >
            Custom provider
          </Button>
        </div>
      </div>

      {!providersOnly && onAddAntigravity && onAddCustomHarness ? (
        <div className="space-y-2.5 border-t border-m3-outline-variant/80 pt-4">
          <div className="m3-label-medium-emph uppercase tracking-[0.08em] text-foreground-subtle">
            External harnesses (ACP)
          </div>
          <p className="text-ui-xs text-foreground-subtle">
            Adding Codex downloads a private copy of Node.js, Codex and its ACP adapter.
            Sign in through your browser if prompted.
          </p>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="button"
              variant="tonal"
              disabled={hasAntigravity}
              onClick={onAddAntigravity}
            >
              Add Antigravity (agy acp)
            </Button>
            {onAddCodex && (
              <Button type="button" variant="tonal" disabled={hasCodex} onClick={onAddCodex}>
                Add Codex (codex-acp)
              </Button>
            )}
            <Button
              type="button"
              variant="outline"
              onClick={onAddCustomHarness}
            >
              Custom ACP harness
            </Button>
          </div>
        </div>
      ) : null}
    </div>
  );
}

/**
 * On-demand dialog opened when clicking "+ Add connection" in Settings → Models.
 */
export function AddConnectionDialog({
  open,
  onClose,
  ...choicesProps
}: AddConnectionChoicesProps & {
  open: boolean;
  onClose: () => void;
}): ReactElement {
  return (
    <Dialog open={open} onOpenChange={(nextOpen) => !nextOpen && onClose()}>
      <DialogContent className="sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>Add connection</DialogTitle>
          <DialogDescription>
            Choose a model provider template, custom OpenAI/Anthropic endpoint,
            or external ACP harness.
          </DialogDescription>
        </DialogHeader>
        <AddConnectionChoices
          {...choicesProps}
          onAddProvider={(template) => {
            if (template === undefined) {
              choicesProps.onAddProvider();
            } else {
              choicesProps.onAddProvider(template);
            }
            onClose();
          }}
          onAddAntigravity={
            choicesProps.onAddAntigravity
              ? () => {
                  choicesProps.onAddAntigravity?.();
                  onClose();
                }
              : undefined
          }
          onAddCodex={
            choicesProps.onAddCodex
              ? () => {
                  choicesProps.onAddCodex?.();
                  onClose();
                }
              : undefined
          }
          onAddCustomHarness={
            choicesProps.onAddCustomHarness
              ? () => {
                  choicesProps.onAddCustomHarness?.();
                  onClose();
                }
              : undefined
          }
        />
      </DialogContent>
    </Dialog>
  );
}
