import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import {
  leverEnrol,
  leverListSpaceLinks,
  leverLock,
  leverPair,
  leverReplaceCorpus,
  leverStatus,
  leverSyncNow,
  leverUnlock,
  getSettings,
  type AppSettings,
} from "@/lib/tauri";
import { useRemoteTarget } from "@/store/remoteTarget";
import { useSettings } from "@/store/settings";
import { makeSettings } from "@/test/fixtures/settings";
import SyncSection from "./SyncSection";

/**
 * Settings → Sync, the three things the panel is for:
 *
 *  1. the enable switch round-trips through `onSave` as a WHOLE-`lever` patch, so the
 *     two notification flags survive a toggle;
 *  2. every pairing refusal renders DISTINCTLY, `lever_ownerless` included — collapsing
 *     them was a review finding on the notifier, and a user whose device is unowned
 *     needs to be told rather than left staring at a silent failure;
 *  3. ⚠ **the password never persists** — not in the DOM past the call, not in the
 *     settings document, not in a console call, and not in `leverPair`'s arguments.
 *
 * The Rust half's claims (that the sealed key is the key the session store holds, that
 * no blob reaches disk) are in `src-tauri/src/commands/lever/tests/enrol.rs`; this file
 * is the renderer's half and proves nothing about the KDF.
 */

vi.mock("@/lib/tauri", async () => {
  const actual = await vi.importActual<typeof import("@/lib/tauri")>("@/lib/tauri");
  return {
    ...actual,
    // BOTH wrappers are mocked, and the reason is the same one
    // `WebSearchSection.test.tsx`'s factory gives: it spreads `importActual`, so an
    // un-mocked export resolves to the REAL wrapper, calls `invoke`, and REJECTS in
    // jsdom — which would print an unhandled rejection into every case in this file.
    leverPair: vi.fn(),
    leverReplaceCorpus: vi.fn(),
    leverEnrol: vi.fn(),
    leverListSpaceLinks: vi.fn(),
    leverStatus: vi.fn(),
    leverUnlock: vi.fn(),
    leverLock: vi.fn(),
    leverSyncNow: vi.fn(),
    getSettings: vi.fn(),
  };
});

const mockedPair = vi.mocked(leverPair);
const mockedReplace = vi.mocked(leverReplaceCorpus);
const mockedEnrol = vi.mocked(leverEnrol);
const mockedListLinks = vi.mocked(leverListSpaceLinks);
const mockedStatus = vi.mocked(leverStatus);
const mockedUnlock = vi.mocked(leverUnlock);
const mockedLock = vi.mocked(leverLock);
const mockedSync = vi.mocked(leverSyncNow);
const mockedGetSettings = vi.mocked(getSettings);

/** A settings document with `lever` present — the shape a paired install has. */
function settingsWith(lever: Partial<NonNullable<AppSettings["lever"]>> = {}) {
  return makeSettings({
    lever: {
      enabled: false,
      notifyQuestions: false,
      notifyFinished: false,
      controlEnabled: false,
      ...lever,
    },
  });
}

function renderSection(overrides: Parameters<typeof settingsWith>[0] = {}) {
  const onSave = vi.fn();
  render(<SyncSection settings={settingsWith(overrides)} onSave={onSave} />);
  return onSave;
}

/** A rejection shaped the way Rust's hand-written `impl From<…> for InvokeError` is. */
function refusal(kind: string, message: string) {
  return Object.assign(new Error(message), { kind });
}

afterEach(() => {
  cleanup();
  useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
  useSettings.setState({ settings: null, loaded: false });
  vi.clearAllMocks();
  mockedStatus.mockReset();
  mockedStatus.mockResolvedValue({
    paired: false,
    baseUrl: null,
    enrolled: null,
    unlocked: false,
  });
  mockedListLinks.mockReset();
  mockedListLinks.mockResolvedValue([]);
  mockedLock.mockReset();
  mockedGetSettings.mockReset();
  mockedGetSettings.mockResolvedValue(makeSettings());
  mockedLock.mockResolvedValue({
    locked: true,
    keyringRemoved: true,
    rememberDisabled: true,
    status: "vault locked; memory cleared and rememberVaultKey disabled",
  });
});

// ---------------------------------------------------------------------------
// 1. the enable switch
// ---------------------------------------------------------------------------

describe("SyncSection — the enable switch", () => {
  it("renders off on a fresh install and says so", () => {
    renderSection();

    expect(screen.getByTestId("sync-enable-card")).toBeTruthy();
    const toggle = screen.getByRole("switch", { name: "Sync this device" });
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    // The badge is the visible half of "opt-in": a fresh install must not look like it
    // is already sending anything. Scoped to the enable card because the new
    // remote-control card renders its own `Off` badge too.
    expect(within(screen.getByTestId("sync-enable-card")).getByText("Off")).toBeTruthy();
  });

  it("saves `{ lever: { …, enabled: true } }` and CARRIES the other two flags through", () => {
    const onSave = renderSection({
      enabled: false,
      notifyQuestions: true,
      notifyFinished: true,
    });

    fireEvent.click(screen.getByRole("switch", { name: "Sync this device" }));

    // ⚠ THE SPREAD IS THE CLAIM. `saveSettings` writes the WHOLE document, so a patch
    // that named only `enabled` would silently turn the two notification flags OFF on
    // every toggle — the bug the plan's "the only write path needed" sentence is
    // written against.
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave).toHaveBeenCalledWith({
      lever: {
        enabled: true,
        notifyQuestions: true,
        notifyFinished: true,
        controlEnabled: false,
      },
    });
  });

  it("turns it back off without touching the notification flags", () => {
    const onSave = renderSection({ enabled: true, notifyFinished: true });

    fireEvent.click(screen.getByRole("switch", { name: "Sync this device" }));

    expect(onSave).toHaveBeenCalledWith({
      lever: {
        enabled: false,
        notifyQuestions: false,
        notifyFinished: true,
        controlEnabled: false,
      },
    });
  });

  it("reads a MISSING `lever` sub-document as all-off rather than crashing", () => {
    // `AppSettings.lever` is OPTIONAL on the TS side (`lever?: LeverSettings`), and the
    // fixture does not carry it — so a fresh install's document really can have no
    // `lever` key. The section reads it as the shipped default rather than throwing.
    const onSave = vi.fn();
    render(<SyncSection settings={makeSettings()} onSave={onSave} />);

    const toggle = screen.getByRole("switch", { name: "Sync this device" });
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(toggle);
    expect(onSave).toHaveBeenCalledWith({
      lever: { enabled: true, notifyQuestions: false, notifyFinished: false, controlEnabled: false },
    });
  });

  it("renders NOTHING on a null document — the page owns the loading column", () => {
    const onSave = vi.fn();
    const { container } = render(
      <SyncSection settings={null} onSave={onSave} />,
    );
    expect(container.innerHTML).toBe("");
    expect(onSave).not.toHaveBeenCalled();
  });
});

// ---------------------------------------------------------------------------
// 1b. the local-only control switch
// ---------------------------------------------------------------------------

describe("SyncSection — the local-only control switch", () => {
  it("renders off on a fresh install and says so", () => {
    renderSection();

    expect(screen.getByTestId("sync-control-card")).toBeTruthy();
    const toggle = screen.getByRole("switch", { name: "Remote control (this device only)" });
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    expect(screen.getAllByText("Off").length).toBeGreaterThan(0);
  });

  it("saves `{ lever: { …, controlEnabled: true } }` and CARRIES the other flags through", () => {
    const onSave = renderSection({
      enabled: true,
      notifyQuestions: true,
      notifyFinished: true,
      controlEnabled: false,
    });

    fireEvent.click(screen.getByRole("switch", { name: "Remote control (this device only)" }));

    // ⚠ THE SPREAD IS THE CLAIM, same rule as the enable switch: a patch that named
    // only `controlEnabled` would silently turn the sync and notification flags OFF
    // on every toggle.
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave).toHaveBeenCalledWith({
      lever: {
        enabled: true,
        notifyQuestions: true,
        notifyFinished: true,
        controlEnabled: true,
      },
    });
  });

  it("reads a MISSING `lever` sub-document as all-off for the control switch too", () => {
    const onSave = vi.fn();
    render(<SyncSection settings={makeSettings()} onSave={onSave} />);

    const toggle = screen.getByRole("switch", { name: "Remote control (this device only)" });
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(toggle);
    expect(onSave).toHaveBeenCalledWith({
      lever: { enabled: false, notifyQuestions: false, notifyFinished: false, controlEnabled: true },
    });
  });
});

// ---------------------------------------------------------------------------
// 1c. the local-only OS-keyring preference
// ---------------------------------------------------------------------------

describe("SyncSection — the local-only vault-key remember switch", () => {
  it("defaults off, says it is local only, and does not change synced fields", () => {
    const onSave = renderSection({
      enabled: true,
      notifyQuestions: true,
      notifyFinished: true,
      controlEnabled: true,
      rememberVaultKey: undefined,
    });

    const card = screen.getByTestId("sync-remember-vault-key-card");
    expect(card.textContent).toContain("Local only");
    expect(card.textContent).toContain("Not synced");
    const toggle = screen.getByRole("switch", {
      name: "Remember vault key on this device (OS keyring)",
    });
    expect(toggle.getAttribute("aria-checked")).toBe("false");

    fireEvent.click(toggle);
    expect(onSave).toHaveBeenCalledWith({
      lever: {
        enabled: true,
        notifyQuestions: true,
        notifyFinished: true,
        controlEnabled: true,
        rememberVaultKey: true,
      },
    });
  });

  it("round-trips an enabled preference without altering the other flags", () => {
    const onSave = renderSection({ rememberVaultKey: true });
    const toggle = screen.getByRole("switch", {
      name: "Remember vault key on this device (OS keyring)",
    });
    expect(toggle.getAttribute("aria-checked")).toBe("true");

    fireEvent.click(toggle);
    expect(onSave).toHaveBeenCalledWith({
      lever: {
        enabled: false,
        notifyQuestions: false,
        notifyFinished: false,
        controlEnabled: false,
        rememberVaultKey: false,
      },
    });
  });
});

// ---------------------------------------------------------------------------
// 2. the pairing form
// ---------------------------------------------------------------------------

describe("SyncSection — the pairing form", () => {
  it("calls `leverPair` with the base URL and the code, verbatim", async () => {
    mockedPair.mockResolvedValue({
      paired: true,
      ownerHint: "usr_0123456789abcdef",
      deviceName: "laptop",
    });
    renderSection();

    fireEvent.change(screen.getByLabelText("Deployment URL"), {
      target: { value: "https://lever.example" },
    });
    // ⚠ A TRAILING SPACE AND NOT A TRIM: the value reaches Rust exactly as typed, and
    // Rust's shape check is what refuses it with `lever_bad_code` before the claim
    // limiter is spent. A wrapper that trimmed would turn a bad paste into a DIFFERENT
    // code rather than into a refusal.
    const code = "lever_pair_0123456789ABC ";
    fireEvent.change(screen.getByLabelText("Pairing code"), { target: { value: code } });
    fireEvent.click(screen.getByRole("button", { name: "Pair this device" }));

    await waitFor(() => {
      expect(mockedPair).toHaveBeenCalledWith("https://lever.example", code);
    });
    expect(screen.getByTestId("sync-paired").textContent).toContain(
      "usr_0123456789abcdef",
    );
  });

  it("clears the code on success — it is single-use and must not stay on screen", async () => {
    mockedPair.mockResolvedValue({ paired: true, ownerHint: "usr_1", deviceName: null });
    renderSection();

    const codeField = screen.getByLabelText("Pairing code") as HTMLInputElement;
    fireEvent.change(screen.getByLabelText("Deployment URL"), {
      target: { value: "https://lever.example" },
    });
    fireEvent.change(codeField, { target: { value: "lever_pair_abc" } });
    fireEvent.click(screen.getByRole("button", { name: "Pair this device" }));

    await waitFor(() => expect(mockedPair).toHaveBeenCalled());
    expect(codeField.value).toBe("");
  });

  it("disables the button until BOTH fields have something in them", () => {
    renderSection();
    const button = screen.getByRole("button", { name: "Pair this device" });
    expect((button as HTMLButtonElement).disabled).toBe(true);

    fireEvent.change(screen.getByLabelText("Deployment URL"), {
      target: { value: "https://lever.example" },
    });
    // A URL ALONE IS NOT A PAIRING: the code is what gets claimed, and the button's
    // guard is what stops a click that would spend one.
    expect(
      (screen.getByRole("button", { name: "Pair this device" }) as HTMLButtonElement).disabled,
    ).toBe(true);

    fireEvent.change(screen.getByLabelText("Pairing code"), {
      target: { value: "lever_pair_abc" },
    });
    expect((screen.getByRole("button", { name: "Pair this device" }) as HTMLButtonElement).disabled).toBe(
      false,
    );
  });

  /**
   * ⚠ THE CASE THE PLAN NAMES BY NAME: all seven pairing kinds render DISTINCTLY, and
   * `lever_ownerless` is among them. The assertion is on the `data-kind` attribute and
   * on the heading TEXT, because the heading is the advice — "ask its owner to claim
   * it" is a different instruction from "mint another code", and a test that only
   * checked "an error appeared" would pass with all seven collapsed into one string.
   */
  it.each([
    ["lever_bad_url", "That is not a URL."],
    ["lever_bad_code", "That is not shaped like a pairing code."],
    ["lever_pairing_consumed", "That code has already been claimed."],
    ["lever_pairing_gone", "That code is not valid any more."],
    ["lever_unreachable", "The deployment could not be reached."],
    [
      "lever_write_failed",
      "The credential could not be saved — that code is now spent, so mint a new one.",
    ],
    [
      "lever_ownerless",
      "This device has no owner on the deployment, so it cannot sync. Ask its owner to claim it.",
    ],
  ])(
    "renders `%s` as its own sentence, with Rust's message under it",
    async (kind, heading) => {
      mockedPair.mockRejectedValue(refusal(kind, `rust sentence for ${kind}`));
      renderSection();

      fireEvent.change(screen.getByLabelText("Deployment URL"), {
        target: { value: "https://lever.example" },
      });
      fireEvent.change(screen.getByLabelText("Pairing code"), {
        target: { value: "lever_pair_abc" },
      });
      fireEvent.click(screen.getByRole("button", { name: "Pair this device" }));

      const line = await screen.findByTestId("sync-pairing-error");
      expect(line.getAttribute("data-kind")).toBe(kind);
      expect(line.textContent).toContain(heading);
      expect(line.textContent).toContain(`rust sentence for ${kind}`);
      // ⚠ `role="alert"` IS THE ANNOUNCEMENT HALF: a sighted user sees red text, and
      // without the live region a screen-reader user sees nothing at all.
      expect(line.getAttribute("role")).toBe("alert");
    },
  );

  it("renders SEVEN DISTINCT headings — the collapse this test exists to prevent", async () => {
    const kinds = [
      "lever_bad_url",
      "lever_bad_code",
      "lever_pairing_consumed",
      "lever_pairing_gone",
      "lever_unreachable",
      "lever_write_failed",
      "lever_ownerless",
    ];
    const headings = new Set<string>();
    for (const kind of kinds) {
      mockedPair.mockRejectedValue(refusal(kind, "m"));
      cleanup();
      renderSection();
      fireEvent.change(screen.getByLabelText("Deployment URL"), {
        target: { value: "https://lever.example" },
      });
      fireEvent.change(screen.getByLabelText("Pairing code"), {
        target: { value: "lever_pair_abc" },
      });
      fireEvent.click(screen.getByRole("button", { name: "Pair this device" }));
      const line = await screen.findByTestId("sync-pairing-error");
      // The heading is the FIRST child paragraph; the message is the second.
      headings.add(line.firstElementChild?.textContent ?? "");
    }
    expect(headings.size).toBe(kinds.length);
  });

  it("still shows Rust's sentence for a kind this file does not know", async () => {
    // ⚠ A BACKEND THAT GREW A KIND MUST NOT RENDER AN EMPTY LINE. The set is a runtime
    // check, so an unknown kind falls through to the message rather than to nothing.
    mockedPair.mockRejectedValue(refusal("lever_something_new", "a sentence from Rust"));
    renderSection();

    fireEvent.change(screen.getByLabelText("Deployment URL"), {
      target: { value: "https://lever.example" },
    });
    fireEvent.change(screen.getByLabelText("Pairing code"), {
      target: { value: "lever_pair_abc" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Pair this device" }));

    const line = await screen.findByTestId("sync-pairing-error");
    expect(line.getAttribute("data-kind")).toBeNull();
    expect(line.textContent).toContain("a sentence from Rust");
  });

  it("replaces a previous refusal rather than stacking a second one", async () => {
    mockedPair.mockRejectedValueOnce(refusal("lever_bad_code", "first"));
    renderSection();

    fireEvent.change(screen.getByLabelText("Deployment URL"), {
      target: { value: "https://lever.example" },
    });
    fireEvent.change(screen.getByLabelText("Pairing code"), {
      target: { value: "lever_pair_abc" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Pair this device" }));
    await screen.findByTestId("sync-pairing-error");
    expect(screen.getAllByTestId("sync-pairing-error")).toHaveLength(1);

    mockedPair.mockRejectedValueOnce(refusal("lever_pairing_gone", "second"));
    fireEvent.click(screen.getByRole("button", { name: "Pair this device" }));
    await waitFor(() =>
      expect(screen.getByTestId("sync-pairing-error").getAttribute("data-kind")).toBe(
        "lever_pairing_gone",
      ),
    );
    expect(screen.getAllByTestId("sync-pairing-error")).toHaveLength(1);
  });
});

// ---------------------------------------------------------------------------
// 3. the enrolment form — and the password's lifetime
// ---------------------------------------------------------------------------

describe("SyncSection — the enrolment form", () => {
  it("calls `leverEnrol` with the typed password and reports the outcome", async () => {
    mockedEnrol.mockResolvedValue({
      enrolled: true,
      ownerHint: "usr_0123456789abcdef",
      keyHeldInSession: true,
    });
    renderSection();

    const field = screen.getByTestId("sync-enrol-password") as HTMLInputElement;
    // THE FIELD IS A PASSWORD FIELD, NOT A TEXT ONE — the browser's half of the
    // never-persist rule (it keeps the value out of shoulder-surfing and autofill).
    expect(field.type).toBe("password");
    fireEvent.change(field, { target: { value: "correct horse battery staple" } });
    fireEvent.click(screen.getByRole("button", { name: "Enrol password" }));

    await waitFor(() => expect(mockedEnrol).toHaveBeenCalledTimes(1));
    expect(mockedEnrol).toHaveBeenCalledWith("correct horse battery staple");
    expect(screen.getByTestId("sync-enrolled").textContent).toContain(
      "held for this session",
    );
  });

  it("renders `lever_already_enrolled` as its own sentence, not the generic one", async () => {
    // ⚠ THE REFUSAL IS THE FIX FOR A DATA-LOSS DEFECT: replacing an existing wrap would
    // mint a new vault key and orphan everything sealed under the old one. The panel must
    // say WHY rather than leaving the user to guess that the button is broken.
    mockedEnrol.mockRejectedValue({
      kind: "lever_already_enrolled",
      message: "lever_enrol: this account already has an encryption password",
    });
    renderSection();

    fireEvent.change(screen.getByTestId("sync-enrol-password"), {
      target: { value: "a different password" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Enrol password" }));

    const alert = await screen.findByTestId("sync-enrol-error");
    expect(alert.getAttribute("data-kind")).toBe("lever_already_enrolled");
    expect(alert.textContent).toContain(
      "already has an encryption password",
    );
    // And it says what the user still HAS — the corpus — not only that it failed.
    expect(alert.textContent).toContain("losing access");
    expect(screen.queryByTestId("sync-enrolled")).toBeNull();
  });

  /**
   * ⚠ **THE CASE THE PLAN'S ACCEPTANCE CRITERION NAMES: no password is written to disk,
   * logged, or held in component state past the call.**
   *
   * Four claims, in one test, because they are one promise and a test that checked only
   * one of them would let the other three drift:
   *
   *   1. the field is EMPTY after the call — the value did not survive into a re-render;
   *   2. the password is not in the settings document `onSave` was handed;
   *   3. it is not in any `console.*` call the render made;
   *   4. it is not in `leverPair`'s arguments — the two commands are independent.
   */
  it("holds the password for exactly one call and nowhere else", async () => {
    const consoleSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const logSpy = vi.spyOn(console, "log").mockImplementation(() => {});
    mockedEnrol.mockResolvedValue({
      enrolled: true,
      ownerHint: "usr_1",
      keyHeldInSession: true,
    });
    const onSave = vi.fn();
    const PASSWORD = "correct horse battery staple";
    render(<SyncSection settings={settingsWith()} onSave={onSave} />);

    const field = screen.getByTestId("sync-enrol-password") as HTMLInputElement;
    fireEvent.change(field, { target: { value: PASSWORD } });
    fireEvent.click(screen.getByRole("button", { name: "Enrol password" }));
    await waitFor(() => expect(mockedEnrol).toHaveBeenCalled());

    // (1) THE FIELD IS EMPTY. A `useState` would still hold it; the ref-and-clear shape
    // empties it in the same synchronous block as the call.
    expect(field.value).toBe("");
    expect(field.defaultValue).toBe("");

    // (2) NOT IN THE SETTINGS DOCUMENT. Nothing in this section writes the document at
    // all — the enrolment is not a preference — so `onSave` was never called.
    expect(onSave).not.toHaveBeenCalled();
    const saved = JSON.stringify(onSave.mock.calls);
    expect(saved).not.toContain(PASSWORD);

    // (3) NOT LOGGED.
    const logged = JSON.stringify([
      ...consoleSpy.mock.calls,
      ...logSpy.mock.calls,
    ]);
    expect(logged).not.toContain(PASSWORD);

    // (4) NOT IN THE PAIRING COMMAND'S ARGUMENTS.
    expect(mockedPair).not.toHaveBeenCalled();

    // (5) ⚠ AND THE ENROLLED OUTCOME CARRIES NO KEY. `new_vault_key()` runs once per
    // install and its output is never re-derived, so a payload field for it would put 32
    // raw key bytes on the IPC wire; Rust holds it in the process's memory instead
    // (ADR 0149). The renderer must not ask for it, and this pins that it did not get
    // one: the four keys are the whole payload.
    //
    // ⚠ `await` THE RESULT FIRST. `mock.results[0].value` is the mock's RETURN, which for
    // an `async` function is a PROMISE — measured: reading `.value` without awaiting gives
    // a Promise whose own keys are `[]`, and the assertion below would have compared an
    // empty list against four names.
    const payload = await mockedEnrol.mock.results[0]!.value;
    expect(Object.keys(payload).sort()).toEqual([
      "enrolled",
      "keyHeldInSession",
      "ownerHint",
    ]);
    consoleSpy.mockRestore();
    logSpy.mockRestore();
  });

  it("does NOT re-send the password on a second enrol — the field was emptied", async () => {
    mockedEnrol.mockResolvedValue({
      enrolled: true,
      ownerHint: "usr_1",
      keyHeldInSession: true,
    });
    renderSection();

    const field = screen.getByTestId("sync-enrol-password") as HTMLInputElement;
    fireEvent.change(field, { target: { value: "first password" } });
    fireEvent.click(screen.getByRole("button", { name: "Enrol password" }));
    await waitFor(() => expect(mockedEnrol).toHaveBeenCalledTimes(1));

    // ⚠ THE SECOND CLICK SENDS THE EMPTY STRING, NOT THE FIRST PASSWORD. That is the
    // proof the ref was cleared rather than merely blanked on screen: a controlled
    // `useState` would still hold "first password" and re-send it.
    fireEvent.click(screen.getByRole("button", { name: "Enrol password" }));
    await waitFor(() => expect(mockedEnrol).toHaveBeenCalledTimes(2));
    expect(mockedEnrol.mock.calls[1]).toEqual([""]);
  });

  it("renders each of the eleven enrolment refusals as its own sentence", async () => {
    const cases: Array<[string, string]> = [
      ["lever_bad_password", "That password is too short — at least 8 characters."],
      ["lever_not_paired", "This device is not paired with a lever deployment, so pair it first."],
      ["lever_ownerless", "This device has no owner on the deployment, so it cannot enrol. Re-pair it."],
      ["lever_enrol_crypto", "The vault key could not be derived or sealed."],
      ["lever_enrol_seal", "The stored vault row is not one this build can read."],
      [
        "lever_enrol_unauthenticated",
        "Lever rejected this device's credential, so it must pair again.",
      ],
      ["lever_enrol_forbidden", "This device has no user on the deployment, so it cannot enrol."],
      [
        "lever_already_enrolled",
        "This account already has an encryption password, so this build cannot replace it without losing access to what is already sealed under it.",
      ],
      [
        "lever_enrol_write_unknown",
        "The upload's outcome is unknown — the server may have stored your encryption password. Retrying finishes the enrolment.",
      ],
      ["lever_vault_locked", "This vault operation was superseded by a lock or another vault operation. Unlock with the encryption password before trying again."],
      ["lever_unreachable", "The deployment could not be reached."],
    ];
    for (const [kind, heading] of cases) {
      // ⚠ `cleanup()` RUNS FIRST, and the order is the fix for a measured failure:
      // rendering into a tree the previous iteration left behind makes
      // `findByTestId("sync-enrol-error")` match TWO nodes and throw.
      cleanup();
      mockedEnrol.mockRejectedValueOnce(refusal(kind, `rust sentence for ${kind}`));
      renderSection();
      fireEvent.change(screen.getByTestId("sync-enrol-password"), {
        target: { value: "a password" },
      });
      fireEvent.click(screen.getByRole("button", { name: "Enrol password" }));

      const line = await screen.findByTestId("sync-enrol-error");
      expect(line.getAttribute("data-kind")).toBe(kind);
      expect(line.textContent).toContain(heading);
      expect(line.textContent).toContain(`rust sentence for ${kind}`);
      expect(line.getAttribute("role")).toBe("alert");
    }
  });

  it("⚠ NO ENROLMENT HEADING NAMES THE PASSWORD'S VALUE — only its length", async () => {
    // ⚠ `lever_bad_password` says the password is too SHORT, which is a fact about its
    // LENGTH and not about its value. A heading that echoed the password would be the
    // one leak this feature cannot afford, so the case is pinned with a password whose
    // first characters would show up in any heading that read it.
    const PASSWORD = "zz-secret-not-a-real-password";
    mockedEnrol.mockRejectedValueOnce(
      refusal("lever_bad_password", "the password is too short to derive a vault key"),
    );
    renderSection();
    fireEvent.change(screen.getByTestId("sync-enrol-password"), {
      target: { value: PASSWORD },
    });
    fireEvent.click(screen.getByRole("button", { name: "Enrol password" }));

    const line = await screen.findByTestId("sync-enrol-error");
    expect(line.textContent).not.toContain("zz-secret");
    expect(line.textContent).not.toContain(PASSWORD);
    expect(line.textContent).toContain("too short");
  });

  it("renders NOTHING on a null document, enrolment form included", () => {
    const { container } = render(<SyncSection settings={null} onSave={vi.fn()} />);
    expect(container.innerHTML).toBe("");
    expect(mockedEnrol).not.toHaveBeenCalled();
  });
});

// ---------------------------------------------------------------------------
// 5. persisted status and vault unlock
// ---------------------------------------------------------------------------

describe("SyncSection — persisted status and vault unlock", () => {
  it("shows the persisted paired deployment even before enrolment", async () => {
    mockedStatus.mockResolvedValue({
      paired: true,
      baseUrl: "https://lever.example",
      enrolled: false,
      unlocked: false,
    });
    render(<SyncSection settings={settingsWith()} onSave={vi.fn()} />);

    expect((await screen.findByTestId("sync-persisted-pairing")).textContent).toContain(
      "Paired with https://lever.example",
    );
    expect(screen.getByTestId("sync-enrolment-card")).toBeTruthy();
    // The Vault card renders for every paired device (Greptile finding #3) so the
    // local Lock is always reachable — but the password unlock input is gated on
    // enrolled === true, so an unenrolled device sees Lock + enrolment advice only.
    expect(await screen.findByTestId("sync-unlock-card")).toBeTruthy();
    expect(screen.queryByTestId("sync-unlock-password")).toBeNull();
    expect(
      screen.getByRole("button", { name: "Lock & forget vault key" }),
    ).toBeTruthy();
  });

  it("shows Lock & forget for a paired device even when enrolled is null (offline)", async () => {
    mockedStatus.mockResolvedValue({
      paired: true,
      baseUrl: "https://lever.example",
      enrolled: null,
      unlocked: false,
    });
    render(<SyncSection settings={settingsWith()} onSave={vi.fn()} />);

    // The Vault card must render for EVERY paired device, independent of server
    // enrolment. enrolled === null means Lever is unreachable — the local Lock
    // must still be available so the user can clear the process key.
    expect(await screen.findByTestId("sync-unlock-card")).toBeTruthy();
    const lockButton = await screen.findByRole("button", { name: "Lock & forget vault key" });
    expect(lockButton).toBeTruthy();
    expect((lockButton as HTMLButtonElement).disabled).toBe(false);
    // Password unlock is gated on enrolled === true; offline we cannot know.
    expect(screen.queryByTestId("sync-unlock-password")).toBeNull();
  });

  it("restores paired, enrolled and locked state on mount", async () => {
    mockedStatus.mockResolvedValue({
      paired: true,
      baseUrl: "https://lever.example",
      enrolled: true,
      unlocked: false,
    });
    const onSave = vi.fn();
    render(<SyncSection settings={settingsWith()} onSave={onSave} />);

    expect(await screen.findByTestId("sync-unlock-card")).toBeTruthy();
    expect(screen.getByText("Locked")).toBeTruthy();
    expect(screen.getByTestId("sync-persisted-pairing").textContent).toContain(
      "Paired with https://lever.example",
    );
  });

  it("unlocks with the typed password and clears it before the call resolves", async () => {
    let resolveUnlock!: (value: { unlocked: boolean }) => void;
    mockedStatus
      .mockResolvedValueOnce({
        paired: true,
        baseUrl: "https://lever.example",
        enrolled: true,
        unlocked: false,
      })
      .mockResolvedValueOnce({
        paired: true,
        baseUrl: "https://lever.example",
        enrolled: true,
        unlocked: true,
      });
    mockedUnlock.mockImplementation(
      () => new Promise<{ unlocked: boolean }>((resolve) => { resolveUnlock = resolve; }),
    );
    const onSave = vi.fn();
    render(<SyncSection settings={settingsWith()} onSave={onSave} />);

    const field = (await screen.findByTestId("sync-unlock-password")) as HTMLInputElement;
    fireEvent.change(field, { target: { value: "correct horse battery staple" } });
    fireEvent.click(screen.getByRole("button", { name: "Unlock vault" }));

    await waitFor(() => expect(mockedUnlock).toHaveBeenCalledWith("correct horse battery staple"));
    expect(field.value).toBe("");
    resolveUnlock({ unlocked: true });
    expect((await screen.findAllByText("Unlocked"))).toHaveLength(2);
    expect(screen.getAllByText("Unlocked")).toHaveLength(2);
  });

  it.each([
    ["lever_wrong_password", "That password does not open this vault."],
    ["lever_bad_password", "Enter a password of at least 8 characters."],
    ["lever_not_enrolled", "This account has not enrolled an encryption password — enrol one above."],
    ["lever_unreachable", "The deployment could not be reached."],
    ["lever_vault_locked", "This vault operation was superseded by a lock or another vault operation. Unlock with the encryption password again."],
  ])("renders %s distinctly and does not retain the password", async (kind, heading) => {
    mockedStatus.mockResolvedValue({
      paired: true,
      baseUrl: "https://lever.example",
      enrolled: true,
      unlocked: false,
    });
    mockedUnlock.mockRejectedValue(refusal(kind, `rust sentence for ${kind}`));
    const onSave = vi.fn();
    render(<SyncSection settings={settingsWith()} onSave={onSave} />);

    const field = (await screen.findByTestId("sync-unlock-password")) as HTMLInputElement;
    fireEvent.change(field, { target: { value: "wrong password" } });
    fireEvent.click(screen.getByRole("button", { name: "Unlock vault" }));

    const alert = await screen.findByTestId("sync-unlock-error");
    expect(alert.getAttribute("data-kind")).toBe(kind);
    expect(alert.textContent).toContain(heading);
    expect(field.value).toBe("");
  });

  it("locks through leverLock without saving a stale document and refreshes settings", async () => {
    mockedStatus
      .mockResolvedValueOnce({
        paired: true,
        baseUrl: "https://lever.example",
        enrolled: true,
        unlocked: true,
      })
      .mockResolvedValue({
        paired: true,
        baseUrl: "https://lever.example",
        enrolled: true,
        unlocked: false,
      });
    const refreshed = settingsWith({ rememberVaultKey: false });
    mockedGetSettings.mockResolvedValue(refreshed);
    const onSave = renderSection({ rememberVaultKey: true });

    fireEvent.click(
      await screen.findByRole("button", { name: "Lock & forget vault key" }),
    );

    await waitFor(() => expect(mockedLock).toHaveBeenCalledTimes(1));
    expect(mockedLock).toHaveBeenCalledWith();
    expect(mockedStatus).toHaveBeenCalledTimes(2);
    expect(mockedGetSettings).toHaveBeenCalledTimes(1);
    expect(onSave).not.toHaveBeenCalled();
    await waitFor(() => {
      expect(useSettings.getState().settings).toEqual(refreshed);
    });
    const outcome = await screen.findByTestId("sync-lock-outcome");
    expect(outcome.getAttribute("role")).toBe("status");
    expect(outcome.textContent).toContain("removed from this process and the OS keyring");
  });

  it("reports partial keyring removal honestly instead of claiming full removal", async () => {
    mockedStatus.mockResolvedValue({
      paired: true,
      baseUrl: "https://lever.example",
      enrolled: true,
      unlocked: true,
    });
    mockedLock.mockResolvedValue({
      locked: true,
      keyringRemoved: false,
      rememberDisabled: true,
      status:
        "vault locked in memory and rememberVaultKey disabled; the OS keyring entry may remain",
    });
    const onSave = renderSection({ rememberVaultKey: true });

    fireEvent.click(
      await screen.findByRole("button", { name: "Lock & forget vault key" }),
    );

    const outcome = await screen.findByTestId("sync-lock-outcome");
    expect(outcome.getAttribute("role")).toBe("alert");
    expect(outcome.textContent).toContain("OS keyring entry may remain");
    expect(outcome.textContent).toContain("OS keyring: removal not confirmed");
    expect(outcome.textContent).toContain("Memory: key cleared");
    expect(outcome.textContent).not.toContain(
      "removed from this process and the OS keyring",
    );
    expect(mockedGetSettings).toHaveBeenCalledTimes(1);
    expect(onSave).not.toHaveBeenCalled();
  });

  it("shows the backend status when disabling the preference failed", async () => {
    mockedStatus.mockResolvedValue({
      paired: true,
      baseUrl: "https://lever.example",
      enrolled: true,
      unlocked: true,
    });
    mockedLock.mockResolvedValue({
      locked: true,
      keyringRemoved: true,
      rememberDisabled: false,
      status:
        "vault locked in memory and the OS keyring entry removed; rememberVaultKey could not be disabled",
    });
    const onSave = renderSection({ rememberVaultKey: true });

    fireEvent.click(
      await screen.findByRole("button", { name: "Lock & forget vault key" }),
    );

    const outcome = await screen.findByTestId("sync-lock-outcome");
    expect(outcome.getAttribute("role")).toBe("alert");
    expect(outcome.textContent).toContain("rememberVaultKey could not be disabled");
    expect(outcome.textContent).toContain("Remember vault key: may still be enabled");
    expect(onSave).not.toHaveBeenCalled();
  });

});

// ---------------------------------------------------------------------------
// the seam the panel sits on
// ---------------------------------------------------------------------------

describe("SyncSection — the shape the page wires it into", () => {
  it("renders all three cards, in order: enable, pairing, enrolment", () => {
    const { container } = render(
      <SyncSection settings={settingsWith()} onSave={vi.fn()} />,
    );
    // ⚠ THE ORDER IS READ OFF THE DOM AND NOT off a map of `queryByTestId`, because a map
    // of lookups cannot express order at all — it would pass with the three cards in any
    // arrangement. Measured: the first version of this case was that map.
    const ids = [...container.querySelectorAll("[data-testid]")]
      .map((el) => el.getAttribute("data-testid"))
      .filter((id) =>
        id === "sync-enable-card" ||
        id === "sync-pairing-card" ||
        id === "sync-enrolment-card",
      );
    expect(ids).toEqual(["sync-enable-card", "sync-pairing-card", "sync-enrolment-card"]);
  });

  it("keeps Pairing, Enrolment, and Unlock inline — no dialog in those flows", async () => {
    // A fresh install shows Pairing and Enrolment. Once paired and enrolled, the
    // enrolment form is intentionally hidden and Unlock appears instead.
    renderSection();
    expect(screen.getByTestId("sync-enrolment-card")).toBeTruthy();
    expect(
      screen.getAllByRole("button", { name: /pair this device|enrol password/i }),
    ).toHaveLength(2);
    expect(document.querySelector('[role="dialog"]')).toBeNull();

    cleanup();
    mockedStatus.mockResolvedValue({
      paired: true,
      baseUrl: "https://lever.example",
      enrolled: true,
      unlocked: false,
    });
    renderSection();
    await screen.findByTestId("sync-unlock-card");
    expect(screen.queryByTestId("sync-enrolment-card")).toBeNull();
    const buttons = screen.getAllByRole("button", {
      name: /pair this device|unlock vault/i,
    });
    expect(buttons).toHaveLength(2);
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    for (const button of buttons) {
      expect(button.closest("[role='dialog']")).toBeNull();
      expect(document.body.contains(button)).toBe(true);
    }
  });

  it("uses the settings primitives, so the row seams match every other section", () => {
    const { container } = render(
      <SyncSection settings={settingsWith()} onSave={vi.fn()} />,
    );
    // `SettingsDataRow` draws its own top border; three rows means three of them and no
    // hand-written `border-t` beside it.
    const rows = container.querySelectorAll('[class*="border-t"]');
    expect(rows.length).toBeGreaterThanOrEqual(3);
  });
});

// ---------------------------------------------------------------------------
// 4. the trigger (Task 5) — `leverSyncNow`, and the refusal it renders
// ---------------------------------------------------------------------------

describe("the trigger card", () => {
  it("calls `leverSyncNow` with the mode, and reports the counts it answered", async () => {
    mockedSync.mockResolvedValue({
      mode: "cycle",
      pushed: 12,
      cursor: 77,
      pages: 1,
      applied: 3,
    });
    renderSection();
    fireEvent.click(screen.getByRole("button", { name: /run a cycle/i }));
    await waitFor(() => expect(mockedSync).toHaveBeenCalled());
    expect(mockedSync).toHaveBeenCalledWith("cycle");
    expect(screen.getByTestId("sync-now-done").textContent).toContain("12 pushed");
    expect(screen.getByTestId("sync-now-done").textContent).toContain("3 applied");
  });

  it("the seed button asks for `seed`, which is the mode that does NOT move the cursor", async () => {
    mockedSync.mockResolvedValue({
      mode: "seed",
      pushed: 40,
      cursor: 0,
      pages: 0,
      applied: 0,
    });
    renderSection();
    fireEvent.click(screen.getByRole("button", { name: /seed this device/i }));
    await waitFor(() => expect(mockedSync).toHaveBeenCalledWith("seed"));
    expect(screen.getByTestId("sync-now-done").textContent).toContain("40 record(s) pushed");
  });

  // ⚠ **THE REFUSAL IS RENDERED DISTINCTLY, and this is the case the residue report exists
  // for.** `lever_not_enrolled` arrives as a REJECTION carrying `{kind, message}`, and the
  // panel's job is to turn it into "enrol one above" rather than into Rust's generic
  // sentence — because the alternative is a device pushing a corpus nobody can recover,
  // with no warning on screen.
  it("renders `lever_not_enrolled` as its own sentence, pointing at the enrolment form", async () => {
    mockedSync.mockRejectedValue(
      refusal("lever_not_enrolled", "this install has not enrolled an encryption password"),
    );
    renderSection();
    fireEvent.click(screen.getByRole("button", { name: /seed this device/i }));
    const alert = await waitFor(() => screen.getByTestId("sync-now-error"));
    expect(alert.getAttribute("data-kind")).toBe("lever_not_enrolled");
    expect(alert.textContent).toMatch(/enrol one above/i);
  });

  it("points a locked, already-enrolled device at unlock instead of re-enrolment", async () => {
    mockedStatus.mockResolvedValue({
      paired: true,
      baseUrl: "https://lever.example",
      enrolled: true,
      unlocked: false,
    });
    mockedSync.mockRejectedValue(
      refusal("lever_not_enrolled", "this process is locked"),
    );
    renderSection();
    await screen.findByTestId("sync-unlock-card");

    fireEvent.click(screen.getByRole("button", { name: /seed this device/i }));
    const alert = await screen.findByTestId("sync-unlock-error");
    expect(alert.getAttribute("data-kind")).toBe("lever_not_enrolled");
    expect(alert.textContent).toMatch(/locked|unlock/i);
    expect(screen.queryByTestId("sync-now-error")).toBeNull();
  });

  it("an UNKNOWN kind still gets Rust's sentence — a refusal is never silent", async () => {
    mockedSync.mockRejectedValue(refusal("lever_something_new", "a sentence from a future build"));
    renderSection();
    fireEvent.click(screen.getByRole("button", { name: /run a cycle/i }));
    const alert = await waitFor(() => screen.getByTestId("sync-now-error"));
    expect(alert.getAttribute("data-kind")).toBeNull();
    expect(alert.textContent).toContain("a sentence from a future build");
  });

  // ⚠ **NO PASSWORD AND NO KEY IS ASKED FOR BY THE TRIGGER, and the claim is an ABSENCE:**
  // the card holds no input at all, so there is no field a secret could be typed into and
  // no state one could be held in. The enrolment form's own uncontrolled-field rule is
  // pinned above; this is the other half of the same rule.
  it("asks for no credential of any kind", () => {
    renderSection();
    const card = screen.getByTestId("sync-now-card");
    expect(card.querySelector("input")).toBeNull();
    expect(card.querySelector("textarea")).toBeNull();
    expect(card.querySelector('[type="password"]')).toBeNull();
  });

  it("offers a Pull now button that asks for `pull`, distinct from Cycle", async () => {
    mockedSync.mockResolvedValue({
      mode: "pull",
      pushed: 0,
      cursor: 9,
      pages: 2,
      applied: 5,
    });
    renderSection();

    const pullButton = screen.getByRole("button", { name: /pull now/i });
    fireEvent.click(pullButton);
    await waitFor(() => expect(mockedSync).toHaveBeenCalledWith("pull"));
    // ⚠ THE RESULT TEXT DISTINGUISHES PULL FROM CYCLE: "0 pushed; N applied over M
    // page(s)." — and it never claims a full restore.
    const done = await screen.findByTestId("sync-now-done");
    expect(done.textContent).toContain("0 pushed");
    expect(done.textContent).toContain("5 applied");
    expect(done.textContent).toContain("2 page(s)");
    expect(done.textContent).not.toMatch(/restored everything/i);
  });

  it("describes Pull as incremental, not a full restore, in the card caption", () => {
    renderSection();
    const card = screen.getByTestId("sync-now-card");
    const caption = card.textContent ?? "";
    // ⚠ THE CAPTION MUST SAY WHAT PULL IS AND IS NOT: incremental, may retain
    // local-only rows/conflicts, does not overwrite every local edit.
    expect(caption).toMatch(/incremental/i);
    expect(caption).toMatch(/local-only|local only/i);
    // The caption explicitly says "It is not a full restore", so only assert
    // that it never promises a restore (e.g. "restores everything").
    expect(caption).not.toMatch(/restores? everything|restore all/i);
  });

  it("does not display unsupported deleted/parked/conflict counts for Pull", async () => {
    mockedSync.mockResolvedValue({
      mode: "pull",
      pushed: 0,
      cursor: 9,
      pages: 1,
      applied: 3,
    });
    renderSection();
    fireEvent.click(screen.getByRole("button", { name: /pull now/i }));
    await waitFor(() => expect(mockedSync).toHaveBeenCalledWith("pull"));
    const done = await screen.findByTestId("sync-now-done");
    // ⚠ THE PUBLIC OUTCOME HAS FIVE KEYS; the panel must not invent counts the
    // outcome does not carry.
    expect(done.textContent).not.toMatch(/deleted|parked|conflict|skipped|refused/i);
  });

  it("keeps Seed, Cycle, Pull, and Replace actions distinct", () => {
    renderSection();
    expect(screen.getByRole("button", { name: /seed this device/i })).toBeTruthy();
    expect(screen.getByRole("button", { name: /run a cycle/i })).toBeTruthy();
    expect(screen.getByRole("button", { name: /pull now/i })).toBeTruthy();
    expect(screen.getByRole("button", { name: /replace local corpus/i })).toBeTruthy();
  });
});

describe("the Replace confirmation", () => {
  it("opens the dialog without invoking IPC", () => {
    renderSection();
    fireEvent.click(screen.getByRole("button", { name: /replace local corpus/i }));
    expect(screen.getByRole("dialog")).toBeTruthy();
    expect(mockedReplace).not.toHaveBeenCalled();
    expect(mockedSync).not.toHaveBeenCalled();
  });

  it("confirms through leverReplaceCorpus once and shows Replace-specific result text", async () => {
    mockedReplace.mockResolvedValue({
      applied: 7,
      deleted: 2,
      skipped: 1,
      cursor: 42,
      pages: 3,
    });
    renderSection();
    fireEvent.click(screen.getByRole("button", { name: /replace local corpus/i }));
    fireEvent.click(screen.getByRole("button", { name: "Replace corpus" }));
    await waitFor(() => expect(mockedReplace).toHaveBeenCalledTimes(1));
    expect(mockedSync).not.toHaveBeenCalled();
    const done = await screen.findByTestId("sync-replace-done");
    expect(done.textContent).toContain("Replaced");
    expect(done.textContent).toContain("7 applied");
    expect(done.textContent).toContain("2 deleted");
    expect(done.textContent).not.toMatch(/restored everything/i);
  });
});

describe("SyncSection — Remote-mode policy", () => {
  it("renders the Remote-mode notice without calling leverStatus or leverListSpaceLinks, and restores normal cards on Local", async () => {
    useRemoteTarget.setState((state) => ({
      ...state,
      activeTarget: { kind: "remote", deviceId: "dev-remote", name: "Workstation" },
    }));
    const onSave = vi.fn();
    const { rerender } = render(<SyncSection settings={settingsWith()} onSave={onSave} />);

    const notice = screen.getByTestId("sync-remote-notice");
    expect(notice.textContent).toContain("Workstation");
    expect(notice.textContent).toContain("This PC");
    expect(mockedStatus).not.toHaveBeenCalled();
    expect(mockedListLinks).not.toHaveBeenCalled();
    expect(onSave).not.toHaveBeenCalled();
    expect(screen.queryByTestId("sync-enable-card")).toBeNull();
    expect(screen.queryByTestId("sync-control-card")).toBeNull();
    expect(screen.queryByTestId("sync-pairing-card")).toBeNull();
    expect(screen.queryByTestId("sync-enrolment-card")).toBeNull();
    expect(screen.queryByTestId("sync-unlock-card")).toBeNull();
    expect(screen.queryByTestId("sync-now-card")).toBeNull();
    expect(screen.queryByTestId("space-sync-links-card")).toBeNull();
    expect(screen.queryByRole("switch")).toBeNull();
    expect(screen.queryByRole("button")).toBeNull();

    useRemoteTarget.setState((state) => ({
      ...state,
      activeTarget: { kind: "local" },
    }));
    rerender(<SyncSection settings={settingsWith()} onSave={onSave} />);

    expect(await screen.findByTestId("sync-enable-card")).toBeTruthy();
    expect(screen.getByTestId("sync-pairing-card")).toBeTruthy();
    expect(screen.queryByTestId("sync-remote-notice")).toBeNull();
    await waitFor(() => expect(mockedStatus).toHaveBeenCalledTimes(1));
  });
});
