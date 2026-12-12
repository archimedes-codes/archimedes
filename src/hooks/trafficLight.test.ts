import { describe, expect, it } from "vitest";
import {
  resolveTrafficLight,
  TRAFFIC_LIGHT_BG_CLASS,
  type TrafficLightIndicator,
} from "./trafficLight";

/**
 * THE TWO-COLOUR MODEL. The indicator is `"working"` (green) or `"attention"`
 * (blue) — there is no third state, and in particular no `"action"`: the app
 * used to carry an orange `action` dot, which was both redundant and
 * load-bearing-as-a-lie.
 *
 * WHY ORANGE WAS REMOVED, measured rather than asserted: `bg/text/border-warning`
 * sits at 54 sites across 26 files (`grep -rnE '\b(bg|text|border)-warning\b' src
 * --include=*.ts --include=*.tsx`, tests and `src/styles/` excluded) carrying
 * context pressure, error banners, the todo `◉`, stalled sessions and mail
 * phishing warnings. A dot meaning "a person is needed" was one more reading
 * bolted onto an already-overloaded hue.
 *
 * WHY PRECEDENCE SURVIVES THE COLLAPSE. Collapsing to two colours does NOT mean
 * the inputs are symmetric — see the gate test below, which is the reason.
 */
describe("resolveTrafficLight — the two-colour model", () => {
  it("returns null when nothing is happening", () => {
    expect(
      resolveTrafficLight({
        actionNeeded: false,
        working: false,
        hasNotification: false,
      }),
    ).toBeNull();
  });

  it("reports working (green) for an actively running turn with nothing waiting", () => {
    expect(
      resolveTrafficLight({
        actionNeeded: false,
        working: true,
        hasNotification: false,
      }),
    ).toBe("working");
  });

  it("reports attention (blue) for a person needed and for something that happened", () => {
    expect(
      resolveTrafficLight({
        actionNeeded: true,
        working: false,
        hasNotification: false,
      }),
    ).toBe("attention");

    expect(
      resolveTrafficLight({
        actionNeeded: false,
        working: false,
        hasNotification: true,
      }),
    ).toBe("attention");
  });

  /**
   * THE HAZARD THIS FILE EXISTS FOR. A gate is held INSIDE a tool execution, so
   * `inTurn` is still `true` while a permission prompt waits on the user —
   * `src/store/sessions.ts`'s Stop-button docblock states it ("a gate is held
   * INSIDE a tool execution, so `inTurn` is set") and both indicator hooks' own
   * fixtures set `inTurn: true` alongside a pending prompt.
   *
   * So a two-colour merge that let green win would render a pending `rm -rf`
   * approval as an ordinary working dot: the app would be BLOCKED and painted as
   * if it were busy. "Attention" outranks "working" for exactly this reason.
   */
  it("lets attention outrank working, because a gate is held inside the turn", () => {
    expect(
      resolveTrafficLight({
        actionNeeded: true,
        working: true,
        hasNotification: false,
      }),
    ).toBe("attention");

    expect(
      resolveTrafficLight({
        actionNeeded: true,
        working: true,
        hasNotification: true,
      }),
    ).toBe("attention");
  });

  /**
   * THE OTHER DIRECTION, and why it is the opposite answer: a session that
   * finished while you were away is a PASSIVE fact, and it must not mask a
   * session that is actively running RIGHT NOW. Both can be true of one Space
   * (one session finished, another is mid-turn), and green is the truer reading.
   */
  it("lets working outrank a passive notification", () => {
    expect(
      resolveTrafficLight({
        actionNeeded: false,
        working: true,
        hasNotification: true,
      }),
    ).toBe("working");
  });

  it("has exactly two states, and no 'action'", () => {
    // The class map is the whole vocabulary: a new key here IS a new colour, so
    // pinning its keys is what stops a third state coming back by accident.
    expect(Object.keys(TRAFFIC_LIGHT_BG_CLASS).sort()).toEqual([
      "attention",
      "working",
    ]);

    const everyState: TrafficLightIndicator[] = ["working", "attention"];
    for (const actionNeeded of [false, true]) {
      for (const working of [false, true]) {
        for (const hasNotification of [false, true]) {
          const resolved = resolveTrafficLight({
            actionNeeded,
            working,
            hasNotification,
          });
          if (resolved !== null) {
            expect(everyState).toContain(resolved);
            expect(resolved).not.toBe("action");
          }
        }
      }
    }
  });
});

describe("TRAFFIC_LIGHT_BG_CLASS — the dot's own tokens", () => {
  it("paints working green and attention on the DEDICATED attention token", () => {
    expect(TRAFFIC_LIGHT_BG_CLASS.working).toBe("bg-success");
    expect(TRAFFIC_LIGHT_BG_CLASS.attention).toBe("bg-attention");
  });

  /**
   * The dot must NOT borrow a syntax token. `bg-icon-blue` is the token that
   * paints markdown LINKS (`AgentMarkdown.tsx`) and diff `@@` hunk headers
   * (`DiffBlock.tsx`), so "click this link" and "this needs your eyes" were the
   * same hue — and a link is not a status. `--color-attention` is the dot's own
   * role now, so the two can be re-hued independently.
   */
  it("never borrows icon-blue, the syntax-highlight token", () => {
    for (const [state, cls] of Object.entries(TRAFFIC_LIGHT_BG_CLASS)) {
      expect(cls, `dot state "${state}"`).not.toContain("icon-blue");
      expect(cls).toMatch(/^bg-/);
    }
  });
});