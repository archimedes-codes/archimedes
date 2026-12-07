import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetStores } from "../test/resetStores";
import { useScratchpad } from "./scratchpad";
import { useSessions } from "./sessions";
import type { SessionInfo } from "../lib/tauri";

const mockStart = vi.fn();
const mockSendPrompt = vi.fn();

vi.mock("../lib/tauri", async () => {
  const actual =
    await vi.importActual<typeof import("../lib/tauri")>("../lib/tauri");
  return {
    ...actual,
    scratchpadStartSession: (...args: unknown[]) => mockStart(...args),
    sendPrompt: (...args: unknown[]) => mockSendPrompt(...args),
  };
});

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeSession(sessionId: string, cwd: string): SessionInfo {
  return {
    sessionId,
    cwd,
    capabilities: { loadSession: true },
    configOptions: [],
    archived: false,
  };
}

describe("useScratchpad", () => {
  beforeEach(() => {
    resetStores();
    mockStart.mockReset();
    mockSendPrompt.mockReset();
  });

  afterEach(() => {
    resetStores();
  });

  it("tracks startingBySpace independently across overlapping starts for two Spaces", async () => {
    const startA = deferred<SessionInfo>();
    const startB = deferred<SessionInfo>();
    mockStart.mockImplementation((spacePath: string) =>
      spacePath === "/space-a" ? startA.promise : startB.promise,
    );

    const pA = useScratchpad.getState().ensureSession("/space-a");
    const pB = useScratchpad.getState().ensureSession("/space-b");

    expect(useScratchpad.getState().startingBySpace["/space-a"]).toBe(true);
    expect(useScratchpad.getState().startingBySpace["/space-b"]).toBe(true);

    // Space B resolves first — Space A must remain starting.
    const infoB = makeSession("sp-b", "/space-b");
    startB.resolve(infoB);
    expect(await pB).toEqual(infoB);

    expect(useScratchpad.getState().startingBySpace["/space-b"]).toBeUndefined();
    expect(useScratchpad.getState().startingBySpace["/space-a"]).toBe(true);
    expect(useScratchpad.getState().sessionsBySpace["/space-b"]).toEqual(infoB);
    expect(useScratchpad.getState().sessionsBySpace["/space-a"]).toBeUndefined();

    // Now Space A resolves.
    const infoA = makeSession("sp-a", "/space-a");
    startA.resolve(infoA);
    expect(await pA).toEqual(infoA);

    expect(useScratchpad.getState().startingBySpace["/space-a"]).toBeUndefined();
    expect(useScratchpad.getState().sessionsBySpace["/space-a"]).toEqual(infoA);
  });

  it("deduplicates concurrent ensureSession calls for the same Space", async () => {
    const startA = deferred<SessionInfo>();
    mockStart.mockReturnValueOnce(startA.promise);

    const p1 = useScratchpad.getState().ensureSession("/space-a");
    const p2 = useScratchpad.getState().ensureSession("/space-a");

    expect(mockStart).toHaveBeenCalledTimes(1);

    const infoA = makeSession("sp-a", "/space-a");
    startA.resolve(infoA);

    const [r1, r2] = await Promise.all([p1, p2]);
    expect(r1).toEqual(infoA);
    expect(r2).toEqual(infoA);
    expect(useScratchpad.getState().startingBySpace["/space-a"]).toBeUndefined();
  });

  it("forwards optional images to addUserMessage and sendPrompt including image-only sends", async () => {
    const info = makeSession("sp-img", "/space-a");
    mockStart.mockResolvedValue(info);
    mockSendPrompt.mockResolvedValue("end_turn");

    const img = {
      name: "shot.png",
      mimeType: "image/png",
      sizeBytes: 42,
      data: "AAAA",
    };

    await useScratchpad.getState().sendPrompt("/space-a", "", [img]);

    expect(mockSendPrompt).toHaveBeenCalledWith("sp-img", "", [img]);
    const msgs = useSessions.getState().messages["sp-img"] ?? [];
    expect(msgs).toHaveLength(1);
    expect(msgs[0]).toMatchObject({ kind: "user", text: "", images: [img] });
  });
});
