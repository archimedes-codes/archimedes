import type {
  AgentOverrides,
  AppSettings,
  ModelDto,
  ProviderConfig,
  WireApi,
} from "./tauri";

/** A ZCode-style slug: lowercase alphanumeric + `-`. */
export function slugifyProviderName(name: string): string {
  return name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}

/** A slug de-duped against the taken ids (a `-2` / `-3` suffix). */
export function uniqueProviderSlug(slug: string, taken: Set<string>): string {
  let id = slug;
  let n = 2;
  while (taken.has(id)) {
    id = `${slug}-${n}`;
    n += 1;
  }
  return id;
}

/**
 * Remap a settings-level model reference (`"<providerId>/<modelId>"`) from a
 * provider's old id to its new one. A `null` / non-matching key is untouched.
 */
export function remapModelRef(
  key: string | null,
  oldId: string,
  newId: string,
): string | null {
  if (key === null || !key.startsWith(`${oldId}/`)) return key;
  return `${newId}${key.slice(oldId.length)}`;
}

/** Remap the `defaultThinkingLevels` keys (`"<providerId>/<modelId>"`). */
export function remapModelRefs(
  refs: Record<string, string>,
  oldId: string,
  newId: string,
): Record<string, string> {
  const next: Record<string, string> = {};
  for (const [key, value] of Object.entries(refs)) {
    next[remapModelRef(key, oldId, newId) as string] = value;
  }
  return next;
}

/**
 * Compute the settings patch for committing a field on provider `index`
 * (including id derivation from name and remapping model references when the id
 * changes), returning the patch alongside the provider's resulting id.
 */
export function buildCommitProviderPatch(
  settings: AppSettings,
  index: number,
  patch: Partial<ProviderConfig>,
): { nextSettings: Partial<AppSettings>; providerId: string } {
  const current = settings.providers[index];
  const next = { ...current, ...patch };
  const slug = slugifyProviderName(next.name);
  let id = next.id;
  if (slug !== "") {
    const taken = new Set(
      settings.providers
        .map((p, i) => (i === index ? null : p.id))
        .filter((v): v is string => v !== null),
    );
    id = uniqueProviderSlug(slug, taken);
  }
  const nextSettings: Partial<AppSettings> = {
    providers: settings.providers.map((p, i) =>
      i === index ? { ...next, id } : p,
    ),
  };
  if (id !== current.id) {
    nextSettings.defaultModel = remapModelRef(
      settings.defaultModel,
      current.id,
      id,
    );
    nextSettings.defaultThinkingLevels = remapModelRefs(
      settings.defaultThinkingLevels,
      current.id,
      id,
    );
    const remappedOverrides: AgentOverrides = {};
    for (const [name, override] of Object.entries(settings.agentOverrides)) {
      if (override.model === undefined) {
        remappedOverrides[name] = { ...override };
        continue;
      }
      remappedOverrides[name] = {
        ...override,
        model: remapModelRef(override.model, current.id, id) ?? override.model,
      };
    }
    nextSettings.agentOverrides = remappedOverrides;
  }
  return { nextSettings, providerId: id };
}

export interface AddProviderTemplate {
  name?: string;
  baseUrl?: string;
  api?: WireApi;
  keyUrl?: string;
}

/**
 * Compute the settings patch and de-duped id for adding a new provider row
 * (either from a known-provider template or a blank custom row).
 */
export function buildAddProviderPatch(
  settings: AppSettings,
  template?: AddProviderTemplate,
): { nextSettings: Partial<AppSettings>; addedId: string } {
  const name = template?.name ?? "";
  const slug = slugifyProviderName(name);
  const base =
    slug !== "" ? slug : `provider-${settings.providers.length + 1}`;
  const existing = new Set(settings.providers.map((p) => p.id));
  const addedId = uniqueProviderSlug(base, existing);
  return {
    addedId,
    nextSettings: {
      providers: [
        ...settings.providers,
        {
          id: addedId,
          name,
          baseUrl: template?.baseUrl ?? "",
          apiKey: "",
          api: template?.api ?? "openai-completions",
          keyUrl: template?.keyUrl ?? null,
        },
      ],
    },
  };
}

/**
 * Collect the union of advertised thinking levels across `models` in first-seen
 * order, plus any stored `defaultThinkingLevel` outside that union.
 */
export function resolveThinkingLevelOptions(
  models: readonly ModelDto[],
  defaultThinkingLevel: string | null | undefined,
): {
  thinkingLevelUnion: string[];
  storedLevelOutsideUnion: string | null;
} {
  const levels = new Set<string>();
  for (const model of models) {
    for (const level of model.thinkingLevels) levels.add(level);
  }
  const thinkingLevelUnion = [...levels];
  const storedLevel = defaultThinkingLevel ?? null;
  const storedLevelOutsideUnion =
    storedLevel !== null &&
    storedLevel !== "" &&
    !thinkingLevelUnion.includes(storedLevel)
      ? storedLevel
      : null;
  return { thinkingLevelUnion, storedLevelOutsideUnion };
}
