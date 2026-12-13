import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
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

function catalogModel(id: string, provider = CATALOG): ModelDto {
  return {
    id,
    provider,
    contextWindow: 128_000,
    supportsThinking: false,
    thinkingLevels: [],
    supportsTools: true,
    selectable: true,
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
  it("with no sessionId prop, reads the ACTIVE session (SidePane's call site, unchanged)", () => {
    seedSession("s1", "alpha", 64_000);
    useSessions.setState({ activeSessionId: "s1" });
    render(<SessionConfigBlock />);
    // The trigger shows the ACTIVE session's model…
    expect(
      (screen.getByRole("button", { name: "Model" }).textContent ?? ""),
    ).toContain("alpha");
    // …and the context bar is the ACTIVE session's percentage (64000/128000 = 50).
    expect(
      screen.getByRole("progressbar", { name: "Context used" }).getAttribute(
        "aria-valuenow",
      ),
    ).toBe("50");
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
    expect(
      screen.getByRole("progressbar", { name: "Context used" }).getAttribute(
        "aria-valuenow",
      ),
    ).toBe("10");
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
    expect(
      screen.getByRole("progressbar", { name: "Context used" }).getAttribute(
        "aria-valuenow",
      ),
    ).toBe("0");
  });

  it("an unknown sessionId renders the disabled Model stub (no config to write)", () => {
    seedSession("other", "beta", 115_200);
    useSessions.setState({ activeSessionId: "other" });
    render(<SessionConfigBlock sessionId={"ghost"} />);
    const model = screen.getByRole("button", { name: "Model" });
    expect(model.hasAttribute("disabled")).toBe(true);
    // The ACTIVE session's context bar does NOT leak in as a substitute — the
    // whole block keys off ONE id, not one line each.
    expect(
      screen.getByRole("progressbar", { name: "Context used" }).getAttribute(
        "aria-valuenow",
      ),
    ).toBe("0");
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

describe("SessionConfigBlock — the whole bar row is the tooltip trigger", () => {
  it("opens the token counts from the TRACK, not only from the percentage", async () => {
    seedSession("s1", "alpha", 53_760);
    useSessions.setState({ activeSessionId: "s1" });
    render(<SessionConfigBlock />);

    const row = await screen.findByTestId("context-usage-bar");
    expect(row.tagName).toBe("BUTTON");
    const track = row.querySelector(
      '[role="progressbar"][aria-label="Context used"]',
    ) as HTMLElement;
    expect(track.parentElement).toBe(row);
    // The number is still the label's text, and still carries the ramp colour.
    const label = screen.getByTestId("context-usage");
    expect(label.textContent).toBe("42%");
    expect(label.className).toContain("text-success");

    // CLOSED at rest — the counts are not inline.
    expect(document.body.textContent).not.toContain("53,760");
    // `focus` on the TRACK is the pointer's stand-in: this Radix version opens
    // the trigger from focus, and focus on a child bubbles to the trigger.
    fireEvent.focus(track);
    expect(document.body.textContent).toContain("53,760 / 128,000 tokens");
  });

  it("the usage-left row is a trigger too, and names WHEN each bucket resets", async () => {
    await renderWithUsage([FIVE_H, WEEKLY]);

    const row = screen.getByTestId("usage-left-bar");
    expect(row.tagName).toBe("BUTTON");
    expect(row.getAttribute("aria-label")).toContain("81% usage left");
    // The number still reads as before (the most constraining bucket, rounded).
    expect(screen.getByTestId("usage-left").textContent).toBe("81%");

    expect(document.body.textContent).not.toContain("resets in");
    fireEvent.focus(row);
    const body = await waitFor(() => {
      const text = document.body.textContent ?? "";
      expect(text).toContain("Gemini Models");
      return text;
    });
    // BOTH buckets, each with its own countdown — the 5h one in hours, the
    // weekly one in days. This is the half the user asked for.
    expect(body).toMatch(/Five Hour Limit Remaining: 81%/);
    expect(body).toMatch(/resets in 3h|resets in 4h/);
    expect(body).toMatch(/Weekly Limit Remaining: 95%/);
    // `9d 23h`, not `9d 0h`: the two stamps are built from `Date.now()` a few
    // milliseconds apart, so the weekly one is a hair under 9×24h by the time
    // the countdown floors it. Asserting `0h` here would be a race.
    expect(body).toMatch(/resets in 8d 23h|resets in 9d 0h/);
  });

  it("a bucket with no reset stamp renders no reset line (never 'undefined')", async () => {
    await renderWithUsage([{ ...FIVE_H, resetTime: undefined }]);

    fireEvent.focus(screen.getByTestId("usage-left-bar"));
    await waitFor(() =>
      expect(document.body.textContent).toContain("Gemini Models"),
    );
    expect(document.body.textContent).not.toContain("resets in");
    expect(document.body.textContent).not.toContain("undefined");
    // The refresh affordance survives (the row is still a click target).
    expect(document.body.textContent).toContain("Click to refresh");
  });
});
