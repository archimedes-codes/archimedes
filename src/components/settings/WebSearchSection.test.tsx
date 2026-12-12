import { describe, expect, it, vi, afterEach } from "vitest";
import { render, screen, fireEvent, waitFor, cleanup, within, act } from "@testing-library/react";
import WebSearchSection from "./WebSearchSection";
import {
  externalOpen,
  getSearchProviderKeys,
  setSearchProviderKey,
  testSearchProvider,
  type AppSettings,
} from "@/lib/tauri";

vi.mock("@/lib/tauri", async () => {
  const actual = await vi.importActual<typeof import("@/lib/tauri")>("@/lib/tauri");
  return {
    ...actual,
    testSearchProvider: vi.fn(),
    externalOpen: vi.fn(),
    // The desktop-owned Search-provider key read (ADR 0121, Task 5). Mocked because
    // this factory spreads `importActual`, so an un-mocked export resolves to the REAL
    // wrapper, calls `invoke`, and rejects in jsdom — and the SpecStream row fetches it
    // on MOUNT, so every case in this file would print that rejection. The default is
    // the "nothing stored, no env override" answer, which is what a fresh install is.
    getSearchProviderKeys: vi.fn().mockResolvedValue([
      { providerId: "specstream", configured: false, hasEnvOverride: false },
    ]),
    setSearchProviderKey: vi.fn().mockResolvedValue(undefined),
  };
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const mockSettings: AppSettings = {
  theme: "dark",
  palette: null,
  paneLayout: {},
  defaultTrustNewSpaces: false,
  defaultModel: null,
  defaultThinkingLevel: null,
  enabledTools: [],
  providers: [],
  mcpServers: {},
  font: { sizePx: 14, uiFamily: null, codeFamily: null },
  defaultThinkingLevels: {},
  agentOverrides: {},
  spinnerStyle: null,
  emptyStateAnimation: null,
  filePolicy: { reads: "allow", writes: "allow", shell: "allow" },
  web: {
    braveApiKey: "brave-secret",
    tavilyApiKey: "tavily-secret",
    perplexityApiKey: "perplexity-secret",
    keenableApiKey: "",
    searxngUrl: "http://localhost:8080",
    defaultProvider: "auto",
    proxy: "http://proxy.test:8080",
  },
  sessionNamingEnabled: true,
  sessionNamingModel: null,
  sessionNamingReasoning: null,
  attentionAlertsEnabled: true,
  attentionAlertDelaySecs: 15,
  attentionAlertSound: "pop",
  mailModeEnabled: true,
  primaryMode: "spaces",
  chatEnabled: true,
  chat: { defaultModel: null, defaultThinkingLevel: null, allowFileEdits: false, allowShell: false, allowCodemode: false, allowSubagents: false, allowMcp: false, filePolicy: { reads: "sandboxed", writes: "sandboxed", shell: "ask" } },
  modeOrder: null,
  closeToTray: false,
  startAtLogin: false,
};

describe("WebSearchSection", () => {
  it("returns null when settings is null", () => {
    const { container } = render(
      <WebSearchSection settings={null} onSave={vi.fn()} />,
    );
    expect(container.firstChild).toBeNull();
  });

  it("renders title, description, and all provider rows", async () => {
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    // Await the SpecStream row's mount read before asserting (see `rowFor`): without it
    // the status update lands after the test finishes and React prints an `act(...)`
    // warning on every case that renders the section — the green-but-noisy shape that
    // hides a real fetch failure.
    await screen.findByText("SpecStream");

    expect(screen.getByText("Web Search")).toBeTruthy();
    expect(
      screen.getByText(
        "Configure Search providers and proxy for web_search and fetch_content tools.",
      ),
    ).toBeTruthy();

    expect(screen.getByText("Brave Search")).toBeTruthy();
    expect(screen.getByText("Tavily")).toBeTruthy();
    expect(screen.getByText("Perplexity")).toBeTruthy();
    expect(screen.getByText("SearXNG")).toBeTruthy();
    expect(screen.getByText("Keenable")).toBeTruthy();
    expect(screen.getByText("DuckDuckGo")).toBeTruthy();
    expect(screen.getByText("Default provider")).toBeTruthy();
    expect(screen.getByText("Proxy")).toBeTruthy();
  });

  it("preserves other web fields when updating a field", async () => {
    const onSave = vi.fn();
    render(<WebSearchSection settings={mockSettings} onSave={onSave} />);
    await screen.findByText("SpecStream");

    const braveInput = screen.getByLabelText("Brave API key");
    fireEvent.change(braveInput, { target: { value: "new-brave-key" } });
    fireEvent.blur(braveInput);

    expect(onSave).toHaveBeenCalledWith({
      web: {
        ...mockSettings.web,
        braveApiKey: "new-brave-key",
      },
    });
  });

  it("calls testSearchProvider and displays hit count on success", async () => {
    vi.mocked(testSearchProvider).mockResolvedValueOnce(5);
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);

    const testBraveBtn = screen.getByLabelText("Test Brave Search");
    fireEvent.click(testBraveBtn);

    expect(testSearchProvider).toHaveBeenCalledWith("brave", mockSettings);

    await waitFor(() => {
      expect(screen.getByText("5 results")).toBeTruthy();
    });
  });

  it("calls testSearchProvider and displays error badge on failure", async () => {
    vi.mocked(testSearchProvider).mockRejectedValueOnce("Invalid API key 401");
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);

    const testTavilyBtn = screen.getByLabelText("Test Tavily");
    fireEvent.click(testTavilyBtn);

    expect(testSearchProvider).toHaveBeenCalledWith("tavily", mockSettings);

    await waitFor(() => {
      const errorBadge = screen.getByText("error");
      expect(errorBadge).toBeTruthy();
      expect(errorBadge.getAttribute("title")).toBe("Invalid API key 401");
    });
  });

  it("supports testing Keenable", async () => {
    vi.mocked(testSearchProvider).mockResolvedValueOnce(7);
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);

    const testKeenableBtn = screen.getByLabelText("Test Keenable");
    fireEvent.click(testKeenableBtn);

    expect(testSearchProvider).toHaveBeenCalledWith("keenable", mockSettings);

    await waitFor(() => {
      expect(screen.getByText("7 results")).toBeTruthy();
    });
  });

  it("renders a stored keenable default in the Default provider trigger", async () => {
    // The Default-provider `Select` goes through `closedSelectValue`, whose
    // closed array is a SECOND copy of the provider vocabulary (the `SelectItem`
    // list above it is a separate copy). Drop a provider from that array and the
    // row still renders, its option still renders, and `getByText("Keenable")`
    // still finds it — but a user who has `defaultProvider: "keenable"` saved
    // silently reads "Auto (fallback order)" instead of what is actually active,
    // and because `closedSelectValue` never writes back, the file keeps the
    // value the UI denies. So the trigger itself is the only observable.
    render(
      <WebSearchSection
        settings={{
          ...mockSettings,
          web: {
            ...mockSettings.web,
            keenableApiKey: "keenable-secret",
            defaultProvider: "keenable",
          },
        }}
        onSave={vi.fn()}
      />,
    );
    await screen.findByText("SpecStream");

    const trigger = screen.getByRole("combobox", { name: "Default provider" });
    expect(
      trigger.querySelector("[data-slot=select-value]")?.textContent,
    ).toBe("Keenable");
  });

  it("supports testing DuckDuckGo (keyless)", async () => {
    vi.mocked(testSearchProvider).mockResolvedValueOnce(8);
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);

    const testDdgBtn = screen.getByLabelText("Test DuckDuckGo");
    fireEvent.click(testDdgBtn);

    expect(testSearchProvider).toHaveBeenCalledWith("duckduckgo", mockSettings);

    await waitFor(() => {
      expect(screen.getByText("8 results")).toBeTruthy();
    });
  });

  it("renders exactly one configuration row per Search provider, each wired to its own field", async () => {
    // The row SET, pinned. `src-tauri/tests/search_provider_vocabulary.rs` joins
    // the provider vocabulary across the crate, the closed-select array and the
    // `<SelectItem>` menu, and its header says plainly that it is blind to the
    // configuration rows — a deleted or mis-wired row leaves the Rust pin green —
    // and the per-row tests above look each label up one at a time, so nothing
    // anywhere compared the SET of rows to the set of providers. This is that
    // comparison.
    //
    // What makes it bite rather than decorate: `KeyedProviderRow`'s `provider`
    // prop never reaches the DOM — it is only ever an argument to
    // `testSearchProvider` — so the Test button's call is what observes it, and
    // every provider gets a DISTINCT secret below so a row reading another
    // provider's `settings.web` field shows up as the wrong input value. Measured:
    // repointing the Keenable row's `apiKey` at `tavilyApiKey` fails here on the
    // input value, and repointing its `provider` prop at `"perplexity"` fails here
    // on the Test-button call.
    vi.mocked(testSearchProvider).mockResolvedValue(0);
    const settings: AppSettings = {
      ...mockSettings,
      // `keenableApiKey` is "" in `mockSettings`; filled so all five values are
      // distinguishable from one another.
      web: { ...mockSettings.web, keenableApiKey: "keenable-secret" },
    };
    const onSave = vi.fn();
    render(<WebSearchSection settings={settings} onSave={onSave} />);

    // Every configuration row carries exactly one `Test <label>` button, so those
    // buttons ARE the row set — read off the rendered DOM, not re-listed from the
    // source.
    const renderedRows = screen
      .getAllByRole("button")
      .map((button) => button.getAttribute("aria-label") ?? "")
      .filter((label) => label.startsWith("Test "))
      .sort();
    expect(renderedRows).toEqual(
      PROVIDER_ROWS.map((row) => `Test ${row.label}`).sort(),
    );

    // Which `web` fields must be surfaced by a row: every field of the crate's
    // `WebSettings` except `defaultProvider` (the select) and `proxy` (a row of
    // its own, with no Test button). Derived from the object rather than re-listed,
    // so a provider added to `WebSettings` and given no row here fails this test
    // instead of joining the residue it is closing.
    const surfaced = PROVIDER_ROWS.flatMap((row) => row.field ?? []).sort();
    expect(surfaced).toEqual(
      (Object.keys(settings.web) as (keyof AppSettings["web"])[])
        .filter((field) => field !== "defaultProvider" && field !== "proxy")
        .sort(),
    );

    for (const row of PROVIDER_ROWS) {
      // The `provider` prop, observed through the IPC call it feeds — asserted
      // per row, so two rows claiming the same id cannot both pass.
      fireEvent.click(screen.getByLabelText(`Test ${row.label}`));
      await waitFor(() => {
        expect(testSearchProvider).toHaveBeenCalledWith(row.id, settings);
      });

      if (row.field === undefined) continue;

      // The READ binding: the input's value must be the field this row owns.
      const input = screen.getByLabelText(row.input) as HTMLInputElement;
      expect(input.value).toBe(settings.web[row.field]);

      // The WRITE binding: committing must patch THIS row's field and leave every
      // other `web` field at its stored value. The read alone does not catch a
      // mis-wired `onCommit` — measured, pointing the Keenable row's
      // `updateField("keenableApiKey", …)` at `"tavilyApiKey"` leaves the value
      // read correct and every assertion above green, so without this the type
      // still lets the row write another provider's credential.
      fireEvent.change(input, { target: { value: `committed-${row.id}` } });
      fireEvent.blur(input);
      expect(onSave).toHaveBeenCalledWith({
        web: {
          ...settings.web,
          [row.field]: `committed-${row.id}`,
        },
      });
      onSave.mockClear();
    }
  });

  it("every keyed row links to the page where its key is minted", async () => {
    // The `PROVIDER_KEY_URLS` table, read off the rendered DOM. Two shapes of
    // mistake this catches that a "there is a link somewhere" assertion would
    // not: a row wired to ANOTHER provider's URL (each row is scoped through its
    // own Test button, so a swapped pair fails on the pair, not on the count),
    // and a provider added to `WebSettings` with no entry in the table — that
    // row simply has no link, which is what the per-row `getByRole` reports.
    //
    // The URLs are literals here rather than a read of the component's constant,
    // deliberately: the constant is the thing under test, and reading it back
    // would make this a tautology. They are the pages a person actually mints
    // the key on, each verified to answer 200 at the time this was written.
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    await screen.findByText("SpecStream");

    const rows: { label: string; input: string; url: string }[] = [
      {
        label: "Brave Search",
        input: "Test Brave Search",
        url: "https://api-dashboard.search.brave.com/app/keys",
      },
      { label: "Tavily", input: "Test Tavily", url: "https://app.tavily.com/home" },
      {
        label: "Perplexity",
        input: "Test Perplexity",
        url: "https://docs.perplexity.ai/docs/getting-started/quickstart",
      },
      { label: "SearXNG", input: "Test SearXNG", url: "https://docs.searxng.org/" },
      {
        label: "Keenable",
        input: "Test Keenable",
        url: "https://docs.keenable.ai/api-keys",
      },
      // SpecStream is the SIXTH link and the only row addressed by its label rather
      // than by a `Test <label>` button: it is desktop-owned, so it owns no Test button
      // (`test_search_provider` would refuse the id) and its own link case below drives
      // the activation. It is in THIS list so the count below cannot quietly drop it, and
      // it is NOT in `PROVIDER_ROWS` above for the separate reason that table is compared
      // to `WebSettings`' fields and to the crate's provider vocabulary.
      { label: "SpecStream", input: "", url: "https://specstream.ai/" },
    ];

    for (const row of rows) {
      // A crate provider row is addressed through its own `Test <label>` button (the
      // row's one guaranteed unique handle); the SpecStream row has no Test button, so
      // it is addressed by its label. Either way the link must live INSIDE the row.
      const anchor =
        row.input === ""
          ? screen.getByText(row.label)
          : screen.getByLabelText(row.input);
      const container = anchor.closest(".border-t") as HTMLElement;
      const link = within(container).getByRole("link", { name: "Get key" });
      expect(link.getAttribute("href")).toBe(row.url);
    }

    // SIX links and no seventh: `duckduckgo` is keyless and must NOT get one (it has no
    // Test button either, so it is not addressable here — the case immediately below
    // pins its absence). A count that moved without a row being added or removed is a
    // link appearing in a row that should not carry one.
    expect(screen.getAllByRole("link", { name: "Get key" })).toHaveLength(6);
  });

  it("the keyless DuckDuckGo row renders no Get key link", async () => {
    // `duckduckgo` is deliberately absent from `PROVIDER_KEY_URLS` — it needs no
    // key, and the row already says so with a `Keyless` badge. A link here would
    // tell the user to go mint a credential that does not exist.
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    await screen.findByText("SpecStream");

    const container = screen
      .getByLabelText("Test DuckDuckGo")
      .closest(".border-t") as HTMLElement;
    expect(within(container).queryByRole("link", { name: "Get key" })).toBeNull();
    expect(within(container).getByText("Keyless")).toBeTruthy();
  });

  it("a Get key link is an External open and not a new window", async () => {
    // The mechanism, not the destination. A `target="_blank"` anchor is a DEAD
    // control in this app — no `on_new_window` handler is installed, so wry
    // denies the new-window request (ADR 0051) — which is why the activation is
    // routed to `external_open` instead. `SettingsPage.test.tsx` pins the same
    // shape for the model-provider row and asserts `externalOpen` receives ONE
    // argument; that arity is pinned here too, because `OpenAnchor` would pass a
    // `cwd` and this link never has one to pass.
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    await screen.findByText("SpecStream");

    const container = screen
      .getByLabelText("Test Keenable")
      .closest(".border-t") as HTMLElement;
    const link = within(container).getByRole("link", { name: "Get key" });

    expect(link.hasAttribute("target")).toBe(false);
    expect(link.hasAttribute("rel")).toBe(false);

    // `fireEvent.click` returns false when a handler called `preventDefault`.
    expect(fireEvent.click(link)).toBe(false);
    expect(vi.mocked(externalOpen)).toHaveBeenCalledTimes(1);
    expect(vi.mocked(externalOpen)).toHaveBeenCalledWith(
      "https://docs.keenable.ai/api-keys",
    );
    // The arity, explicitly — `toHaveBeenCalledWith(url)` above already refuses a
    // second argument, and this makes the intent legible at the call site.
    expect(vi.mocked(externalOpen).mock.calls[0]).toHaveLength(1);
  });
});

/// The provider configuration rows: the Search provider id each row must pass to
/// `testSearchProvider`, the label it must render, the input its key field must
/// reach, and the `WebSettings` field it must read. `id` is the one hand-copy here
/// — the crate's `SEARCH_PROVIDERS` is not nameable from TypeScript, and the Rust
/// pin is what joins these spellings to the wire; `field` is derived from the
/// settings object above rather than from this table.
const PROVIDER_ROWS: {
  id: string;
  label: string;
  input: string;
  field?: keyof AppSettings["web"];
}[] = [
  { id: "brave", label: "Brave Search", input: "Brave API key", field: "braveApiKey" },
  { id: "tavily", label: "Tavily", input: "Tavily API key", field: "tavilyApiKey" },
  {
    id: "perplexity",
    label: "Perplexity",
    input: "Perplexity API key",
    field: "perplexityApiKey",
  },
  { id: "searxng", label: "SearXNG", input: "SearXNG URL", field: "searxngUrl" },
  { id: "keenable", label: "Keenable", input: "Keenable API key", field: "keenableApiKey" },
  { id: "duckduckgo", label: "DuckDuckGo", input: "" },
];

describe("the SpecStream row (the desktop-owned Search provider, ADR 0121)", () => {
  // The row is DIFFERENT from the six crate-side rows above in the way that matters:
  // its state comes from a QUERY (`get_search_provider_keys`), not from the settings
  // document, because the key lives in SQLite — `WebSettings` is the crate's type and a
  // new field on it is the crate release ADR 0121 exists to avoid. Two consequences are
  // pinned below: the field is never pre-filled (the read carries no secret, so the row
  // is write-only), and the state survives a reload rather than living in `useState`.

  const seed = (rows: {
    providerId: string;
    configured: boolean;
    hasEnvOverride: boolean;
  }[]) => {
    vi.mocked(getSearchProviderKeys).mockResolvedValue(rows);
  };

  it("renders the row between the provider rows and the Default provider row", async () => {
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    expect(await screen.findByText("SpecStream")).toBeTruthy();

    // The ORDER, read off the rendered rows rather than asserted by label lookup:
    // `SettingsRow` renders one `.border-t` shell per row, in document order, so the
    // position of this row's shell among them is the position the user sees. It sits
    // AFTER the last crate provider row (DuckDuckGo) and BEFORE `Default provider` —
    // the two neighbours the plan names.
    const shells = Array.from(document.querySelectorAll(".border-t"));
    const text = shells.map((el) => el.textContent ?? "");
    const specstream = text.findIndex((t) => t.includes("SpecStream"));
    const duckduckgo = text.findIndex((t) => t.includes("DuckDuckGo"));
    const defaults = text.findIndex((t) => t.includes("Default provider"));
    expect(duckduckgo).toBeGreaterThanOrEqual(0);
    expect(defaults).toBeGreaterThanOrEqual(0);
    expect(specstream).toBeGreaterThan(duckduckgo);
    expect(specstream).toBeLessThan(defaults);
  });

  it("is NOT a fifth crate provider row: no Test button, and the closed select untouched", async () => {
    // `src-tauri/tests/search_provider_vocabulary.rs` `include_str!`s this file, parses
    // the `closedSelectValue` array and the `<SelectItem>` list, and compares both to
    // the crate's `SEARCH_PROVIDERS` / `AVAILABILITY_ORDER`. A desktop-owned provider is
    // in NEITHER, so adding it to either reddens a RUST test — and a `KeyedProviderRow`
    // would hand it a `testSearchProvider("specstream", …)` call the Rust
    // `test_search_provider` refuses with `Unknown search provider`. The row therefore
    // owns no Test button, and this is the pin that keeps it that way.
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    await screen.findByText("SpecStream");

    expect(screen.queryByLabelText("Test SpecStream")).toBeNull();
    expect(testSearchProvider).not.toHaveBeenCalled();

    // And the row is not reachable through the Default-provider select either: the
    // trigger's option list is the crate's seven, and `specstream` is not among them.
    const trigger = screen.getByRole("combobox", { name: "Default provider" });
    expect(trigger.querySelector("[data-slot=select-value]")?.textContent).toBe(
      "Auto (fallback order)",
    );
  });

  it("reads the key status on MOUNT (a page-level fetch, never an App boot fetch)", async () => {
    // `SettingsPage.tsx`'s `getProviderBudget` comment names the trap this obeys:
    // `src/App.test.tsx` mocks the barrel by spreading `vi.importActual`, so a BOOT
    // fetch it does not mock resolves to the real wrapper, rejects outside a webview,
    // and the boot `Promise.all`'s `.catch` swallows the reason — three of that file's
    // tests go red and only one names the fetch. Fetching here keeps the read inside
    // the section that renders it.
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    await waitFor(() => expect(getSearchProviderKeys).toHaveBeenCalledTimes(1));
  });

  it("shows `not configured`, an empty masked field, and no env caption", async () => {
    seed([
      { providerId: "specstream", configured: false, hasEnvOverride: false },
    ]);
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);

    const row = await settledRowFor("SpecStream");
    expect(within(row).getByText("not configured")).toBeTruthy();
    expect(within(row).queryByText("configured")).toBeNull();

    // NEVER pre-filled, and masked. The read carries no secret (that is the DTO's
    // whole shape), so a value here could only be a leftover from another provider's
    // field or a re-typed draft the user did not type.
    const input = within(row).getByLabelText("SpecStream API key") as HTMLInputElement;
    expect(input.type).toBe("password");
    expect(input.value).toBe("");
    expect(input.getAttribute("placeholder")).toBe("Not configured");

    // The caption is the env-override arm's, and it is absent when nothing overrides.
    expect(
      within(row).queryByText(/SPECSTREAM_API_KEY is set/),
    ).toBeNull();
  });

  it("shows `configured` after a save WITHOUT ever putting the key back in the field", async () => {
    // The write-then-read round trip, as the row actually does it: the save calls the
    // command, then re-reads the status, and the badge flips. The field stays empty
    // THROUGH the save — the re-read cannot answer "what did I just type" because the
    // wire has no key field, and a row that re-filled from local state would be a
    // secret held in the DOM the read was designed not to return.
    seed([
      { providerId: "specstream", configured: false, hasEnvOverride: false },
    ]);
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    let row = await settledRowFor("SpecStream");
    const input = within(row).getByLabelText("SpecStream API key") as HTMLInputElement;

    vi.mocked(getSearchProviderKeys).mockResolvedValue([
      { providerId: "specstream", configured: true, hasEnvOverride: false },
    ]);
    fireEvent.change(input, { target: { value: "ssk-typed-by-hand" } });
    fireEvent.click(within(row).getByRole("button", { name: "Save SpecStream key" }));

    await waitFor(() =>
      expect(setSearchProviderKey).toHaveBeenCalledWith("specstream", "ssk-typed-by-hand"),
    );
    await waitFor(() => expect(getSearchProviderKeys).toHaveBeenCalledTimes(2));
    row = await rowFor("SpecStream");
    // `waitFor`, NOT `settledRowFor`: after a save the badge still holds the
    // MOUNT answer (`not configured`) — the re-read replaces one known value with
    // another, so `…` never appears and waiting for it to leave would return
    // instantly and race again. Waiting for the answer itself is the only correct
    // form here, and it is the same shape the Retry and stale-read cases use.
    await waitFor(() => expect(within(row).getByText("configured")).toBeTruthy());
    expect(
      (within(row).getByLabelText("SpecStream API key") as HTMLInputElement).value,
    ).toBe("");
  });

  it("keeps an edit made WHILE the write is in flight — the clear is for the value that was saved", async () => {
    // THE LOST-EDIT DEFECT. `save()` captured nothing and cleared UNCONDITIONALLY on
    // success, so a keystroke that landed while `setSearchProviderKey` was pending was
    // wiped by the `setDraft("")` that followed a write of an EARLIER value. The field
    // is a credential the person just typed and cannot recover from the app — the read
    // is write-only by design — so this is lost work with no undo, not a cosmetic
    // flicker. The clear must therefore be conditional on the draft still holding the
    // value that was actually sent.
    //
    // The write is held open with a deferred so the test controls WHEN it settles: the
    // edit has to arrive inside the in-flight window, and without that control the
    // default `mockResolvedValue(undefined)` resolves on the next microtask and the
    // keystroke would land AFTER the clear — passing for the wrong reason.
    seed([{ providerId: "specstream", configured: false, hasEnvOverride: false }]);
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    const row = await settledRowFor("SpecStream");

    const write = deferred<void>();
    vi.mocked(setSearchProviderKey).mockReturnValueOnce(write.promise);

    const save = within(row).getByRole("button", { name: "Save SpecStream key" });
    fireEvent.change(within(row).getByLabelText("SpecStream API key"), {
      target: { value: "ssk-first-key" },
    });
    fireEvent.click(save);
    await waitFor(() =>
      expect(setSearchProviderKey).toHaveBeenCalledWith("specstream", "ssk-first-key"),
    );

    // THE EDIT INSIDE THE IN-FLIGHT WINDOW — newer than the value on the wire.
    fireEvent.change(within(row).getByLabelText("SpecStream API key"), {
      target: { value: "ssk-typed-during-save" },
    });

    // The write for the FIRST value now succeeds.
    await act(async () => {
      write.resolve();
    });
    await waitFor(() => expect(getSearchProviderKeys).toHaveBeenCalledTimes(2));

    // The newer edit SURVIVES the success of the older write. Under the defect this
    // reads `""`: the clear ran regardless of what the field held by then.
    expect(
      (within(row).getByLabelText("SpecStream API key") as HTMLInputElement).value,
    ).toBe("ssk-typed-during-save");

    // And the newer edit is still SAVEABLE — the row must not have swallowed it into a
    // state nothing can write. Save again and the second call carries it.
    vi.mocked(getSearchProviderKeys).mockResolvedValue([
      { providerId: "specstream", configured: true, hasEnvOverride: false },
    ]);
    fireEvent.click(
      within(row).getByRole("button", { name: "Save SpecStream key" }),
    );
    await waitFor(() =>
      expect(setSearchProviderKey).toHaveBeenLastCalledWith(
        "specstream",
        "ssk-typed-during-save",
      ),
    );
  });

  it("still clears the field when nothing was typed during the write", async () => {
    // THE OTHER ARM, and the reason the fix is conditional rather than "never clear":
    // a save with an UNTOUCHED draft is the ordinary case, and the field must still
    // empty — the row is write-only, so leaving the saved key sitting in the DOM would
    // put back the secret the wire was designed never to return. This case is what a
    // "just delete the `setDraft("")`" fix would pass the test above with and fail here.
    seed([{ providerId: "specstream", configured: false, hasEnvOverride: false }]);
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    const row = await settledRowFor("SpecStream");

    const write = deferred<void>();
    vi.mocked(setSearchProviderKey).mockReturnValueOnce(write.promise);

    fireEvent.change(within(row).getByLabelText("SpecStream API key"), {
      target: { value: "ssk-untouched-during-save" },
    });
    fireEvent.click(within(row).getByRole("button", { name: "Save SpecStream key" }));
    await waitFor(() =>
      expect(setSearchProviderKey).toHaveBeenCalledWith(
        "specstream",
        "ssk-untouched-during-save",
      ),
    );
    await act(async () => {
      write.resolve();
    });

    expect(
      (within(row).getByLabelText("SpecStream API key") as HTMLInputElement).value,
    ).toBe("");
  });

  it("clears with an empty field and reports `not configured` again", async () => {
    seed([
      { providerId: "specstream", configured: true, hasEnvOverride: false },
    ]);
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    const row = await settledRowFor("SpecStream");
    expect(within(row).getByText("configured")).toBeTruthy();

    // The field starts EMPTY even for a configured provider, so "clear" means typing
    // nothing and pressing Save: `""` is the clear on the Rust side (storage trims
    // and deletes the row), and the row must not refuse to send it.
    fireEvent.click(within(row).getByRole("button", { name: "Save SpecStream key" }));
    await waitFor(() =>
      expect(setSearchProviderKey).toHaveBeenCalledWith("specstream", ""),
    );
  });

  it("says SPECSTREAM_API_KEY takes precedence when the environment overrides", async () => {
    // The reason `hasEnvOverride` crosses the wire at all: env-first resolution is
    // invisible, so a person editing the field while the variable is exported sees no
    // effect and concludes the app is broken. The caption must show for a STORED key
    // too — storing one does not retire the precedence.
    seed([
      { providerId: "specstream", configured: true, hasEnvOverride: true },
    ]);
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    const row = await settledRowFor("SpecStream");

    expect(
      within(row).getByText(/SPECSTREAM_API_KEY is set and takes precedence/),
    ).toBeTruthy();
    // Both bits at once: a stored key that is NOT in force.
    expect(within(row).getByText("configured")).toBeTruthy();
    // Retry belongs to `unknown` ONLY — a configured DTO is an ANSWER, so the
    // escape hatch is gone. Without this line, a Retry rendered unconditionally
    // keeps every other assertion here green.
    expect(within(row).queryByRole("button", { name: /Retry/ })).toBeNull();
  });

  it("links to where the SpecStream key is minted, through the External open", async () => {
    // Same mechanism as the five crate rows (Task 3): one `externalOpen` argument, no
    // `target`, no `OpenAnchor`. Keys are created in the workspace under Agents & API,
    // so the destination is the site root — `https://specstream.ai/settings/api-keys`
    // is a 404 (measured), and a deep link that 404s is worse than the page a person can
    // navigate from.
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    const row = await rowFor("SpecStream");
    const link = within(row).getByRole("link", { name: "Get key" });

    expect(link.getAttribute("href")).toBe("https://specstream.ai/");
    expect(link.hasAttribute("target")).toBe(false);
    expect(fireEvent.click(link)).toBe(false);
    expect(externalOpen).toHaveBeenCalledWith("https://specstream.ai/");
    // Indexed rather than `.at(-1)`: `tsconfig.json` sets `lib: ["ES2020", "DOM"]` and
    // `Array.prototype.at` is ES2022, so `pnpm build`'s `tsc` refuses it.
    const calls = vi.mocked(externalOpen).mock.calls;
    expect(calls[calls.length - 1]).toHaveLength(1);
  });

  it("reads an unknown status as `…`, not as a claim about the key, when the read fails", async () => {
    // This case used to pin `not configured` — i.e. it pinned the DEFECT. A
    // rejected read cannot answer "there is no key", and the row must not say so:
    // the badge is `…` and Save is disabled (see the case below for what the
    // claim used to cost). The section still renders and the field still works —
    // the degrade is a claim-free state, not a blank row.
    vi.mocked(getSearchProviderKeys).mockRejectedValueOnce(
      new Error("database is busy"),
    );
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    const row = await rowFor("SpecStream");

    expect(within(row).getByText("…")).toBeTruthy();
    expect(within(row).queryByText("not configured")).toBeNull();
    expect(within(row).queryByText("configured")).toBeNull();
    // And the read really did fail rather than answer "no row" — the two states
    // are now distinguishable, which is the whole finding.
    expect(getSearchProviderKeys).toHaveBeenCalledTimes(1);
  });

  it("a REJECTED status read disables Save — it can no longer clear the stored key", async () => {
    // THE DELIVERABLE. The bug this pins: `readStatus`'s `.catch` degraded to the
    // same value a genuine "no row" answer produced, so `configured` was `false`,
    // the badge said `not configured`, and Save stayed ENABLED with an empty
    // `draft`. `save()` sends the draft verbatim and `""` IS the clear — storage
    // trims and takes the DELETE branch — so one transient read failure made the
    // UI claim there was no key and a click that reads to the user as "check, then
    // save" DESTROYED the stored credential. A key is not re-creatable: it has to
    // be minted at the vendor again.
    //
    // The scenario is the worst one on purpose: the read FAILS while a key IS
    // stored, so the stored row is real and the failure is the only evidence.
    //
    // Every assertion is made AFTER the rejection has been applied, and that
    // ordering is the point of the `act` flush below. `status` starts at
    // `undefined`, so the badge is `…` and Save is disabled on the FIRST render;
    // a case that asserted before settlement was reading that mount default and
    // reporting it as the answer to the failure. The flush plus the assertions on
    // the settled row close that gap — the round-2 defect (`setStatus(null)` in
    // the `.catch`) produces a settled row that says `not configured` with Save
    // enabled, so it cannot get past them.
    vi.mocked(getSearchProviderKeys).mockRejectedValueOnce(
      new Error("database is busy"),
    );
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    const row = await rowFor("SpecStream");

    // DRAIN THE MICROTASK QUEUE FIRST, so every assertion below reads the SETTLED
    // row and not the mount default. `status` starts at `undefined`, so on the way
    // in the badge is `…` and Save is disabled; asserting before the rejection has
    // been applied reads that default and calls it a result.
    await act(async () => {});

    // THE SETTLED FAILURE, asserted by name. These four lines carry the case: the
    // round-2 defect (`setStatus(null)` in the `.catch`) lands the rejection as the
    // "no row" answer, so once it is applied the badge reads `not configured`, the
    // claim-free arm is gone, Retry disappears and Save comes back enabled — and
    // all four redden.
    //
    // Measured, because the obvious version of this comment would overstate it: the
    // rejection has ALREADY settled by the time `rowFor` resolves (`rowFor` awaits
    // `findAllByText`, which flushes microtasks). With the defect restored, a probe
    // placed right after `rowFor` read `disabled=false, badge="not configured"` —
    // i.e. the failure is already visible there, before the first poll of any
    // instrument. So `waitFor` was never what separated this case from the mount
    // default: under the defect it discriminated by TIMING OUT, and in the passing
    // case it resolves on its first poll. The flush above makes the ordering a
    // matter of construction instead of a property of polling timing.
    const save = within(row).getByRole("button", {
      name: "Save SpecStream key",
    }) as HTMLButtonElement;
    expect(within(row).getByText("…")).toBeTruthy();
    expect(within(row).queryByText("not configured")).toBeNull();
    expect(within(row).queryByRole("button", { name: /Retry/ })).not.toBeNull();
    expect(save.disabled).toBe(true);

    // And the read really ran. Without this line, a row that NEVER CALLED
    // `getSearchProviderKeys` would pass every assertion above — the same
    // `undefined` state, arrived at by never reading at all.
    expect(getSearchProviderKeys).toHaveBeenCalledTimes(1);

    // Finally, the disabled button is not merely visually inert — clicking it must
    // not reach the write. `""` is the clear on the Rust side, so a Save that fired
    // here would delete the row the failed read simply could not see. This arm
    // covers the class the badge assertions do not: a row that keeps the
    // claim-free `…` and still lets the click through.
    fireEvent.click(save);
    fireEvent.click(within(row).getByRole("button", { name: "Save SpecStream key" }));
    await Promise.resolve();
    expect(setSearchProviderKey).not.toHaveBeenCalled();
  });

  it("a failed status read RECOVERS through Retry — the row is not stranded until remount", async () => {
    // THE DELIVERABLE of the round-2 review. Disabling Save while the status is
    // unknown was the right round-1 fix, but `readStatus` had exactly TWO callers
    // — the mount effect and `save()`'s `finally` — and Save is the control that
    // fires the second. So the state that disabled Save also disabled the only
    // route out of itself: one transient `get_search_provider_keys` rejection (a
    // "database is busy", the very fixture below) left the row reading `…` with a
    // dead Save until the person LEFT Settings and came back. What that costs is
    // not a lost keystroke, it is the row's recoverability.
    //
    // So `unknown` has exactly one way out, and this test is its pin: Retry re-runs
    // the read, and when the read now answers the badge settles and Save comes back.
    // Retry is deliberately NOT disabled by `unknown` — a control gated on the
    // state it exists to escape is the defect again, wearing a different label.
    vi.mocked(getSearchProviderKeys).mockRejectedValueOnce(
      new Error("database is busy"),
    );
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    const row = await rowFor("SpecStream");

    // Stranded first, exactly as the finding describes it: the read failed, the
    // badge claims nothing, Save is dead.
    const save = within(row).getByRole("button", {
      name: "Save SpecStream key",
    }) as HTMLButtonElement;
    await waitFor(() => expect(save.disabled).toBe(true));
    expect(within(row).getByText("…")).toBeTruthy();
    expect(getSearchProviderKeys).toHaveBeenCalledTimes(1);

    // The transient failure passes: the SAME verb now answers a configured row.
    seed([{ providerId: "specstream", configured: true, hasEnvOverride: false }]);
    fireEvent.click(within(row).getByRole("button", { name: /Retry/ }));

    await waitFor(() => expect(getSearchProviderKeys).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(within(row).getByText("configured")).toBeTruthy());
    expect(within(row).queryByText("…")).toBeNull();
    // Save is clickable again — the row recovered WITHOUT a remount, which is the
    // whole point. Asserted on the live node re-queried through the row, so a
    // React re-render that replaced the element cannot hide a still-disabled one.
    await waitFor(() =>
      expect(
        (
          within(row).getByRole("button", {
            name: "Save SpecStream key",
          }) as HTMLButtonElement
        ).disabled,
      ).toBe(false),
    );
  });

  it("a GENUINE no-row answer still says `not configured` and leaves Save enabled", async () => {
    // The other half of the distinction, and the reason this is not just "disable
    // Save on error": the database answered, and what it answered is that no row
    // exists (a fresh install). That IS `not configured`, the badge may say so, and
    // the clear path above stays available — a keyless user must still be able to
    // save their first key.
    seed([]);
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    const row = await settledRowFor("SpecStream");

    expect(within(row).getByText("not configured")).toBeTruthy();
    expect(within(row).queryByText("…")).toBeNull();
    // Retry belongs to `unknown` ONLY. A real `not configured` answer is not a
    // failure to look the key up, so there is nothing to re-read — the escape hatch
    // must not appear here or the row claims a read it never made.
    expect(within(row).queryByRole("button", { name: /Retry/ })).toBeNull();
    const save = within(row).getByRole("button", { name: "Save SpecStream key" });
    expect((save as HTMLButtonElement).disabled).toBe(false);

    fireEvent.change(within(row).getByLabelText("SpecStream API key"), {
      target: { value: "ssk-first-key" },
    });
    fireEvent.click(save);
    await waitFor(() =>
      expect(setSearchProviderKey).toHaveBeenCalledWith("specstream", "ssk-first-key"),
    );
  });

  it("a stale re-read cannot overwrite the newer one (the reads are sequenced)", async () => {
    // The ordering half of the same row. Every `readStatus` is an un-sequenced
    // promise, so a slow answer can land AFTER a fast one that came after it and
    // repaint the badge with the state that was true before the write — the same
    // class of wrong claim as the finding above, arriving from the other direction.
    //
    // The two racing reads are the two POST-SAVE re-reads, and that is forced by
    // the fix itself: Save is disabled while the status is unknown, so the mount
    // read must have landed before any click can happen, which means it can no
    // longer be the late one. Two saves therefore, with the first save's re-read
    // held back past the second save's. Deferreds give the test control over WHO
    // RESOLVES LAST, independently of who was called first.
    type Rows = {
      providerId: string;
      configured: boolean;
      hasEnvOverride: boolean;
    }[];
    // The mount read answers normally (a keyless install → Save is enabled).
    seed([{ providerId: "specstream", configured: false, hasEnvOverride: false }]);
    render(<WebSearchSection settings={mockSettings} onSave={vi.fn()} />);
    const row = await settledRowFor("SpecStream");

    const first = deferred<Rows>();
    const second = deferred<Rows>();
    vi.mocked(getSearchProviderKeys)
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise);

    // Save #1 → its re-read is `first` (still in flight).
    const input = within(row).getByLabelText("SpecStream API key") as HTMLInputElement;
    const save = within(row).getByRole("button", { name: "Save SpecStream key" });
    fireEvent.change(input, { target: { value: "ssk-one" } });
    fireEvent.click(save);
    await waitFor(() =>
      expect(setSearchProviderKey).toHaveBeenCalledWith("specstream", "ssk-one"),
    );
    await waitFor(() => expect(getSearchProviderKeys).toHaveBeenCalledTimes(2));

    // Save #2 → its re-read is `second`. `first` is now the older request.
    fireEvent.change(input, { target: { value: "ssk-two" } });
    fireEvent.click(save);
    await waitFor(() =>
      expect(setSearchProviderKey).toHaveBeenCalledWith("specstream", "ssk-two"),
    );
    await waitFor(() => expect(getSearchProviderKeys).toHaveBeenCalledTimes(3));

    // The NEWER read answers first: the key is configured.
    await act(async () => {
      second.resolve([
        { providerId: "specstream", configured: true, hasEnvOverride: false },
      ]);
    });
    await waitFor(() => expect(within(row).getByText("configured")).toBeTruthy());

    // The STALE read answers last, and its answer is the pre-write state.
    await act(async () => {
      first.resolve([
        { providerId: "specstream", configured: false, hasEnvOverride: false },
      ]);
    });

    expect(within(row).getByText("configured")).toBeTruthy();
    expect(within(row).queryByText("not configured")).toBeNull();
  });


  it("does not write the key into the settings document", async () => {
    // The key is NOT an `AppSettings` field (that is the whole ADR 0121 constraint), so
    // saving it must never produce a `web` patch. A row that reused `onSave` would send
    // a field the Rust `WebSettings` deserializer does not know and silently drop.
    const onSave = vi.fn();
    seed([
      { providerId: "specstream", configured: false, hasEnvOverride: false },
    ]);
    render(<WebSearchSection settings={mockSettings} onSave={onSave} />);
    const row = await settledRowFor("SpecStream");
    const input = within(row).getByLabelText("SpecStream API key") as HTMLInputElement;

    fireEvent.change(input, { target: { value: "ssk-mine" } });
    fireEvent.blur(input);
    fireEvent.click(within(row).getByRole("button", { name: "Save SpecStream key" }));

    await waitFor(() =>
      expect(setSearchProviderKey).toHaveBeenCalledWith("specstream", "ssk-mine"),
    );
    expect(onSave).not.toHaveBeenCalled();
  });
});

/** The rendered `SettingsRow` shell for a label, AS SOON AS THE LABEL RENDERS.
 *  `SettingsRow` owns the `.border-t` shell and `WebSearchSection` renders one per row,
 *  so the row is addressable by the label it renders — the same trick the `Get key`
 *  cases above use through the Test button, and needed here because this row HAS no
 *  Test button (it is not a crate provider and `test_search_provider` would refuse it).
 *
 *  THIS DOES NOT WAIT FOR THE STATUS READ. The label is static markup; the badge is
 *  not — `status` starts `undefined` and the mount `readStatus()` settles its promise
 *  in a microtask, so between this returning and that landing the row reads `…` and
 *  SAVE IS DISABLED. Use it directly only where the unknown state is the subject (the
 *  three rejected-read cases) or where nothing depends on status (the `Get key` link).
 *  Everything else wants `settledRowFor`. */
async function rowFor(label: string): Promise<HTMLElement> {
  const rows = await screen.findAllByText(label);
  const labelled = rows[0]!;
  const shell = labelled.closest(".border-t") as HTMLElement | null;
  if (shell === null) throw new Error(`no SettingsRow shell renders \`${label}\``);
  return shell;
}

/** `rowFor` PLUS the mount status read landed — the badge has left `…`, so the row is
 *  in a state a click can act on.
 *
 *  WHY THIS EXISTS. `await rowFor(...)` used to resolve the moment the LABEL appeared,
 *  and every test then asserted the badge (or clicked Save) with a bare `getByText`.
 *  A mock that resolves on a microtask hid that: the update lands before the next
 *  line runs. On a loaded CI runner the read settles LATER, the badge is still `…`,
 *  Save is disabled so the click does nothing, and the test dies on
 *  `Unable to find an element with the text: configured` — the `WebSearchSection`
 *  flake, which fired on a run whose diff could not reach this file. Waiting on the
 *  LABEL was never a synchronisation point for the STATUS; these two helpers say
 *  which of the two each caller actually needs.
 *
 *  A MICROTASK DRAIN WAS TRIED HERE AND IS A NO-OP, so the wait IS the mechanism.
 *  `docs/agents/flake-registry.md` prescribes making settlement "a matter of
 *  construction rather than of polling timing", so `await act(async () => {})` was
 *  added first. Measured both ways against a read deferred to a MACROTASK — the shape
 *  a real Tauri IPC answer has, and the shape this flake has when it bites — the drain
 *  alone left 8 tests red, the `waitFor` alone left 0, and with a microtask-resolving
 *  mock the drain changed nothing at all. The registry itself carries the reason it
 *  must be a no-op: `rowFor` awaits `findAllByText`, which (its own words, in the
 *  rejected-read case) "flushes microtasks". The drain was deleted rather than kept as
 *  decoration. That registry warning also says a `waitFor` here "cannot discriminate"
 *  — true of the case it describes, which asserts the MOUNT DEFAULT and so cannot poll
 *  for a change. Every caller of this helper asserts the SETTLED state, which is what
 *  makes waiting the correct instrument.
 *
 *  It waits on `…` LEAVING rather than on a specific answer, because "the status is
 *  known" is precisely the precondition Save enforces (`unknown` disables it), and it
 *  keeps the helper honest for a `configured`, a `not configured`, or an
 *  env-overridden row alike. It does NOT cover a read that replaces one KNOWN value
 *  with another — a post-save re-read goes `configured` → `configured` and never shows
 *  `…` — so that caller wraps its own assertion in `waitFor`. */
async function settledRowFor(label: string): Promise<HTMLElement> {
  const row = await rowFor(label);
  await waitFor(() => expect(within(row).queryByText("…")).toBeNull());
  return row;
}

/** A promise whose settlement the test controls, so two reads can be made to
 *  resolve in an order OTHER than the order they were called — the only way to
 *  exercise the out-of-order case the SpecStream row's request-sequence guard
 *  exists for. The same helper shape `src/hooks/useAsyncAction.test.ts` uses. */
function deferred<T>(): {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason: unknown) => void;
} {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}
