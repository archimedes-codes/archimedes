import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import SessionConfigBlock from "./SessionConfigBlock";
import { useSessions } from "../store/sessions";
import { useModelCatalog } from "../store/modelCatalog";
import { useSettings } from "../store/settings";
import { resetStores } from "../test/resetStores";
import {
  getExternalHarnessUsage,
  setSessionConfigOption,
  type ExternalHarnessUsageDto,
  type ModelDto,
} from "../lib/tauri";

/**
 * `SessionConfigBlock` — the Model / Reasoning / Context LINES.
 *
 * THIS FILE EXISTED NOWHERE BEFORE A5. The A5 plan asserted "component test file
 * exists in the components glob; update it for the new prop" — measured, there is
 * no `SessionConfigBlock.test.tsx` in the tree: the block's behaviour was pinned
 * from the OUTSIDE, through `SidePane.test.tsx` (the four-way fallback, the
 * always-enabled selectors, the ramp). So the block had no direct test of its
 * own, and the new `sessionId` prop is exactly the kind of prop a call-site test
 * cannot pin — `SidePane` never passes it.
 *
 * THE HAZARD THIS FILE EXISTS FOR. The block used to read `s.activeSessionId`
 * internally and nowhere else, so mounting it verbatim inside the New Task modal
 * would have rendered AND WRITTEN the globally-active Session's model and
 * thinking level while the user believed they were configuring a NEW one. The
 * `sessionId` prop is the fix, and the two directions of the fix need separate
 * pins:
 *   - the DEFAULT still keys off the global active session (`SidePane` passes
 *     no `sessionId` at all, so a regression here breaks the pane, not the
 *     modal), and
 *   - the OVERRIDE wins over the global one for BOTH reads and the write —
 *     "reads the right session" alone would pass with a picker that writes the
 *     wrong one, which is the half that loses data.
 *
 * Mocks follow `SidePane.test.tsx`'s recipe (the write path must be a mock, or
 * the write test pins a jsdom `invoke` rejection instead of the call). The
 * Model picker's ROWS come from the `useModelCatalog` store (#154), which
 * `resetStores()` deliberately does NOT cover — hence the explicit seed below.
 */
vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    // The write path. Un-mocked it reaches `invoke`, which rejects on jsdom's
    // missing `window.__TAURI_INTERNALS__`, so the isolation test would be
    // pinning a rejection rather than WHICH SESSION ID was written.
    setSessionConfigOption: vi.fn().mockResolvedValue([]),
    // The quota read behind the usage-left line, resolved `null` by default so
    // the existing cases (no external harness configured) are unaffected; the
    // block's own cases seed a DTO through `mockResolvedValue`.
    getExternalHarnessUsage: vi.fn(async () => null),
  };
});

const CATALOG = "acme";

function catalogModel(
  id: string,
  provider = CATALOG,
  selectable = true,
  supportsTools = true,
): ModelDto {
  return {
    id,
    provider,
    contextWindow: 128_000,
    supportsThinking: false,
    thinkingLevels: [],
    supportsTools,
    selectable,
  };
}

/** A live Session row with the config options + usage the block renders. */
function seedSession(id: string, model: string, used: number): void {
  const existing = useSessions.getState().sessions;
  useSessions.setState({
    sessions: [
      ...existing.filter((s) => s.sessionId !== id),
      {
        sessionId: id,
        cwd: "/w/alpha",
        capabilities: {},
        archived: false,
        configOptions: [
          {
            id: "model",
            name: "Model",
            type: "select",
            currentValue: `${CATALOG}/${model}`,
            options: [
              { value: `${CATALOG}/${model}`, name: model },
              { value: `${CATALOG}/beta`, name: "beta" },
            ],
          },
        ],
      },
    ],
    configOptions: {
      ...useSessions.getState().configOptions,
      [id]: [
        {
          id: "model",
          name: "Model",
          type: "select",
          currentValue: `${CATALOG}/${model}`,
          options: [
            { value: `${CATALOG}/${model}`, name: model },
            { value: `${CATALOG}/beta`, name: "beta" },
          ],
        },
      ],
    },
    contextUsage: {
      ...useSessions.getState().contextUsage,
      [id]: { used, window: 128_000 },
    },
  });
}

/** Open the Model picker and click the named row.
 *
 *  Scoped to the picker's own dialog node: the trigger prints the CURRENT model
 *  name too, so a document-wide `getByText("beta")` matches twice whenever the
 *  session the trigger is reading is not the one the rows belong to — which is
 *  precisely the state the isolation cases construct. */
function pickModel(name: string): void {
  fireEvent.click(screen.getByRole("button", { name: "Model" }));
  // READ SYNCHRONOUSLY, with no `await` between the two clicks. `await waitFor`
  // here would let the dialog-open update land outside an act scope (the
  // `not wrapped in act` warning) and would also mean the row click happens a
  // tick after the render it depends on. `SidePane.test.tsx`'s write-path case
  // reads the row the same way and is warning-free for exactly this reason.
  const dialog = document.querySelector(
    '[data-slot="dialog-content"]',
  ) as HTMLElement | null;
  if (!dialog) throw new Error("the model picker dialog did not open");
  const row = Array.from(dialog.querySelectorAll("[role=button]")).find(
    (el) => (el.textContent ?? "").startsWith(name),
  );
  if (!row) throw new Error(`no model row named ${name}`);
  fireEvent.click(row);
}

beforeEach(() => {
  resetStores();
  // The two stores `resetStores()` deliberately excludes / leaves unloaded —
  // the same reason `SidePane.test.tsx:105-118` hand-resets them.
  useModelCatalog.setState({
    models: [catalogModel("alpha"), catalogModel("beta")],
    loadStarted: true,
    loadedOk: true,
  });
  useSettings.setState({
    settings: { providers: [{ id: CATALOG, name: "acme" }] },
  } as never);
  vi.mocked(setSessionConfigOption).mockClear();
  vi.mocked(getExternalHarnessUsage).mockImplementation(async () => null);
});

describe("SessionConfigBlock — the default is the global active Session", () => {
  it("with no sessionId prop, reads the ACTIVE session", () => {
    seedSession("s1", "alpha", 64_000);
    useSessions.setState({ activeSessionId: "s1" });
    render(<SessionConfigBlock />);
    expect(
      (screen.getByRole("button", { name: "Model" }).textContent ?? ""),
    ).toContain("alpha");
    expect(screen.getByTestId("context-usage").textContent).toBe("50%");
    expect(screen.queryByRole("progressbar")).toBeNull();
  });

  it("writes the ACTIVE session when no sessionId is passed", async () => {
    seedSession("s1", "alpha", 64_000);
    useSessions.setState({ activeSessionId: "s1" });
    render(<SessionConfigBlock />);
    pickModel("beta");
    await waitFor(() =>
      expect(setSessionConfigOption).toHaveBeenCalledWith(
        "s1",
        "model",
        `${CATALOG}/beta`,
      ),
    );
  });
});

describe("SessionConfigBlock — sessionId overrides the global selection", () => {
  it("reads the NAMED session's model and context, not the globally-active one's", () => {
    // Two sessions that DISAGREE about everything the block prints. With the
    // hazard in place, both lines would come from `other`.
    seedSession("modal1", "alpha", 12_800); // 10 %
    seedSession("other", "beta", 115_200); // 90 %
    useSessions.setState({ activeSessionId: "other" });

    render(<SessionConfigBlock sessionId={"modal1"} />);

    const trigger = screen.getByRole("button", { name: "Model" });
    expect(trigger.textContent ?? "").toContain("alpha");
    expect(trigger.textContent ?? "").not.toContain("beta");
    expect(screen.getByTestId("context-usage").textContent).toBe("10%");
    expect(screen.queryByRole("progressbar")).toBeNull();
  });

  it("writes the NAMED session id, never the globally-active one (the half that loses data)", async () => {
    seedSession("modal1", "alpha", 12_800);
    seedSession("other", "beta", 115_200);
    useSessions.setState({ activeSessionId: "other" });

    render(<SessionConfigBlock sessionId={"modal1"} />);
    pickModel("beta");

    await waitFor(() =>
      expect(setSessionConfigOption).toHaveBeenCalledWith(
        "modal1",
        "model",
        `${CATALOG}/beta`,
      ),
    );
    // The negative half: the previously-active workspace Session was NOT touched.
    // Without this, a `targetId` that fell back to `activeSessionId` on the WRITE
    // path only would still satisfy the positive assertion above.
    expect(setSessionConfigOption).not.toHaveBeenCalledWith(
      "other",
      expect.anything(),
      expect.anything(),
    );
    expect(setSessionConfigOption).toHaveBeenCalledTimes(1);
  });

  it("null means NO target Session: the disabled stub, and no write path at all", async () => {
    // The value the New Task modal passes BEFORE its first send. `??` cannot
    // express this — `null ?? activeSessionId` hands a modal the workspace's
    // previously-active Session, which is the exact hazard the prop exists to
    // remove. So OMISSION means "the global active Session" (SidePane) and an
    // explicit `null` means "there is no Session yet".
    seedSession("other", "beta", 115_200);
    useSessions.setState({ activeSessionId: "other" });
    render(<SessionConfigBlock sessionId={null} />);
    // The ACTIVE session's model and its context bar must NOT show through: a
    // footer that prints `beta · acme` while the user picks a model for a Task
    // that has no Session yet is the same lie, wearing a different hat.
    const model = screen.getByRole("button", { name: "Model" });
    expect(model.textContent ?? "").not.toContain("beta");
    expect(model.hasAttribute("disabled")).toBe(true);
    expect(screen.getByTestId("context-usage").textContent).toBe("0%");
    expect(screen.queryByRole("progressbar")).toBeNull();
  });

  it("an unknown sessionId renders the disabled Model stub (no config to write)", () => {
    seedSession("other", "beta", 115_200);
    useSessions.setState({ activeSessionId: "other" });
    render(<SessionConfigBlock sessionId={"ghost"} />);
    const model = screen.getByRole("button", { name: "Model" });
    expect(model.hasAttribute("disabled")).toBe(true);
    expect(screen.getByTestId("context-usage").textContent).toBe("0%");
    expect(screen.queryByRole("progressbar")).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// The BAR ROWS as tooltip triggers.
//
// The user's complaint: the hover target was the percentage text alone, so
// reading the token counts meant hunting for a narrow clickable number at the
// end of a 6px bar. The trigger is now the WHOLE ROW — icon, track, fill and
// number — and the usage-left line additionally answers the second half of the
// question a draining quota bar raises: WHEN it comes back. The harness has
// shipped `reset_time` per bucket all along (`ExternalUsageBucketDto`); nothing
// rendered it.
//
// These live HERE rather than in `SidePane.test.tsx` for the same reason that
// file's header gives for this file existing: the usage-left line needs a
// seeded external harness + a mocked quota read, and `SidePane` has neither.
// ---------------------------------------------------------------------------

const HARNESS = "antigravity";
const MODEL = "gemini-4-neon";
const HOUR = 3_600_000;

/** A harness whose id matches the model the session is configured with. */
function seedHarness(): void {
  useSettings.setState({
    settings: {
      providers: [{ id: CATALOG, name: "acme" }],
      externalHarnesses: [
        {
          id: HARNESS,
          name: "Antigravity",
          command: "agy",
          args: ["acp"],
          env: {},
          enabled: true,
          autoApprove: false,
          models: [MODEL],
        },
      ],
    },
  } as never);
}

/**
 * Seed the session on the harness model AND arm the quota read, then render and
 * wait for the usage-left line.
 *
 * The `await` is the point. The component fetches inside an effect keyed on the
 * harness id, so a mock armed after `render` settles a microtask later — and an
 * assertion that reads the DOM before that lands sees no bar at all and reports
 * "unable to find", which reads like a component bug rather than a test race.
 * Rendering here (rather than at each call site) keeps that ordering in ONE
 * place instead of three.
 */
async function renderWithUsage(
  buckets: ExternalHarnessUsageDto["groups"][number]["buckets"],
): Promise<ReturnType<typeof render>> {
  seedHarness();
  // NON-ZERO `used`: the effect's dependency list includes `contextUsage.used`,
  // and a 0 would leave it identical across the re-renders below.
  //
  // The model option is written DIRECTLY into the store's map, not through
  // `seedSession`: `findConfigOption` requires `options.length > 0`, and
  // `seedSession` leaves that array empty on the stored-options path — so the
  // harness-session cases (the ones that need a model at all) would read no
  // model and never fetch a quota.
  seedSession("x1", MODEL, 64_000);
  useSessions.setState((prev) => ({
    configOptions: {
      ...prev.configOptions,
      x1: [
        {
          id: "model",
          name: "Model",
          type: "select",
          currentValue: `${HARNESS}/${MODEL}`,
          options: [{ value: `${HARNESS}/${MODEL}`, name: MODEL }],
        },
      ],
    },
  }));
  useSessions.setState({ activeSessionId: "x1" });
  vi.mocked(getExternalHarnessUsage).mockImplementation(async () => ({
    harnessId: HARNESS,
    groups: [{ name: "Gemini Models", buckets }],
  }));
  const rendered = render(<SessionConfigBlock />);
  // The fetch resolves on a microtask, so the DOM is one tick behind the mock.
  await vi.waitFor(() =>
    expect(screen.getByTestId("usage-left-bar")).toBeTruthy(),
  );
  return rendered;
}

const FIVE_H = {
  id: "gemini-5h",
  name: "Five Hour Limit Remaining",
  window: "5h",
  remainingFraction: 0.805,
  resetTime: new Date(Date.now() + 4 * HOUR).toISOString(),
};
const WEEKLY = {
  id: "gemini-weekly",
  name: "Weekly Limit Remaining",
  window: "weekly",
  remainingFraction: 0.951,
  resetTime: new Date(Date.now() + 9 * 24 * HOUR).toISOString(),
};

describe("SessionConfigBlock — compact percentage chips and tooltips", () => {
  it("opens the token counts from the context percentage button with no progress bar", async () => {
    seedSession("s1", "alpha", 53_760);
    useSessions.setState({ activeSessionId: "s1" });
    render(<SessionConfigBlock />);

    const chip = await screen.findByTestId("context-usage-bar");
    expect(chip.tagName).toBe("BUTTON");
    expect(chip.querySelector('[role="progressbar"]')).toBeNull();
    expect(chip.getAttribute("aria-label")).toBe(
      "Context used: 53,760 of 128,000 tokens (42%)",
    );
    const label = screen.getByTestId("context-usage");
    expect(label.textContent).toBe("42%");
    expect(label.className).toContain("text-success");

    expect(document.body.textContent).not.toContain("53,760");
    fireEvent.focus(chip);
    expect(document.body.textContent).toContain("53,760 / 128,000 tokens");
  });

  it("applies the context ramp colors across caution, warning, and destructive bands", () => {
    seedSession("s1", "alpha", 78_080); // 61%
    useSessions.setState({ activeSessionId: "s1" });
    const { rerender } = render(<SessionConfigBlock />);
    expect(screen.getByTestId("context-usage").textContent).toBe("61%");
    expect(screen.getByTestId("context-usage").className).toContain("text-caution");

    useSessions.setState({ contextUsage: { s1: { used: 96_000, window: 128_000 } } });
    rerender(<SessionConfigBlock />);
    expect(screen.getByTestId("context-usage").textContent).toBe("75%");
    expect(screen.getByTestId("context-usage").className).toContain("text-warning");

    useSessions.setState({ contextUsage: { s1: { used: 115_200, window: 128_000 } } });
    rerender(<SessionConfigBlock />);
    expect(screen.getByTestId("context-usage").textContent).toBe("90%");
    expect(screen.getByTestId("context-usage").className).toContain("text-destructive");
  });

  it("keeps selectors enabled for stored sessions, reacts to live catalog updates, and disables unselectable rows", async () => {
    useSessions.setState({
      activeSessionId: "s1",
      sessions: [],
      historySessions: [
        {
          sessionId: "s1",
          cwd: "/w/alpha",
          capabilities: { loadSession: true },
          archived: false,
          configOptions: [
            {
              id: "model",
              name: "Model",
              type: "select",
              currentValue: `${CATALOG}/alpha`,
              options: [{ value: `${CATALOG}/alpha`, name: "alpha" }],
            },
          ],
          contextUsage: { used: 53_760, window: 128_000 },
        },
      ],
      configOptions: {},
      contextUsage: {},
    });
    useModelCatalog.setState({
      models: [catalogModel("alpha"), catalogModel("dead", CATALOG, false, false)],
      loadStarted: true,
      loadedOk: true,
    });
    render(<SessionConfigBlock />);

    const modelBtn = screen.getByRole("button", { name: "Model" });
    expect(modelBtn.hasAttribute("disabled")).toBe(false);
    expect(modelBtn.textContent).toContain("alpha · acme");
    expect(screen.getByTestId("context-usage").textContent).toBe("42%");
    expect(screen.queryByRole("combobox", { name: "Thinking" })).toBeNull();

    fireEvent.click(modelBtn);
    const dialog = within(
      document.querySelector("[data-slot=dialog-content]") as HTMLElement,
    );
    const deadRow = dialog.getByText(/^dead/).closest("[role=button]") as HTMLElement;
    expect(deadRow.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(deadRow);
    expect(setSessionConfigOption).not.toHaveBeenCalled();

    act(() => {
      useModelCatalog.setState({
        models: [catalogModel("alpha"), catalogModel("new-m2")],
      });
    });
    expect(dialog.getByText("new-m2")).toBeTruthy();
  });

  it("the usage-left row is a trigger too, and names WHEN each bucket resets", async () => {
    await renderWithUsage([FIVE_H, WEEKLY]);

    const row = screen.getByTestId("usage-left-bar");
    expect(row.tagName).toBe("BUTTON");
    expect(row.getAttribute("aria-label")).toContain("81% usage left");
    // The number still reads as before (the immediate bucket, rounded).
    expect(screen.getByTestId("usage-left").textContent).toBe("81%");

    expect(document.body.textContent).not.toContain("resets in");
    fireEvent.focus(row);
    const body = await waitFor(() => {
      const text = document.body.textContent ?? "";
      expect(text).toContain("Gemini Models");
      return text;
    });
    // BOTH buckets, each labelled by its WINDOW and each with its own countdown
    // — the 5h one in hours, the weekly one in days. This is the half the user
    // asked for.
    expect(body).toMatch(/5 hours/);
    // The week rung has no count to pluralise, so the label is title-cased
    // (`Weekly`) — not a synthesised `weeklys`, and not the whole
    // `Weekly Limit Remaining` sentence either.
    expect(body).toMatch(/Weekly/);
    expect(body).not.toContain("weeklys");
    expect(body).toMatch(/resets in 3h|resets in 4h/);
    // `9d 23h`, not `9d 0h`: the two stamps are built from `Date.now()` a few
    // milliseconds apart, so the weekly one is a hair under 9×24h by the time
    // the countdown floors it. Asserting `0h` here would be a race.
    expect(body).toMatch(/resets in 8d 23h|resets in 9d 0h/);
  });

  // THE CARD'S WIDTHS ARE THE POINT OF THIS CASE. Earlier a fixed `w-72` card
  // combined with a long `whitespace-nowrap` weekly reset string crushed the
  // `Weekly` label down to 0px and collided `78%` right on top of `resets in`.
  // The card must size to fit its grid (`w-fit` + `max-w-md` overriding the
  // primitive's `max-w-xs`), print no harness prose or redundant "Limit
  // Remaining" tail, and keep every countdown on one clean line with its
  // compact local instant (`· <time>` / `· <Mon D, time>`).
  it("prints compact aligned rows with no prose, no fixed narrow width, and no collisions", async () => {
    await renderWithUsage([FIVE_H, WEEKLY]);

    fireEvent.focus(screen.getByTestId("usage-left-bar"));
    const card = await waitFor(() => {
      const node = document.querySelector('[data-slot="tooltip-content"]');
      expect(node).toBeTruthy();
      return node as HTMLElement;
    });

    // The harness's prose is not printed at all, and the name's "Limit
    // Remaining" tail is not printed EITHER — both restate what the row already
    // shows. Scoped to the ROWS on purpose: a bucket whose window is
    // unrecognisable falls back to the full name by design (see
    // `bucketWindowLabel`), so a card-wide assertion would pin the fallback out
    // of existence.
    expect(card.textContent).not.toContain("You have used some of");
    const rows = Array.from(
      card.querySelectorAll('[data-testid="usage-bucket-row"]'),
    ) as HTMLElement[];
    expect(rows).toHaveLength(2);
    for (const row of rows) {
      expect(row.textContent).not.toContain("Limit Remaining");
      const countdown = row.querySelector('[data-testid="usage-bucket-reset"]')!;
      expect(countdown.className).toContain("whitespace-nowrap");
      expect(countdown.textContent).toMatch(/^resets in .+ · /);
    }
    // The group name is still there (it is the only line that says WHOSE quota).
    expect(card.textContent).toContain("Gemini Models");

    // Auto-sized to fit the grid (never pinned to `w-72` or capped at `max-w-xs`,
    // which crushed `Weekly` and overlapped the percentage with `resets in`).
    const cardTokens = card.className.split(/\s+/);
    expect(cardTokens).toContain("w-fit");
    expect(cardTokens).toContain("max-w-md");
    expect(cardTokens).not.toContain("w-72");
    expect(cardTokens).not.toContain("max-w-xs");
  });

  // THE REGRESSION GUARD, and the reason it reads the MERGED string rather than
  // the source: `cn()` is `tailwind-merge`, which resolves same-group tokens
  // last-wins, so a wall that carries a token the row ALSO spells silently
  // deletes the row's. That shipped once — `inline-block` in the wall deleted the
  // row's `flex` (and `p-0` deleted its `px-2 py-1`), which collapsed the bar to
  // a stub and wrapped the percentage onto its own line. Reading the JSX would
  // not have caught it: both strings are correct in isolation.
  it("the compact chip keeps its own display, gap and inset after the wall merges", () => {
    seedSession("s1", "alpha", 53_760);
    useSessions.setState({ activeSessionId: "s1" });
    render(<SessionConfigBlock />);

    const chip = screen.getByTestId("context-usage-bar");
    const tokens = chip.className.split(/\s+/);
    expect(tokens).toContain("inline-flex");
    expect(tokens).not.toContain("inline-block");
    expect(tokens).toContain("gap-1");
    expect(tokens).toContain("px-1.5");
    expect(tokens).toContain("py-1");
    expect(tokens).toContain("items-center");
    expect(tokens).not.toContain("p-0");
    expect(chip.querySelector('[role="progressbar"]')).toBeNull();
  });

  // The two layout reports behind this block, pinned as structure rather than as
  // pixels: jsdom runs no layout, so a class assertion is the only honest
  // instrument here, and it is the one the repo already uses for this
  // (`SidePane.test.tsx`'s "no well, no box" case).
  it("lays the tooltip out as horizontal ROWS, the immediate limit first", async () => {
    // The weekly bucket is declared FIRST and is the healthier of the two, so
    // the ordering under test is the window's and not the balance's.
    await renderWithUsage([WEEKLY, FIVE_H]);

    fireEvent.focus(screen.getByTestId("usage-left-bar"));
    const card = await waitFor(() => {
      const node = document.querySelector('[data-slot="tooltip-content"]');
      expect(node).toBeTruthy();
      return node as HTMLElement;
    });

    // ONE ROW PER BUCKET inside a 3-column CSS Grid (`label | percent | reset`)
    // via `grid-cols-subgrid`, so every column aligns vertically across all
    // buckets with zero overlap. The tooltip primitive is `inline-flex` (a row
    // by default), so the card itself spells `flex-col` to stack header + grid.
    expect(card.className).toContain("flex-col");
    const grid = card.querySelector('[data-testid="usage-bucket-grid"]') as HTMLElement;
    expect(grid).toBeTruthy();
    expect(grid.className).toContain("grid");
    expect(grid.className).toContain("grid-cols-[auto_auto_1fr]");

    const rows = Array.from(grid.children).filter(
      (el) =>
        (el as HTMLElement).getAttribute("data-testid") === "usage-bucket-row",
    ) as HTMLElement[];
    expect(rows).toHaveLength(2);
    for (const row of rows) {
      expect(row.className).toContain("grid-cols-subgrid");
      expect(row.className).toContain("col-span-3");
      const [label, percent, reset] = Array.from(row.children) as HTMLElement[];
      expect(label).toBeTruthy();
      expect(percent!.className).toContain("tabular-nums");
      expect(percent!.className).toContain("text-right");
      expect(reset!.getAttribute("data-testid")).toBe("usage-bucket-reset");
      expect(reset!.textContent).toMatch(/^resets in /);
    }
    // Shortest window first: the 5h row precedes the weekly one, in the DOM.
    expect(rows[0]!.textContent).toContain("5 hours");
    expect(rows[1]!.textContent).toContain("Weekly");
  });

  // The bar's number is the SAME bucket as the tooltip's first row — the report
  // was that the bar drew the weekly limit while the immediate one was the
  // thing about to run out.
  it("the usage chip shows the immediate (shortest-window) bucket with no progress bar", async () => {
    await renderWithUsage([
      { ...WEEKLY, remainingFraction: 0.35 },
      { ...FIVE_H, remainingFraction: 0.81 },
    ]);

    expect(screen.getByTestId("usage-left").textContent).toBe("81%");
    const chip = screen.getByTestId("usage-left-bar");
    expect(chip.querySelector('[role="progressbar"]')).toBeNull();
    expect(chip.getAttribute("aria-label")).toContain("81% usage left");
  });

  it("a bucket with no reset stamp renders no reset line (never 'undefined')", async () => {
    await renderWithUsage([{ ...FIVE_H, resetTime: undefined }]);

    fireEvent.focus(screen.getByTestId("usage-left-bar"));
    await waitFor(() =>
      expect(document.body.textContent).toContain("Gemini Models"),
    );
    expect(document.body.textContent).not.toContain("resets in");
    expect(document.body.textContent).not.toContain("undefined");
    // The row still renders (it is the click target that refreshes), and the
    // missing stamp costs the countdown column only — the label and figure stay.
    expect(document.body.textContent).toContain("5 hours");
  });

  it("refreshes the reset countdown on tooltip open, ticks while open, and stops on close", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const clearIntervalSpy = vi.spyOn(window, "clearInterval");
    try {
      const t0 = Date.parse("2026-12-13T12:00:00Z");
      vi.setSystemTime(t0);
      // 4h 0m 30s ahead so a few ms of `shouldAdvanceTime` never crosses a minute boundary.
      const bucket = {
        ...FIVE_H,
        resetTime: new Date(t0 + 4 * HOUR + 30_000).toISOString(),
      };
      await renderWithUsage([bucket]);

      // (a) Advance 1 hour while the tooltip is closed, then open it — the
      // countdown must reflect the current clock (3h 0m), not the render-time
      // snapshot from an hour ago (4h 0m).
      act(() => {
        vi.advanceTimersByTime(HOUR);
      });
      const row = screen.getByTestId("usage-left-bar");
      fireEvent.focus(row);
      const resetNode = await waitFor(() => {
        const node = document.querySelector(
          '[data-testid="usage-bucket-reset"]',
        );
        expect(node).toBeTruthy();
        return node as HTMLElement;
      });
      expect(resetNode.textContent).toMatch(/^resets in 3h 0m · /);

      // (b) Advance 2 minutes while the tooltip stays open — the 30s interval
      // refreshes the countdown to 2h 58m.
      act(() => {
        vi.advanceTimersByTime(2 * 60_000);
      });
      expect(resetNode.textContent).toMatch(/^resets in 2h 58m · /);

      // Closing the tooltip clears the interval and stops updates.
      const clearsBeforeClose = clearIntervalSpy.mock.calls.length;
      fireEvent.blur(row);
      await waitFor(() => {
        expect(
          document.querySelector('[data-slot="tooltip-content"]'),
        ).toBeNull();
      });
      expect(clearIntervalSpy.mock.calls.length).toBeGreaterThan(
        clearsBeforeClose,
      );
    } finally {
      clearIntervalSpy.mockRestore();
      vi.useRealTimers();
    }
  });

  it("includes external harness models when allowExternalHarnesses is true alongside configOptionsOverride", () => {
    useSettings.setState({
      settings: {
        providers: [
          {
            id: "native",
            name: "Native",
            baseUrl: "https://example.invalid/v1",
            apiKey: "k",
            models: ["native-1"],
          },
        ],
        externalHarnesses: [
          {
            id: "antigravity",
            name: "Antigravity",
            command: "agy",
            args: ["acp"],
            enabled: true,
            models: ["gemini-4-neon"],
          },
        ],
      },
    } as never);
    useModelCatalog.setState({
      models: [
        {
          id: "native-1",
          provider: "native",
          contextWindow: 128000,
          supportsThinking: false,
          thinkingLevels: [],
          supportsTools: true,
          selectable: true,
        },
        {
          id: "gemini-4-neon",
          provider: "antigravity",
          contextWindow: 128000,
          supportsThinking: true,
          thinkingLevels: ["low", "high"],
          supportsTools: true,
          selectable: true,
        },
      ],
    });

    const override = [
      {
        id: "model",
        category: "model",
        name: "Model",
        type: "select" as const,
        currentValue: "native/native-1",
        options: [],
      },
    ];

    // Default (restricted workspace): external harness model excluded.
    const { rerender } = render(
      <SessionConfigBlock
        sessionId="sp-1"
        configOptionsOverride={override}
        onSetConfigOption={vi.fn(async () => {})}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /Model/i }));
    expect(screen.queryByText("gemini-4-neon")).toBeNull();
    fireEvent.keyDown(document, { key: "Escape" });

    // Opt-in (Space "New Session" / Scratchpad): external harness model included.
    rerender(
      <SessionConfigBlock
        sessionId="sp-1"
        configOptionsOverride={override}
        onSetConfigOption={vi.fn(async () => {})}
        allowExternalHarnesses={true}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /Model/i }));
    expect(screen.getByText("gemini-4-neon")).toBeTruthy();
  });
});
