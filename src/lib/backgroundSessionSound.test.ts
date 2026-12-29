import { describe, expect, it } from "vitest";
import {
  resolveViewedSessionId,
  shouldPlayBackgroundSound,
  type ViewedSessionContext,
} from "./backgroundSessionSound";

function baseCtx(
  overrides: Partial<ViewedSessionContext> = {},
): ViewedSessionContext {
  return {
    appMode: "spaces",
    view: "workspace",
    onboardingOpen: false,
    activeSessionId: "s-active",
    activeSpacePath: "/space/a",
    scratchpadSessionsBySpace: {
      "/space/a": { sessionId: "sp-a" },
      "/space/b": { sessionId: "sp-b" },
    },
    chatScratchpadOpen: false,
    chatScratchpadSessionId: "chat-sp",
    activeChatSessionId: "chat-1",
    ...overrides,
  };
}

describe("resolveViewedSessionId", () => {
  it("returns activeSessionId in coding workspace view", () => {
    expect(resolveViewedSessionId(baseCtx())).toBe("s-active");
  });

  it("returns the active Space's scratchpad session in scratchpad view", () => {
    expect(resolveViewedSessionId(baseCtx({ view: "scratchpad" }))).toBe(
      "sp-a",
    );
    expect(
      resolveViewedSessionId(
        baseCtx({ view: "scratchpad", activeSpacePath: "/space/b" }),
      ),
    ).toBe("sp-b");
    expect(
      resolveViewedSessionId(
        baseCtx({ view: "scratchpad", activeSpacePath: null }),
      ),
    ).toBeNull();
  });

  it("returns null on non-session coding tabs (board, workflows, settings) and during onboarding", () => {
    expect(resolveViewedSessionId(baseCtx({ view: "board" }))).toBeNull();
    expect(resolveViewedSessionId(baseCtx({ view: "workflows" }))).toBeNull();
    expect(resolveViewedSessionId(baseCtx({ view: "settings" }))).toBeNull();
    expect(
      resolveViewedSessionId(baseCtx({ onboardingOpen: true })),
    ).toBeNull();
  });

  it("returns the active chat or chat-scratchpad session in chat mode, and null when Settings hides it", () => {
    expect(resolveViewedSessionId(baseCtx({ appMode: "chat" }))).toBe("chat-1");
    expect(
      resolveViewedSessionId(
        baseCtx({ appMode: "chat", chatScratchpadOpen: true }),
      ),
    ).toBe("chat-sp");
    expect(
      resolveViewedSessionId(baseCtx({ appMode: "chat", view: "settings" })),
    ).toBeNull();
  });
});

describe("shouldPlayBackgroundSound", () => {
  it("plays for a finished turn or question in a non-active session while focused", () => {
    expect(
      shouldPlayBackgroundSound({
        enabled: true,
        windowFocused: true,
        viewedSessionId: "s-active",
        events: [{ kind: "finished", sessionId: "s-other" }],
      }),
    ).toBe(true);

    expect(
      shouldPlayBackgroundSound({
        enabled: true,
        windowFocused: true,
        viewedSessionId: "s-active",
        events: [{ kind: "question", sessionId: "s-other" }],
      }),
    ).toBe(true);
  });

  it("plays for any session when viewing a non-session tab (viewedSessionId === null)", () => {
    expect(
      shouldPlayBackgroundSound({
        enabled: true,
        windowFocused: true,
        viewedSessionId: null,
        events: [{ kind: "finished", sessionId: "s-active" }],
      }),
    ).toBe(true);
  });

  it("stays quiet for the session the user is actively viewing", () => {
    expect(
      shouldPlayBackgroundSound({
        enabled: true,
        windowFocused: true,
        viewedSessionId: "s-active",
        events: [{ kind: "finished", sessionId: "s-active" }],
      }),
    ).toBe(false);
  });

  it("stays quiet when attention alerts are disabled or the window is unfocused", () => {
    expect(
      shouldPlayBackgroundSound({
        enabled: false,
        windowFocused: true,
        viewedSessionId: "s-active",
        events: [{ kind: "finished", sessionId: "s-other" }],
      }),
    ).toBe(false);

    expect(
      shouldPlayBackgroundSound({
        enabled: true,
        windowFocused: false,
        viewedSessionId: "s-active",
        events: [{ kind: "finished", sessionId: "s-other" }],
      }),
    ).toBe(false);
  });

  it("stays quiet when there are no events", () => {
    expect(
      shouldPlayBackgroundSound({
        enabled: true,
        windowFocused: true,
        viewedSessionId: "s-active",
        events: [],
      }),
    ).toBe(false);
  });
});
