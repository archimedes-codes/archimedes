import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

import GeneralSection from "./GeneralSection";
import { alertSoundUrl, playAlertCue } from "@/lib/alertSound";
import type { AppSettings } from "@/lib/tauri";
import { makeSettings } from "@/test/fixtures/settings";

/**
 * `GeneralSection` is a presentational component: every piece of state stays in
 * `SettingsPage`, and the section talks to it through `onSave`, the immediate-save
 * patch. So the unit test renders the section with a settings document and a spy,
 * and asserts (a) each control RENDERS from the stored value and (b) each
 * interaction emits exactly the patch it should.
 *
 * `GeneralSection` had no test file at all when this one was created, and
 * `SettingsPage.test.tsx` is the tree's largest `.tsx`, so ADR 0113's ratchet
 * prefers a per-subject sibling over growing it. The rows the page already pins
 * elsewhere (the `#` mention, session naming, attention alerts) are NOT re-tested
 * here; only the row ORDER is, because that is this component's own layout claim.
 * The one case that used to be about a mode row (the mode-visibility toggles that
 * MOVED here from General) is now a "does not duplicate" negative pin, which is
 * all that is left of it once Settings → Modes owns the only such rows.
 */

// The cue module is imported by `GeneralSection` BY PATH (`@/lib/alertSound` — it
// is deliberately not a barrel export, per the `attentionFocusSignal.ts`
// precedent), so this file mocks it by path too. `alertSoundUrl` stays REAL on
// purpose: the preview button's `disabled` rule is a claim about the real preset
// map (an id with no shipped clip has nothing to preview), and a stubbed lookup
// would make that case pass for the wrong reason. Only `playAlertCue` — the side
// effect a test cannot hear — is replaced.
vi.mock("@/lib/alertSound", async () => {
  const actual = await vi.importActual<typeof import("@/lib/alertSound")>(
    "@/lib/alertSound",
  );
  return { ...actual, playAlertCue: vi.fn() };
});

const renderSection = (settings: Partial<AppSettings> = {}) => {
  const onSave = vi.fn();
  render(
    <GeneralSection
      settings={makeSettings(settings)}
      models={[]}
      tools={[]}
      onSave={onSave}
      onToggleTool={vi.fn()}
    />,
  );
  return onSave;
};

// Every case above calls `render`; without this the DOM accumulates and the
// second case's `getByRole` would match two controls.
afterEach(() => {
  cleanup();
});

describe("GeneralSection — mode controls moved to Settings → Modes", () => {
  it("does not duplicate mode visibility toggles or Primary mode in General", () => {
    renderSection({ chatEnabled: true });
    expect(
      screen.queryByRole("switch", { name: "Show Chat in the mode switcher" }),
    ).toBeNull();
    expect(screen.queryByRole("combobox", { name: "Primary mode" })).toBeNull();
  });
});

describe("GeneralSection — the Alert sound select (ADR 0133)", () => {
  it("shows Alert from the default document, and offers all six labels in order", () => {
    // `"alert"` is both the `AppSettings` serde default and `makeSettings`'s value,
    // so an untouched document reads "Alert" — the shipped behaviour is an
    // audible cue, and the order here is the order the person reads.
    renderSection();
    const trigger = screen.getByRole("combobox", { name: "Alert sound" });
    expect(
      trigger.querySelector("[data-slot=select-value]")?.textContent,
    ).toBe("Alert");
    fireEvent.click(trigger);
    expect(
      screen.getAllByRole("option").map((o) => o.textContent ?? ""),
    ).toEqual(["System default", "None", "Message pop", "Chime", "Mention", "Alert"]);
  });

  it("emits ONLY attentionAlertSound on change, and plays the picked cue immediately", () => {
    // Two claims, one interaction: the patch carries no sibling field (the delay
    // and the master switch must not be re-sent), and the pick is HEARD at the
    // moment it is made rather than at the next alert.
    const onSave = renderSection();
    fireEvent.click(screen.getByRole("combobox", { name: "Alert sound" }));
    fireEvent.click(screen.getByRole("option", { name: "Chime" }));
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave).toHaveBeenCalledWith({ attentionAlertSound: "chime" });
    expect(playAlertCue).toHaveBeenCalledTimes(1);
    expect(playAlertCue).toHaveBeenCalledWith("chime");
  });

  it("plays the STORED clip when Preview is pressed, without saving anything", () => {
    const onSave = renderSection({ attentionAlertSound: "alert" });
    fireEvent.click(screen.getByRole("button", { name: "Play preview" }));
    expect(playAlertCue).toHaveBeenCalledTimes(1);
    expect(playAlertCue).toHaveBeenCalledWith("alert");
    // Preview is a listen, not a write: nothing reaches the document.
    expect(onSave).not.toHaveBeenCalled();
  });

  it("renders a stored id outside the five as stored, not as an empty trigger", () => {
    // The no-clamping rule, same shape as the delay row's: a hand-edited
    // `settings.json` is a real producer, and Radix renders the PLACEHOLDER for a
    // value with no matching item — an empty control would misrepresent what is
    // saved. `"bell"` has no clip and no label, and the row still says `bell`.
    renderSection({ attentionAlertSound: "bell" });
    expect(
      screen
        .getByRole("combobox", { name: "Alert sound" })
        .querySelector("[data-slot=select-value]")?.textContent,
    ).toBe("bell");
  });

  it('disables Preview for `none` and says so, rather than doing nothing silently', () => {
    // `alertSoundUrl("none")` is `undefined` — no clip shipped for it — so the
    // button is disabled and its label explains the silence. The same holds for
    // `system`, whose sound belongs to the notification server, not to us.
    for (const sound of ["none", "system"]) {
      renderSection({ attentionAlertSound: sound });
      const button = screen.getByRole("button", { name: "No sound to preview" });
      expect(button.hasAttribute("disabled")).toBe(true);
      cleanup();
      renderSection({ attentionAlertSound: sound });
      expect(
        screen.queryByRole("button", { name: "Play preview" }),
      ).toBeNull();
      cleanup();
    }
  });

  it('disables Preview for an id outside the five too — the lookup is the ONE rule', () => {
    // `"bell"` is not a preset the UI offers, but it is what the document holds,
    // and `alertSoundUrl` is the SAME lookup `playAlertCue` consults. The row must
    // NOT grow a second, divergent copy of "is there a clip for this?" — so an id
    // with no shipped clip gets the disabled button, exactly as `none` does,
    // instead of an enabled button that silently does nothing.
    renderSection({ attentionAlertSound: "bell" });
    expect(alertSoundUrl("bell")).toBeUndefined();
    const button = screen.getByRole("button", { name: "No sound to preview" });
    expect(button.hasAttribute("disabled")).toBe(true);
    fireEvent.click(button);
    expect(playAlertCue).not.toHaveBeenCalled();
  });

  it("says the app plays the cue and that the preview is the shipped file", () => {
    // The copy is the interface: the person needs to know the sound arrives even
    // though the window is unfocused (ADR 0133's whole reason) and that what they
    // preview is what an alert will play.
    renderSection();
    const trigger = screen.getByRole("combobox", { name: "Alert sound" });
    const row = trigger.closest(".border-t");
    expect(row).toBeTruthy();
    const text = row!.textContent ?? "";
    expect(text).toContain("plays");
    expect(text).toContain("preview");
  });
});

describe("GeneralSection — the hide-to-tray switch (D5)", () => {
  it("renders from the stored value, OFF on a default document", () => {
    // The shipped default, from `makeSettings`: close-to-tray is opt-in, so a
    // fresh install's switch is off and Close quits. A `Switch` whose `checked`
    // were `undefined` could not tell you which way it is, which is why the key
    // is REQUIRED on `AppSettings` rather than `closeToTray?`.
    renderSection();
    const control = screen.getByRole("switch", {
      name: "Hide to tray instead of quitting",
    });
    expect(control.getAttribute("aria-checked")).toBe("false");
    // And the ON state renders ON, so the control is reading the document rather
    // than sitting on a constant.
    cleanup();
    renderSection({ closeToTray: true });
    expect(
      screen
        .getByRole("switch", { name: "Hide to tray instead of quitting" })
        .getAttribute("aria-checked"),
    ).toBe("true");
  });

  it("saves closeToTray — and ONLY closeToTray — when flipped", () => {
    // THE WIRING, which is the part that is easy to omit and fatal to the feature:
    // `onCheckedChange` IS the save path (`SettingsPage` passes `update` from
    // `useSettingsDocument`, which writes the whole document back). A row with no
    // handler would render, move and persist nothing.
    const onSave = renderSection({ closeToTray: false });
    fireEvent.click(
      screen.getByRole("switch", { name: "Hide to tray instead of quitting" }),
    );
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave).toHaveBeenCalledWith({ closeToTray: true });

    cleanup();
    const offSaver = renderSection({ closeToTray: true });
    fireEvent.click(
      screen.getByRole("switch", { name: "Hide to tray instead of quitting" }),
    );
    expect(offSaver).toHaveBeenCalledTimes(1);
    expect(offSaver).toHaveBeenCalledWith({ closeToTray: false });
  });

  it("says what turning it on does and where the way back is", () => {
    // The copy is the interface: turning off "quit on Close" is a change to an
    // interaction every user already has, so the row has to name the consequence
    // (hidden, not quit) and the recovery (the tray's menu) in the row itself.
    renderSection();
    const row = screen
      .getByRole("switch", { name: "Hide to tray instead of quitting" })
      .closest(".border-t");
    expect(row).toBeTruthy();
    const text = row!.textContent ?? "";
    expect(text).toContain("hides it to the system tray");
    expect(text).toContain("tray's menu");
  });
});

describe("GeneralSection — the start-at-login switch (card #106)", () => {
  it("renders OFF on a default document — autostart is opt-in", () => {
    // The same default rule as hide-to-tray and the same reason: enabling writes
    // an entry into the user's login items that outlives the app, so the opt-in
    // is not negotiable and a fresh install's switch is off. `makeSettings` gives
    // `startAtLogin: false`, so an untouched document is the OFF document.
    renderSection();
    const control = screen.getByRole("switch", { name: "Start at login" });
    expect(control.getAttribute("aria-checked")).toBe("false");
  });

  it("turns startAtLogin ON — and sends ONLY startAtLogin — when flipped on", () => {
    // THE WIRING, exactly as the hide-to-tray row's: `onCheckedChange` IS the
    // save path. `onSave` is `SettingsPage`'s `update`, which merges the patch
    // into the document, so a patch carrying sibling fields would re-send values
    // the person never touched. The single key is the assertion, not a detail.
    const onSave = renderSection({ startAtLogin: false });
    fireEvent.click(screen.getByRole("switch", { name: "Start at login" }));
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave).toHaveBeenCalledWith({ startAtLogin: true });
  });

  it("turns startAtLogin OFF — and sends ONLY startAtLogin — when flipped off", () => {
    // The other direction, and the one the rollback story rides on: switching
    // back off removes the OS login entry. It has to emit the same narrow patch.
    const onSave = renderSection({ startAtLogin: true });
    fireEvent.click(screen.getByRole("switch", { name: "Start at login" }));
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave).toHaveBeenCalledWith({ startAtLogin: false });
  });
});

describe("GeneralSection — the settings-absent case", () => {
  it("renders nothing while the document is still loading", () => {
    // `settings === null` is the loading state; the section must not render
    // controls wired to `undefined` values.
    const { container } = render(
      <GeneralSection
        settings={null}
        models={[]}
        tools={[]}
        onSave={vi.fn()}
        onToggleTool={vi.fn()}
      />,
    );
    // `innerHTML`, not a jest-dom matcher — this repo's vitest setup carries none.
    expect(container.innerHTML).toBe("");
  });
});
