import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import {
  FEATURED_PROVIDER_IDS,
  ProviderLogo,
  hasProviderLogo,
} from "./providerLogos";

/** The twelve `KNOWN_PROVIDERS` templates that are NOT featured (they live in
 * the "More providers…" select, so they must never get a logo button). */
const NON_FEATURED_KNOWN_IDS = [
  "zai-api",
  "bigmodel",
  "bigmodel-api",
  "alibaba-cn",
  "alibaba-intl",
  "xiaomi-mimo",
  "opencode-go-chat",
  "opencode-go-anthropic",
  "opencode-go-responses",
  "opencode-zen-chat",
  "opencode-zen-anthropic",
  "opencode-zen-responses",
];

describe("providerLogos", () => {
  it("features exactly the eight one-click providers, in plan order", () => {
    expect(FEATURED_PROVIDER_IDS).toEqual([
      "openai",
      "anthropic",
      "xai",
      "openrouter",
      "deepseek",
      "kimi",
      "minimax",
      "zai",
    ]);
  });

  it("gives every featured provider a logo", () => {
    for (const id of FEATURED_PROVIDER_IDS) {
      expect(hasProviderLogo(id)).toBe(true);
    }
  });

  it("has no logo for a known provider outside the featured eight", () => {
    for (const id of NON_FEATURED_KNOWN_IDS) {
      expect(hasProviderLogo(id)).toBe(false);
    }
    expect(hasProviderLogo("does-not-exist")).toBe(false);
  });

  it("renders an inline SVG that inherits colour via currentColor", () => {
    for (const id of FEATURED_PROVIDER_IDS) {
      const { container, unmount } = render(<ProviderLogo id={id} />);
      const svg = container.querySelector("svg");
      expect(svg, `svg for ${id}`).toBeTruthy();
      // Colour follows the surrounding text (light/dark/palette), never a
      // hard-coded brand hex: the <svg> paints with currentColor and its
      // child paths carry no fill of their own.
      expect(svg!.getAttribute("fill")).toBe("currentColor");
      expect(container.querySelectorAll("[fill]:not(svg)")).toHaveLength(0);
      expect(container.querySelectorAll("path").length).toBeGreaterThan(0);
      // Decorative: the button carries the accessible name, not the glyph.
      expect(svg!.getAttribute("aria-hidden")).toBe("true");
      unmount();
    }
  });


  it("renders nothing for an id with no logo", () => {
    const { container } = render(<ProviderLogo id="no-such-provider" />);
    expect(container.querySelector("svg")).toBeNull();
  });
});
