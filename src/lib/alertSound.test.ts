import { beforeEach, describe, expect, it, vi } from "vitest";
import { alertSoundUrl, ALERT_SOUND_FILES, playAlertCue } from "./alertSound";

/**
 * The Attention alert's cue player (ADR 0133): the app plays the clip itself,
 * because the notification server was told to be quiet and the alert fires only
 * while the window is unfocused — a silent banner is invisible by construction.
 *
 * Two rules this file pins, both of which a "helpful" refactor breaks:
 *
 * 1. **No clamping.** `system`, `none`, `""` and any hand-edited id (`"Pop"`,
 *    `"pop "`, `"bell"`) have NO entry in `ALERT_SOUND_FILES`, and "absent" IS
 *    the rule: play nothing, do not fail the load, do not silently substitute
 *    `pop`. A backend reads `settings.json` verbatim and a hand-edited file is a
 *    real producer, so the map is a lookup and never a validator.
 * 2. **The preview and the real cue are the same file.** The values are the
 *    exact `/sounds/*.mp3` paths `public/sounds/` serves, byte-for-byte — the
 *    Settings preview plays what an actual alert will play, and that claim is
 *    only honest while the strings match.
 *
 * `playAlertCue` takes the element `factory` as an argument rather than reading
 * a module-level mock: the assertions are about WHICH url is asked for and that
 * a rejected `play()` cannot escape, and neither needs a decoder.
 */

/** A fake `<audio>` element whose `play()` resolves (the happy path). */
const makeElement = (play = vi.fn().mockResolvedValue(undefined)) => ({
  play,
});

describe("ALERT_SOUND_FILES — the playable presets", () => {
  it("every documented id resolves to its shipped asset", () => {
    expect(ALERT_SOUND_FILES.pop).toBe("/sounds/pop.mp3");
    expect(ALERT_SOUND_FILES.chime).toBe("/sounds/chime.mp3");
    expect(ALERT_SOUND_FILES.mention).toBe("/sounds/mention.mp3");
    expect(ALERT_SOUND_FILES.alert).toBe("/sounds/alert.mp3");
  });

  it("`system` and `none` are ABSENT from the map — absent IS the no-clamping rule", () => {
    // Not mapped to a file, not mapped to `undefined` explicitly: they are simply
    // not keys, which is what makes `alertSoundUrl` return `undefined` for them
    // through the same lookup that rejects a typo.
    expect(Object.keys(ALERT_SOUND_FILES)).toEqual(["pop", "chime", "mention", "alert"]);
    expect(ALERT_SOUND_FILES).not.toHaveProperty("system");
    expect(ALERT_SOUND_FILES).not.toHaveProperty("none");
  });
});

describe("alertSoundUrl — the lookup, verbatim", () => {
  it("returns the exact path for a playable id", () => {
    expect(alertSoundUrl("pop")).toBe("/sounds/pop.mp3");
    expect(alertSoundUrl("chime")).toBe("/sounds/chime.mp3");
    expect(alertSoundUrl("alert")).toBe("/sounds/alert.mp3");
  });

  it.each([
    ["system", "the OS sound is the notification server's job, not ours"],
    ["none", "an explicit silence"],
    ["", "an empty string a hand-edited file can hold"],
    ["Pop", "the wrong case — no lower-casing, no substitution"],
    ["pop ", "a trailing space — no trimming"],
    ["bell", "an id nobody shipped a clip for"],
    ["../../etc/passwd", "a path is never assembled from the id"],
  ])("yields undefined for %s (%s)", (id) => {
    expect(alertSoundUrl(id)).toBeUndefined();
  });

  // `Object.prototype` keys are NOT shipped clips, and they are reachable: the id
  // is read VERBATIM from `settings.json` (D3 — no validation anywhere on the
  // path), so `{"attentionAlertSound": "constructor"}` is a value a hand-edited
  // file really can hold. A bare `MAP[id]` answers with the inherited function,
  // which is truthy — so `playAlertCue` would hand `new Audio(...)` the string
  // `"function Object() { [native code] }"` AND, worse, `GeneralSection`'s
  // `alertSoundUrl(...) === undefined` test would ENABLE the Preview button and
  // label it `Play preview` for a preset that has no sound at all. That is the
  // one thing this module's own header promises it never does: the button's
  // enabled state and "pressing it does nothing" must never disagree.
  it.each(["constructor", "toString", "valueOf", "hasOwnProperty", "__proto__"])(
    "yields undefined for the inherited Object.prototype key %r",
    (id) => {
      expect(alertSoundUrl(id)).toBeUndefined();
    },
  );

  it("does not treat an inherited key as playable in playAlertCue", () => {
    const factory = vi.fn();
    playAlertCue("constructor", factory as never);
    expect(factory).not.toHaveBeenCalled();
  });
});

describe("playAlertCue — fire-and-forget, and never a reason to disturb the chat", () => {
  let factory: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    factory = vi.fn().mockImplementation(() => makeElement());
  });

  it("asks the factory for exactly one element at the preset's own path", () => {
    playAlertCue("chime", factory as never);
    expect(factory).toHaveBeenCalledTimes(1);
    expect(factory).toHaveBeenCalledWith("/sounds/chime.mp3");
  });

  it("calls play() on the element it was handed", () => {
    const el = makeElement();
    playAlertCue("pop", vi.fn().mockReturnValue(el) as never);
    expect(el.play).toHaveBeenCalledTimes(1);
  });

  it.each(["system", "none", "", "Pop", "bell"])(
    "touches no Audio at all for %s — the uncalled factory is the pin",
    (id) => {
      playAlertCue(id, factory as never);
      expect(factory).not.toHaveBeenCalled();
    },
  );

  it("a rejected play() is logged at debug and swallowed, not thrown out of playAlertCue", async () => {
    // The realistic failure: a platform that refuses playback with no gesture,
    // or a missing asset. A cue is cosmetic; a rejection escaping here would
    // surface inside the Tauri event callback that calls this.
    const play = vi.fn().mockRejectedValue(new Error("playback refused"));
    const spy = vi.spyOn(console, "debug").mockImplementation(() => {});
    try {
      expect(() =>
        playAlertCue("pop", vi.fn().mockReturnValue({ play }) as never),
      ).not.toThrow();
      // Drain the microtask the rejection settles on, so the rejection is
      // handled INSIDE the case that manufactured it: left pending, vitest
      // prints it in the next case's output, and a log line nobody owns reads
      // like a new failure in a file that passed.
      await Promise.resolve();
      expect(spy).toHaveBeenCalledTimes(1);
      expect(spy.mock.calls[0][1]).toBeInstanceOf(Error);
    } finally {
      spy.mockRestore();
    }
  });

  it("a play() that returns undefined (a bare mock) is not treated as a rejection", () => {
    // `HTMLAudioElement.play()` returns a promise in every engine the app ships
    // on, but a test double that returns `undefined` must not make the
    // implementation reach for `.catch` on `undefined` and throw.
    const play = vi.fn().mockReturnValue(undefined);
    expect(() =>
      playAlertCue("alert", vi.fn().mockReturnValue({ play }) as never),
    ).not.toThrow();
  });

  it("returns void: no promise for a call site to await", () => {
    // The fire-and-forget rule is a SIGNATURE claim, not a style one — an
    // `await` at the listener would let a stalled decoder hold up the handler.
    expect(playAlertCue("pop", factory as never)).toBeUndefined();
  });
});
