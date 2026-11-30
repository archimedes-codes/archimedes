import type { ReactElement } from "react";

/**
 * The eight known providers that get a one-click quick-add logo button (the
 * "featured" set). Order is the order the buttons render in.
 *
 * Every other `KNOWN_PROVIDERS` template is reached through the "More
 * providers…" select instead: a logo button for all twenty would be clutter
 * (six OpenCode Go/Zen wire variants and the China/Global regional pairs share
 * one brand each). These ids are the catalog ids in `src-tauri/src/config.rs`.
 */
export const FEATURED_PROVIDER_IDS = [
  "openai",
  "anthropic",
  "xai",
  "openrouter",
  "deepseek",
  "kimi",
  "minimax",
  "zai",
] as const;

/** A provider id with a bundled logo mark. */
export type FeaturedProviderId = (typeof FEATURED_PROVIDER_IDS)[number];

/**
 * Each mark is a single 24×24 path drawn with `currentColor`, so it takes the
 * surrounding text colour and stays correct under light, dark and every
 * Palette. No mark is an external image: a remote logo would break offline,
 * would leak an outbound request from Settings, and would clash with Palettes
 * (see docs/research/settings-redesign-design.md).
 */
const LOGO_PATHS: Record<FeaturedProviderId, string> = {
  // A six-petal knot, the OpenAI-style mark.
  openai:
    "M12 2.5a4.6 4.6 0 0 1 4.4 3.2 4.6 4.6 0 0 1 4.6 4.5 4.6 4.6 0 0 1-1.1 7.6 4.6 4.6 0 0 1-6.9 4 4.6 4.6 0 0 1-7.9-2.1 4.6 4.6 0 0 1 .8-7.7A4.6 4.6 0 0 1 12 2.5zm0 2.2a2.4 2.4 0 0 0-2.3 1.7l2.3 1.3 2.3-1.3A2.4 2.4 0 0 0 12 4.7zm4.2 1.6-2.3 1.3v2.7l2.3 1.3a2.4 2.4 0 0 0 0-5.3zm-8.4 0a2.4 2.4 0 0 0 0 5.3l2.3-1.3V7.6l-2.3-1.3zM12 9.6l-2.3 1.3v2.7l2.3 1.3 2.3-1.3v-2.7L12 9.6z",
  // An angular "A" (a roof with a crossbar).
  anthropic:
    "M13.8 3.5h3.1L22 20.5h-3.1l-1.2-3.4h-5.4l-1.2 3.4H8.1L13.8 3.5zm-1.5 0h-2.8L2 20.5h3l1.3-3.5h5.7l1.3 3.5h3L12.3 3.5zm-.9 5.9 2.1 6h-4.2l2.1-6z",
  // A bold "X".
  xai: "M3 3h4.6l4.3 6.2L16.5 3H21l-6.7 9.3L21.4 21h-4.6l-4.7-6.8L6.6 21H2.1l6.9-9.6L3 3zm4.4 1.9 9.9 14.2h1.9L9.3 4.9H7.4z",
  // A pair of stacked routing loops.
  openrouter:
    "M2.5 7.5h3.6c2.4 0 3.5 1.2 4.7 3.6l.7 1.4c.8 1.6 1.9 2.4 3.8 2.4h3.2l-2.1-2.1 1.3-1.3L22.8 15l-3.9 3.9-1.3-1.3 2.1-2.1h-3.2c-2.6 0-4.1-1.2-5.2-3.4l-.7-1.4c-.9-1.8-1.7-2.5-3.3-2.5H2.5v-1.8zm0 8.3h3.6c1.6 0 2.4-.7 3.3-2.5l.1-.1 1.2 1.6c-1.1 1.9-2.4 2.8-4.5 2.8H2.5v-1.8z",
  // A stylised whale tail / wave.
  deepseek:
    "M3.5 9.5c1.6-1.1 3.4-1.4 5.2-.8 1.2.4 2.2 1.2 3.2 1.2h.7c1.3-.1 2.2-1 3.2-2.3l1.3 1.1c-1.1 1.6-2.4 2.8-4.2 2.9h-.6c-1.3 0-2.3-.8-3.5-1.2-1.3-.4-2.6-.1-3.7.6l-.3-.5zM4.2 13.6c1.5-.9 3.2-1.1 4.9-.5 1.4.5 2.4 1.3 3.5 1.3h.9c1.1-.1 2-.8 2.9-1.9l1.2 1c-1.1 1.4-2.5 2.5-4.2 2.6h-.7c-1.3 0-2.4-.8-3.5-1.2-1.2-.4-2.5-.2-3.7.5l-.3-.5z",
  // A crescent (the Kimi moon).
  kimi: "M14.6 2.8a9.2 9.2 0 1 0 6.6 15.1A7.6 7.6 0 0 1 14.6 2.8z",
  // Two interlocking arcs (the MiniMax pair).
  minimax:
    "M4 5h3.2l4.8 8.3L16.8 5H20v14h-3V10.6l-3.9 6.7h-.6L8 10.6V19H4V5z",
  // A "Z" with a slash.
  zai: "M4 4h16v2.6L9.2 17.9H20V20H4v-2.6l10.8-11.3H4V4z",
};

/** Whether a provider id has a bundled logo mark. */
export function hasProviderLogo(id: string): id is FeaturedProviderId {
  return (FEATURED_PROVIDER_IDS as readonly string[]).includes(id);
}

/**
 * The logo mark for a featured provider. Decorative: the quick-add button
 * carries the accessible name (`Add <name>`), so the SVG is `aria-hidden`.
 * Renders nothing for an id with no mark.
 */
export function ProviderLogo({
  id,
  className = "size-4",
}: {
  id: string;
  className?: string;
}): ReactElement | null {
  if (!hasProviderLogo(id)) return null;
  return (
    <svg
      viewBox="0 0 24 24"
      fill="currentColor"
      aria-hidden="true"
      focusable="false"
      className={className}
    >
      <path d={LOGO_PATHS[id]} />
    </svg>
  );
}
