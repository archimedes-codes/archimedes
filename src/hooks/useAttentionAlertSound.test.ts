import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, render } from "@testing-library/react";
import { createElement, type ReactElement } from "react";
import { listenAttentionAlertSound } from "../lib/tauri";
import { playAlertCue } from "../lib/alertSound";
import { useAttentionAlertSound } from "./useAttentionAlertSound";
import { useRemoteTarget } from "../store/remoteTarget";

/**
 * The APP-SCOPED Attention-alert cue listener, tested through the hook that owns
 * it (the `useAttentionAlertClick.test.ts` host pattern: the hook needs a mounted
 * component for its effect to attach). The host renders nothing — this hook takes
 * no argument and returns nothing, so there is no committed value to assert and
 * every case drives the callback the hook handed to the registration mock, which
 * IS what the webview invokes per `attention-alert-sound` event. (The host is
 * built with `createElement` rather than JSX because this file is `.ts`, the same
 * choice its sibling makes.)
 *
 * `playAlertCue` is mocked at its own module (`lib/alertSound.ts`, imported by
 * path — it is NOT in the barrel, per the `attentionFocusSignal.ts` precedent),
 * which keeps the assertion where the hook's real claim lives: THE ID TRAVELS
 * UNCHANGED. What the browser does with it is `alertSound.test.ts`'s business.
 *
 * MOCKS THE BARREL BY PATH, which is what moves
 * `src/lib/tauriBarrel.test.ts`'s mocker census (that file counts them; the
 * number moves in the commit that adds this file).
 */
vi.mock("../lib/tauri", async () => {
  // The `importActual` seam (AGENTS.md): this factory spreads the real barrel,
  // so any export NOT listed here resolves to the REAL wrapper, which reaches
  // `invoke`/`listen` and rejects in jsdom (`window.__TAURI_INTERNALS__` is
  // undefined). `listenAttentionAlertSound` is the one wrapper this hook touches.
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    listenAttentionAlertSound: vi.fn().mockResolvedValue(() => {}),
  };
});

// Mocked at its own module rather than through the barrel: `lib/alertSound.ts` is
// deliberately NOT a barrel export, and the hook's only claim about it is that
// the id arrives unchanged — which a spy states directly.
vi.mock("../lib/alertSound", () => ({
  alertSoundUrl: vi.fn((id: string) =>
    id === "pop" || id === "chime" || id === "alert"
      ? `/sounds/${id}.mp3`
      : undefined,
  ),
  playAlertCue: vi.fn(),
}));

/** The host: a component that renders nothing and exists only so the hook's
 *  effect has a mount. Module-level and STABLE, because `rerender` must be handed
 *  the SAME component type — a fresh anonymous type would unmount the host and
 *  the registration count would move for the wrong reason. */
function Host(): ReactElement | null {
  useAttentionAlertSound();
  return null;
}

function renderHost() {
  return render(createElement(Host));
}

/** The last callback the hook registered (the mock's call list is cleared per
 *  case, so this is the live mount's registration). */
function soundCallback(): (payload: { sound: string }) => void {
  const calls = vi.mocked(listenAttentionAlertSound).mock.calls;
  expect(calls.length).toBeGreaterThan(0);
  return calls[calls.length - 1][0];
}

beforeEach(() => {
  useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
  vi.mocked(listenAttentionAlertSound).mockClear();
  vi.mocked(listenAttentionAlertSound).mockResolvedValue(() => {});
  vi.mocked(playAlertCue).mockClear();
});

describe("useAttentionAlertSound (the app-scoped attention-alert cue listener)", () => {
  it("does not register a listener while Remote", () => {
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: "dev-1", name: "Workstation" },
    });
    renderHost();
    expect(listenAttentionAlertSound).not.toHaveBeenCalled();
  });

  it("registers once per mount", () => {
    renderHost();
    expect(listenAttentionAlertSound).toHaveBeenCalledTimes(1);
  });

  it("awaits the pending registration and unlistens on unmount (the StrictMode double-mount shape)", async () => {
    const unlisten = vi.fn();
    vi.mocked(listenAttentionAlertSound).mockResolvedValue(unlisten);
    const { unmount } = renderHost();

    // `listen()` is async, so the cleanup must await the pending registration
    // before unlistening: React StrictMode re-runs the effect in dev, and a
    // stale listener that never gets unregistered plays every cue twice.
    await act(async () => {
      unmount();
      await Promise.resolve();
    });
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("plays the payload's id verbatim", () => {
    renderHost();

    act(() => {
      soundCallback()({ sound: "chime" });
    });
    expect(playAlertCue).toHaveBeenCalledTimes(1);
    expect(playAlertCue).toHaveBeenCalledWith("chime");
  });

  it('hands "PoP" to playAlertCue UNCHANGED — no trim, no case fold, no clamp', () => {
    // ADR 0133's no-clamping rule at the hook's edge: the id is verbatim from
    // `settings.json`, and the MISS in `ALERT_SOUND_FILES` is the only thing that
    // decides silence. A `.toLowerCase()` here would make `"Pop"` play `pop.mp3`
    // — a substitution the backend never asked for and the setting never claims.
    renderHost();

    act(() => {
      soundCallback()({ sound: "PoP" });
    });
    expect(playAlertCue).toHaveBeenCalledTimes(1);
    expect(playAlertCue).toHaveBeenCalledWith("PoP");
  });

  it.each(["system", "none", "", "bell"])(
    "passes %s straight through (the lookup, not this hook, owns silence)",
    (sound) => {
      renderHost();
      act(() => {
        soundCallback()({ sound });
      });
      expect(playAlertCue).toHaveBeenCalledWith(sound);
    },
  );

  it("registers exactly once across re-renders it never reads a store for", () => {
    // The mount-independence claim, pinned as a registration count: the hook
    // subscribes to NO store, so nothing re-runs its effect. A settings read
    // here would re-register mid-session, and a re-registration is how a cue
    // gets doubled (the old listener still live) or dropped (the new one not yet
    // registered) around a delivery.
    const { rerender } = renderHost();
    rerender(createElement(Host));
    rerender(createElement(Host));
    expect(listenAttentionAlertSound).toHaveBeenCalledTimes(1);
  });
});
