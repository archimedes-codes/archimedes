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
 * The Mail Mode rows are the reason this file exists — they had no coverage at all
 * (`GeneralSection` had no test file, and `SettingsPage.test.tsx` is the tree's
 * largest `.tsx`, so ADR 0113's ratchet prefers a per-subject sibling over growing
 * it). The rows the page already pins elsewhere (the `#` mention, session naming,
 * attention alerts) are NOT re-tested here; only the row ORDER is, because that is
 * this component's own layout claim.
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

describe("GeneralSection — the Mail Mode toggle", () => {
  it("renders OFF from the default document (Mail Mode ships with the button hidden)", () => {
    // Mail Mode is in no released build, so a fresh install has no Mail segment
    // and the switch reads unchecked. This is the case that used to assert
    // "ON ... shipped with the button on"; the default flipped, and with it the
    // direction the OTHER cases below have to spell out.
    renderSection();
    expect(
      screen
        .getByRole("switch", { name: "Show Mail in the mode switcher" })
        .getAttribute("aria-checked"),
    ).toBe("false");
  });

  it("renders ON when the stored document opts in", () => {
    renderSection({ mailModeEnabled: true });
    expect(
      screen
        .getByRole("switch", { name: "Show Mail in the mode switcher" })
        .getAttribute("aria-checked"),
    ).toBe("true");
  });

  it("emits only the flag when flipped", () => {
    // Opted-in document, so the click is the OFF direction. Rendered from
    // `mailModeEnabled: true` deliberately: with the default now OFF, a bare
    // `renderSection()` would make this click an enable and quietly test the
    // other edge.
    const onSave = renderSection({ mailModeEnabled: true });
    fireEvent.click(
      screen.getByRole("switch", { name: "Show Mail in the mode switcher" }),
    );
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave).toHaveBeenCalledWith({ mailModeEnabled: false });
  });

  it("says the data is untouched, because 'turn off Mail' reads like 'delete Mail'", () => {
    renderSection();
    const toggle = screen.getByRole("switch", {
      name: "Show Mail in the mode switcher",
    });
    const row = toggle.closest(".border-t");
    expect(row).toBeTruthy();
    const text = row!.textContent ?? "";
    expect(text).toContain("untouched");
    expect(text).toContain("hides the button");
  });
});

describe("GeneralSection — the Chat Mode toggle", () => {
  it("renders ON from the default document (Chat ships with the button visible)", () => {
    // `chatEnabled` is the backend's `default = "default_true"` and the mirror
    // image of the `mailModeEnabled: false` the case above pins: Chat needs no
    // credentials (Mail does), so a fresh install HAS the segment and this
    // switch reads checked. `makeSettings` carries the same default, so the
    // case reads a document a real user actually has on first launch.
    renderSection();
    expect(
      screen
        .getByRole("switch", { name: "Show Chat in the mode switcher" })
        .getAttribute("aria-checked"),
    ).toBe("true");
  });

  it("renders OFF when the stored document opts out", () => {
    // The OFF direction is the one a hand-edited `settings.json` can also
    // produce — the field has no `skip_serializing_if`, so turning Chat off
    // writes `"chatEnabled": false` and it stays off across launches.
    renderSection({ chatEnabled: false });
    expect(
      screen
        .getByRole("switch", { name: "Show Chat in the mode switcher" })
        .getAttribute("aria-checked"),
    ).toBe("false");
  });

  it("emits only the flag when flipped", () => {
    // The Mail row's shape, deliberately: one click, one patch, one field. The
    // default document is used here (Chat ships ON), so the click is the OFF
    // direction without needing an opt-in the way the Mail case does.
    const onSave = renderSection();
    fireEvent.click(
      screen.getByRole("switch", { name: "Show Chat in the mode switcher" }),
    );
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave).toHaveBeenCalledWith({ chatEnabled: false });
  });

  it("saves ONLY chatEnabled when flipped while Chat is the stored primary", () => {
    // The combination this switch makes reachable: `primaryMode: "chat"` with
    // Chat switched off. THE COMPONENT'S HALF is the patch — exactly one field,
    // and NO `primaryMode` rewrite. The store resolves the conflict instead, at
    // the use site: `modeForLaunch`/`modeAfterSettingsChange`
    // (`src/store/appMode.ts`) both hold that a DISABLED MODE BEATS a
    // `primaryMode` that names it, and `App`'s `modeAfterSettingsChange` effect
    // is what moves the person out of a mode whose segment just vanished, so
    // nobody is stranded in a mode the switcher no longer offers. Writing
    // `primaryMode` from here would fight that rule and silently discard a
    // choice the person made, so this case pins the ABSENCE of that write.
    const onSave = renderSection({ primaryMode: "chat" });
    fireEvent.click(
      screen.getByRole("switch", { name: "Show Chat in the mode switcher" }),
    );
    expect(onSave).toHaveBeenCalledTimes(1);
    for (const [patch] of onSave.mock.calls) {
      expect(Object.keys(patch)).toEqual(["chatEnabled"]);
    }
  });

  it("says the switch ships on and that the sessions are untouched", () => {
    // The copy is the interface, same reason the Mail row pins its own: "turn
    // off Chat" reads like "delete Chat", and the asymmetry against Mail (which
    // ships hidden) is a fact the reader cannot recover from the switch alone.
    renderSection();
    const toggle = screen.getByRole("switch", {
      name: "Show Chat in the mode switcher",
    });
    const row = toggle.closest(".border-t");
    expect(row).toBeTruthy();
    const text = row!.textContent ?? "";
    expect(text).toContain("On by default");
    expect(text).toContain("untouched");
    expect(text).toContain("hides the button");
  });
});

describe("GeneralSection — the Primary mode select", () => {
  it("shows the stored mode and offers exactly Spaces, Mail and Chat", () => {
    // `mailModeEnabled: true` because the row renders when EITHER optional mode
    // is enabled and the shipped default is Mail OFF, and the case below pins
    // that gate; spelling it here keeps the case about the OPTIONS.
    renderSection({ mailModeEnabled: true });
    const trigger = screen.getByRole("combobox", { name: "Primary mode" });
    expect(trigger.querySelector("[data-slot=select-value]")?.textContent).toBe(
      "Spaces",
    );
    fireEvent.click(trigger);
    expect(
      screen.getAllByRole("option").map((o) => o.textContent ?? ""),
    ).toEqual(["Spaces", "Mail", "Chat"]);
  });

  it("shows Mail when Mail is the stored primary", () => {
    renderSection({ mailModeEnabled: true, primaryMode: "mail" });
    expect(
      screen
        .getByRole("combobox", { name: "Primary mode" })
        .querySelector("[data-slot=select-value]")?.textContent,
    ).toBe("Mail");
  });

  it("shows Chat when Chat is the stored primary", () => {
    renderSection({ mailModeEnabled: true, primaryMode: "chat" });
    expect(
      screen
        .getByRole("combobox", { name: "Primary mode" })
        .querySelector("[data-slot=select-value]")?.textContent,
    ).toBe("Chat");
  });

  it("emits the chosen mode", () => {
    const onSave = renderSection({ mailModeEnabled: true });
    fireEvent.click(screen.getByRole("combobox", { name: "Primary mode" }));
    fireEvent.click(screen.getByRole("option", { name: "Mail" }));
    expect(onSave).toHaveBeenCalledWith({ primaryMode: "mail" });
  });

  it("emits chat when Chat is chosen", () => {
    const onSave = renderSection({ mailModeEnabled: true });
    fireEvent.click(screen.getByRole("combobox", { name: "Primary mode" }));
    fireEvent.click(screen.getByRole("option", { name: "Chat" }));
    expect(onSave).toHaveBeenCalledWith({ primaryMode: "chat" });
  });

  it("renders while Chat alone is enabled — one optional mode left is still a choice", () => {
    // The gate widened from `mailModeEnabled` to "either mode is on". With Mail
    // off and Chat on (Chat ships ON), there are two workspace modes to order,
    // so the row is live rather than dead.
    renderSection({ mailModeEnabled: false, chatEnabled: true });
    expect(screen.getByRole("combobox", { name: "Primary mode" })).toBeTruthy();
  });

  it("is ABSENT only when BOTH optional modes are off — one mode left is not a choice", () => {
    // And its absence must not silently reset anything: the stored value survives
    // because hiding the row never emits a patch.
    const onSave = renderSection({ mailModeEnabled: false, chatEnabled: false });
    expect(screen.queryByRole("combobox", { name: "Primary mode" })).toBeNull();
    expect(onSave).not.toHaveBeenCalled();
  });

  it("keeps a stored primaryMode while the row is hidden, so re-enabling restores the choice", () => {
    // The reachable round trip: pick Mail as primary, then hide both optional
    // modes. The section reads `primaryMode` straight from the document, so
    // re-enabling re-renders MAIL-first rather than silently resetting the person
    // to Spaces.
    const onSave = renderSection({
      mailModeEnabled: false,
      chatEnabled: false,
      primaryMode: "mail",
    });
    expect(screen.queryByRole("combobox", { name: "Primary mode" })).toBeNull();
    // Hiding the row emitted nothing, which is what preserves the value.
    expect(onSave).not.toHaveBeenCalled();
  });

  it("keeps a CHAT primary while the row is hidden, so re-enabling restores that choice", () => {
    // The same round trip the `primaryMode: "mail"` case above pins, on the
    // combination the new switch makes reachable: pick Chat as primary, then
    // turn BOTH optional modes off. The row disappears (neither mode is left to
    // order) and the section reads `primaryMode` straight from the document, so
    // re-enabling Chat re-renders CHAT-first instead of silently resetting the
    // person to Spaces. `App`'s launch effect separately keeps the RUNNING mode
    // coherent — `modeForLaunch("chat", false, false)` is Spaces — but the
    // stored preference is this component's business, and it is not touched.
    const onSave = renderSection({
      mailModeEnabled: false,
      chatEnabled: false,
      primaryMode: "chat",
    });
    expect(screen.queryByRole("combobox", { name: "Primary mode" })).toBeNull();
    // Hiding the row emitted nothing, which is what preserves the value.
    expect(onSave).not.toHaveBeenCalled();
  });

  it("renders a stored mode outside the three as Spaces, not an empty select", () => {
    // The no-clamping rule: the backend reads `primaryMode` VERBATIM, so a
    // hand-edited value reaches the UI. Anything outside the three known modes
    // behaves as Spaces (the direction `modeForLaunch` takes), and the control
    // must show what the app will DO rather than Radix's empty placeholder.
    renderSection({
      mailModeEnabled: true,
      primaryMode: "Spaces" as AppSettings["primaryMode"],
    });
    expect(
      screen
        .getByRole("combobox", { name: "Primary mode" })
        .querySelector("[data-slot=select-value]")?.textContent,
    ).toBe("Spaces");
  });

  it("does not rewrite a stored chat primary just by rendering the row", () => {
    // The regression the widened clamp pins: the old
    // `=== "mail" ? "mail" : "spaces"` clamp rendered a saved `"chat"` as SPACES,
    // so the first click on the row silently changed the person's setting.
    renderSection({ mailModeEnabled: true, primaryMode: "chat" });
    expect(
      screen
        .getByRole("combobox", { name: "Primary mode" })
        .querySelector("[data-slot=select-value]")?.textContent,
    ).toBe("Chat");
  });
});

describe("GeneralSection — the Mail rows' position", () => {
  const rowIndex = (label: string): number => {
    const rows = document.querySelectorAll(".border-t");
    return [...rows].findIndex((r) =>
      [...r.querySelectorAll("div")].some((d) => d.textContent === label),
    );
  };

  it("sits below the alert rows and above the enabled-tools list", () => {
    // Opted in, because the shipped default is now OFF and a row that is not
    // rendered returns -1 from `rowIndex`. Measured: dropping the opt-in reddens
    // this case, so the ordering assertions do not silently pass on a -1.
    renderSection({ mailModeEnabled: true });
    expect(rowIndex("Delay before alerting")).toBeGreaterThanOrEqual(0);
    // The Alert sound row sits with the alert rows it configures (ADR 0133), and
    // it must stay ABOVE the Mail rows, which the assertions below pin.
    expect(rowIndex("Alert sound")).toBeGreaterThan(rowIndex("Delay before alerting"));
    expect(rowIndex("Alert sound")).toBeLessThan(
      rowIndex("Show Mail in the mode switcher"),
    );
    expect(rowIndex("Delay before alerting")).toBeLessThan(
      rowIndex("Show Mail in the mode switcher"),
    );
    expect(rowIndex("Show Mail in the mode switcher")).toBeLessThan(
      rowIndex("Primary mode"),
    );
    expect(rowIndex("Primary mode")).toBeLessThan(rowIndex("Enabled tools"));
  });

  it("puts the Chat switch immediately beside Mail's — the two optional modes are a pair", () => {
    // Adjacency is the claim: two switches that gate the two optional workspace
    // modes read as one decision only when they sit next to each other, with the
    // Primary mode select (which orders them) directly below. The `+ 1` is what
    // makes this about adjacency rather than mere ordering — a Chat row filed
    // down by the enabled-tools list would satisfy a `<` assertion and still
    // break the pair.
    renderSection({ mailModeEnabled: true });
    const mail = rowIndex("Show Mail in the mode switcher");
    expect(mail).toBeGreaterThanOrEqual(0);
    expect(rowIndex("Show Chat in the mode switcher")).toBe(mail + 1);
    expect(rowIndex("Show Chat in the mode switcher")).toBeLessThan(
      rowIndex("Primary mode"),
    );
  });
});

describe("GeneralSection — the Alert sound select (ADR 0133)", () => {
  it("shows Message pop from the default document, and offers exactly the five labels in order", () => {
    // `"pop"` is both the `AppSettings` serde default and `makeSettings`'s value,
    // so an untouched document reads "Message pop" — the shipped behaviour is an
    // audible cue, and the order here is the order the person reads.
    renderSection();
    const trigger = screen.getByRole("combobox", { name: "Alert sound" });
    expect(
      trigger.querySelector("[data-slot=select-value]")?.textContent,
    ).toBe("Message pop");
    fireEvent.click(trigger);
    expect(
      screen.getAllByRole("option").map((o) => o.textContent ?? ""),
    ).toEqual(["System default", "None", "Message pop", "Chime", "Alert"]);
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
