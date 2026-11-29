/**
 * The **desktop-owned Search-provider key** commands (ADR 0121): read its state,
 * write it.
 *
 * A Search provider is Host-tool territory — its substance acts on host-owned state
 * (the person's API key) and on nothing the engine confines — so the one that is NOT
 * in the crate keeps its credential in SQLite rather than on `WebSettings`, which is
 * still `fulcrum_harness::web::config::WebSettings` and whose new field is exactly the
 * crate release this route exists to avoid. That means the value is QUERIED and not
 * carried in the settings document, which is why there is no `AppSettings` field for
 * it and no entry for it in the settings fixtures.
 *
 * THE READ NEVER RETURNS A KEY. `SearchProviderKeyDto` carries `configured` and
 * `hasEnvOverride` and no secret, so the row that consumes it is write-only: an empty
 * field with a "Not configured" placeholder, plus a badge for the state. The
 * model-provider rows above this in the Settings page DO echo a stored key into a text
 * field; that pattern is deliberately not extended here — a projection that cannot
 * carry a credential cannot leak one through a log, a frame, or a cache.
 *
 * Because the read is a query rather than a prop, the row also has something the six
 * crate-side providers do not: its state survives a reload.
 */

import { invoke } from "@tauri-apps/api/core";
import type { SearchProviderKeyDto } from "../types";

/**
 * Which desktop-owned Search providers have a stored key (T5,
 * `get_search_provider_keys`).
 *
 * One row per desktop-owned provider, and it answers for a provider that has NO key
 * (`configured: false`) rather than omitting it — a Settings row cannot tell "not
 * configured" from "nothing to show" if absence is the only spelling. NEVER a secret
 * (see the module header). `hasEnvOverride` is the bit that lets the row say
 * "SPECSTREAM_API_KEY is set and takes precedence", because env-first resolution is
 * otherwise invisible: a person who edits the field while the variable is exported
 * sees no effect and concludes the app is broken.
 */
export async function getSearchProviderKeys(): Promise<SearchProviderKeyDto[]> {
  return invoke<SearchProviderKeyDto[]>("get_search_provider_keys");
}

/**
 * Store, replace, or CLEAR a desktop-owned Search provider's key (T5,
 * `set_search_provider_key`).
 *
 * An EMPTY `apiKey` clears it — the backend trims and an empty result deletes the row,
 * so there is no separate clear verb and no stored empty secret. The response is
 * `void` on purpose: nothing about a write echoes the value back. Re-read
 * {@link getSearchProviderKeys} to refresh the row's badge.
 *
 * Args are camelCase here; Tauri maps them to the Rust `provider_id` / `api_key`
 * parameters (both arg KEYS and the command NAME are pinned in `src/lib/tauri.test.ts`
 * — no Rust test registers this command, so a drift would surface only in the app).
 */
export async function setSearchProviderKey(
  providerId: string,
  apiKey: string,
): Promise<void> {
  return invoke("set_search_provider_key", { providerId, apiKey });
}
