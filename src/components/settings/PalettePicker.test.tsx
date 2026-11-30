import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { AppSettings } from "@/lib/tauri";
import { PALETTES } from "@/lib/palettes";
import PalettePicker, { previewClassNames } from "./PalettePicker";

afterEach(() => {
  cleanup();
});

/** The radiogroup the picker renders. */
function group(): HTMLElement {
  return screen.getByRole("radiogroup", { name: "Palette" });
}

/** The card (role=radio) for one Palette, by its visible label. */
function card(label: string): HTMLElement {
  return within(group()).getByRole("radio", { name: label });
}

describe("previewClassNames", () => {
  // The exact class list each preview frame carries. The order is pinned because
  // the plan's contract names it: the `dark` token first (dark mode only), then the
  // default-mode class, then the palette's own class. Light NEVER carries a bare
  // `dark` token — a light preview that did would paint the dark reading.
  it.each([
    ["default", "dark", "dark theme-default-dark"],
    ["default", "light", "theme-default-light"],
    ["dracula", "dark", "dark theme-default-dark theme-dracula-dark"],
    ["everforest", "light", "theme-default-light theme-everforest-light"],
  ] as const)(
    "%s in %s mode → %j",
    (paletteId, mode, expected) => {
      expect(previewClassNames(paletteId, mode)).toBe(expected);
    },
  );

  it("never carries a bare `dark` token in light mode, for any Palette", () => {
    for (const palette of PALETTES) {
      const classes = previewClassNames(palette.id, "light").split(" ");
      expect(classes, `${palette.id} light`).not.toContain("dark");
    }
  });

  it("dedupes, so a repeated token is never emitted twice", () => {
    // `theme-default-dark` and the palette class are distinct for every registered
    // Palette, but the dedupe is part of the contract: the join must never repeat a
    // token, whatever the registry holds.
    for (const palette of PALETTES) {
      for (const mode of ["light", "dark"] as const) {
        const classes = previewClassNames(palette.id, mode).split(" ");
        expect(new Set(classes).size, `${palette.id} ${mode}`).toBe(classes.length);
      }
    }
  });
});

describe("PalettePicker", () => {
  const noop = () => {};

  it("renders one radio per registered Palette, in registry order", () => {
    render(<PalettePicker theme="dark" palette={null} onChange={noop} />);
    const labels = within(group())
      .getAllByRole("radio")
      .map((radio) => radio.getAttribute("aria-label"));
    expect(labels).toEqual(PALETTES.map((palette) => palette.label));
  });

  it("is a radiogroup, labelled 'Palette' by default", () => {
    render(<PalettePicker theme="dark" palette={null} onChange={noop} />);
    expect(group()).toBeTruthy();
  });

  it("honours an explicit aria-label", () => {
    render(
      <PalettePicker
        theme="dark"
        palette={null}
        onChange={noop}
        ariaLabel="Colour scheme"
      />,
    );
    expect(screen.getByRole("radiogroup", { name: "Colour scheme" })).toBeTruthy();
  });

  it("checks the Default card for a null palette, and no other", () => {
    render(<PalettePicker theme="dark" palette={null} onChange={noop} />);
    for (const palette of PALETTES) {
      const expected = palette.id === "default" ? "true" : "false";
      expect(card(palette.label).getAttribute("aria-checked"), palette.label).toBe(
        expected,
      );
    }
  });

  it("checks the stored palette's card", () => {
    render(<PalettePicker theme="dark" palette="everforest" onChange={noop} />);
    expect(card("Everforest").getAttribute("aria-checked")).toBe("true");
    expect(card("Default").getAttribute("aria-checked")).toBe("false");
  });

  it("falls back to the Default card for an off-list palette, never a blank selection", () => {
    // A hand-edited `"solarized"` resolves to the Default palette (`paletteFor`),
    // so the Default card is the one the user reads as active — an unchecked group
    // would misreport what is on screen.
    render(
      <PalettePicker
        theme="dark"
        palette={"solarized" as AppSettings["palette"]}
        onChange={noop}
      />,
    );
    expect(card("Default").getAttribute("aria-checked")).toBe("true");
    const checked = within(group())
      .getAllByRole("radio")
      .filter((radio) => radio.getAttribute("aria-checked") === "true");
    expect(checked).toHaveLength(1);
  });

  it("calls onChange with the clicked Palette's id when a different card is picked", () => {
    const onChange = vi.fn();
    render(<PalettePicker theme="dark" palette={null} onChange={onChange} />);
    fireEvent.click(card("Everforest"));
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith("everforest");
  });

  it("saves null when the Default card is picked (the default sentinel)", () => {
    const onChange = vi.fn();
    render(<PalettePicker theme="dark" palette="dracula" onChange={onChange} />);
    fireEvent.click(card("Default"));
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith(null);
  });

  it("saves every non-default Palette as itself, never a fallback id", () => {
    // The measured failure this picker must not repeat: a two-arm save rule that
    // named the options it knew wrote `"dracula"` for a third Palette. Every
    // non-default card saves its OWN id.
    for (const palette of PALETTES.filter((p) => p.id !== "default")) {
      const onChange = vi.fn();
      const { unmount } = render(
        <PalettePicker theme="dark" palette={null} onChange={onChange} />,
      );
      fireEvent.click(card(palette.label));
      expect(onChange, palette.label).toHaveBeenCalledWith(palette.id);
      unmount();
    }
  });

  it("does not call onChange when the already-selected card is clicked", () => {
    const onChange = vi.fn();
    render(<PalettePicker theme="dark" palette="everforest" onChange={onChange} />);
    fireEvent.click(card("Everforest"));
    expect(onChange).not.toHaveBeenCalled();
  });

  it("marks only the selected card with a check icon", () => {
    render(<PalettePicker theme="dark" palette="catppuccin" onChange={noop} />);
    const checks = group().querySelectorAll("[data-palette-check]");
    expect(checks).toHaveLength(1);
    expect(card("Catppuccin").querySelector("[data-palette-check]")).toBeTruthy();
  });

  it("gives each card a live, aria-hidden preview frame scoped to its palette", () => {
    render(<PalettePicker theme="light" palette={null} onChange={noop} />);
    for (const palette of PALETTES) {
      const frame = group().querySelector(
        `[data-palette-preview="${palette.id}"]`,
      );
      expect(frame, palette.id).toBeTruthy();
      expect(frame!.getAttribute("aria-hidden"), palette.id).toBe("true");
    }
  });

  it("paints each preview with the reading that applies, so a dark-only Palette shows dark in light mode", () => {
    render(<PalettePicker theme="light" palette={null} onChange={noop} />);
    const dracula = group().querySelector('[data-palette-preview="dracula"]');
    expect(dracula!.getAttribute("data-preview-mode")).toBe("dark");
    const everforest = group().querySelector(
      '[data-palette-preview="everforest"]',
    );
    expect(everforest!.getAttribute("data-preview-mode")).toBe("light");
  });

  it("uses the dark reading for every preview when the theme is dark", () => {
    render(<PalettePicker theme="dark" palette={null} onChange={noop} />);
    for (const palette of PALETTES) {
      const frame = group().querySelector(
        `[data-palette-preview="${palette.id}"]`,
      );
      expect(frame!.getAttribute("data-preview-mode"), palette.id).toBe("dark");
    }
  });

  it("keeps the preview decorative: no dark: utilities anywhere inside the scoped previews", () => {
    // The reviewer's finding: scope the scan to the preview frames and their
    // descendants. A `dark:` utility inside a preview would resolve against the
    // APP's `.dark` class, not the palette's, so the preview would lie about its
    // reading. Scoping the query keeps the check to the previews themselves.
    render(<PalettePicker theme="dark" palette={null} onChange={noop} />);
    const scoped = group().querySelectorAll(
      "[data-palette-preview], [data-palette-preview] [class]",
    );
    expect(scoped.length).toBeGreaterThan(0);
    for (const node of Array.from(scoped)) {
      const className = node.getAttribute("class") ?? "";
      expect(className, className).not.toMatch(/(^|\s)dark:/);
    }
  });

  it("keeps the preview text-free, so the card's label is the only text", () => {
    render(<PalettePicker theme="dark" palette={null} onChange={noop} />);
    for (const palette of PALETTES) {
      const frame = group().querySelector(
        `[data-palette-preview="${palette.id}"]`,
      );
      expect(frame!.textContent, palette.id).toBe("");
    }
  });

  it("keeps the footer label OUTSIDE the scoped preview frame", () => {
    // The footer must read in the APP's own tokens, so it sits beside the frame,
    // not inside it.
    render(<PalettePicker theme="dark" palette={null} onChange={noop} />);
    const frame = group().querySelector('[data-palette-preview="everforest"]');
    expect(frame!.textContent).toBe("");
    expect(within(card("Everforest")).getByText("Everforest")).toBeTruthy();
    expect(frame!.contains(within(card("Everforest")).getByText("Everforest"))).toBe(
      false,
    );
  });

  it("marks a dark-only Palette with a 'Dark only' note, wired by aria-describedby", () => {
    render(<PalettePicker theme="light" palette={null} onChange={noop} />);
    const dracula = card("Dracula");
    const note = within(dracula).getByText("Dark only");
    expect(note.getAttribute("id")).toBe("palette-dracula-note");
    expect(note.getAttribute("title")).toBe(
      "Always dark — overrides the Theme setting",
    );
    expect(dracula.getAttribute("aria-describedby")).toBe("palette-dracula-note");
  });

  it("does not mark a two-reading Palette as dark-only", () => {
    render(<PalettePicker theme="light" palette={null} onChange={noop} />);
    const everforest = card("Everforest");
    expect(within(everforest).queryByText("Dark only")).toBeNull();
    expect(everforest.getAttribute("aria-describedby")).toBeNull();
  });
});
