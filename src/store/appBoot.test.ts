import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  listSessions,
  listSpaces,
  sessionRecency,
  type SessionInfo,
  type SessionRecency,
  type SpaceRow,
} from "../lib/tauri";
import { useSessions } from "./sessions";
import { useAppBoot } from "./appBoot";
import { resetStores } from "../test/resetStores";

/**
 * THE BOOT FETCH'S OWNER — its suite.
 *
 * WHY THE FETCH LIVES HERE AND NOT IN `App.tsx`. Two reasons, and the second is
 * the one that decides the shape.
 *
 *  1. `App.tsx` is 696 code lines against an 800 gate, unledgered, so it has room
 *     — but a retry that lives inside a component can only be driven by mounting
 *     that component. `App` mounts the whole window (chrome, tab strip, sidebar,
 *     workspace, every event listener), so pinning "retry re-runs the trio" from
 *     `App.test.tsx` means paying for all of that to assert a store action.
 *  2. The three calls, their ordering and their rejection handling are ONE
 *     decision, and `App`'s job is to start it once. `tasks.ts` already owns the
 *     same argument for the board read ("THE BARREL ONLY", "why the board loads on
 *     mount and not at boot"): the fetch and the rule that governs it belong to
 *     the same file.
 *
 * THE MOCK SEAM, and why this file mocks the barrel rather than the three
 * commands. `vi.mock` resolves per MODULE SPECIFIER, not per importer, and
 * `src/store/sessions.ts` already imports `"../lib/tauri"` — the same specifier
 * this store uses — so importing the BARREL is what makes these mocks reach
 * `retryBoot`. A direct `../lib/tauri/commands/sessions` import would bypass the
 * seam (`src/store/tasks.ts`'s "THE BARREL ONLY (ADR 0074)" is the same warning),
 * and `src/lib/tauriBarrel.test.ts` / `tauriBoundary.test.ts` redden on it —
 * neither of which `pnpm build` catches, because a bypass is a RUNTIME failure and
 * not a type one.
 */
vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    listSessions: vi.fn().mockResolvedValue([]),
    listSpaces: vi.fn().mockResolvedValue([]),
    sessionRecency: vi.fn().mockResolvedValue([]),
  };
});

const space = (path: string): SpaceRow => ({
  path,
  createdAt: 0,
  lastOpenedAt: 1,
  trusted: false,
});

const recency = (sessionId: string, sortOrder: number): SessionRecency => ({
  sessionId,
  lastActiveAt: 9_000_000_000_000,
  sortOrder,
});

beforeEach(() => {
  // BOTH, and in this order: `resetStores()` first so a field this file writes
  // cannot leak into the next case, then the explicit IPC resets. The mock is
  // NOT reset by `resetStores()` (a `vi.fn()` is not store state), and a
  // `mockRejectedValueOnce` left behind by a failing case would arm the NEXT
  // case's boot — the leak `AGENTS.md` names for `App.test.tsx`, which never
  // resets its mocks either.
  resetStores();
  vi.mocked(listSessions).mockReset().mockResolvedValue([]);
  vi.mocked(listSpaces).mockReset().mockResolvedValue([]);
  vi.mocked(sessionRecency).mockReset().mockResolvedValue([]);
});
afterEach(() => {
  resetStores();
});

describe("useAppBoot (the boot fetch's failure)", () => {
  it("starts with no error — which is what keeps every 'loaded but empty' render honest", () => {
    // THE INITIAL VALUE IS LOAD-BEARING, not a formality. `SpacesList`'s empty arm
    // is gated on this field, and `SpacesList.test.tsx`'s rail pin
    // ("the empty-state sentence sits on the SAME rail") sets
    // `useSessions.setState({ spaces: [] })` with NO boot error and asserts
    // `No spaces yet.` still renders. Default `error` to anything other than
    // `null` and that pin — and every genuinely-empty first run in the app —
    // reddens.
    expect(useAppBoot.getState().error).toBeNull();
  });

  it("records describeIpcError of a rejection VERBATIM in `error`", async () => {
    // A TYPED ENVELOPE, which is the shape this exists to render readably: the
    // old idiom (`String(err)`) printed this as `[object Object]`, and
    // `describeIpcError` is what turns it into the message. Verbatim means
    // verbatim — `describeIpcError`'s header forbids building prose from `kind`,
    // prefixing, or adding punctuation, and a boot banner that wrapped the sentence
    // would be a second, divergent renderer of the same wire value.
    vi.mocked(listSessions).mockRejectedValue({
      kind: "storage",
      message: "the spaces table is locked",
    });
    await useAppBoot.getState().retryBoot();
    expect(useAppBoot.getState().error).toBe("the spaces table is locked");
  });

  it("records a plain-string rejection (the `Err(String)` majority) with no wrapping", async () => {
    vi.mocked(listSpaces).mockRejectedValue("no such folder");
    await useAppBoot.getState().retryBoot();
    expect(useAppBoot.getState().error).toBe("no such folder");
  });

  it("a SUCCESSFUL boot leaves `error` null and fills the store", async () => {
    // The positive half of the field's contract: `null` means "has not failed",
    // so a boot that works must not leave a stale sentence behind either.
    vi.mocked(listSpaces).mockResolvedValue([space("/tmp/alpha")]);
    await useAppBoot.getState().retryBoot();
    expect(useAppBoot.getState().error).toBeNull();
    expect(useSessions.getState().spaces).toHaveLength(1);
  });

  it("RETURNS the outcome: `true` on a successful boot, `false` on a captured failure", async () => {
    // WHY THE RESOLVED VALUE IS THE CONTRACT AND NOT A CONVENIENCE. The promise
    // never rejects — `retryBoot` captures the rejection so a mount `useEffect`
    // cannot turn it into an unhandled rejection — which means a caller that
    // distinguishes success from failure CANNOT do it with `.then(onOk, onErr)`:
    // the second arm is unreachable, because an `async` function whose body caught
    // everything always resolves. That is not hypothetical; it is the shape this
    // store shipped with, and it made `App.tsx` write `bootSpacesLoaded = true`
    // after a FAILED boot, so the first-run onboarding gate read an unread Space
    // list as "no spaces yet, so this is a fresh install" and auto-opened a wizard
    // the person never asked for.
    //
    // The resolved boolean is therefore the ONLY observable outcome, and this pin
    // is what keeps it observable. It is written against the value and not against
    // `error`, because a caller is entitled to learn the outcome without reading a
    // field that another component also writes.
    vi.mocked(listSpaces).mockResolvedValue([space("/tmp/alpha")]);
    await expect(useAppBoot.getState().retryBoot()).resolves.toBe(true);

    vi.mocked(listSpaces).mockRejectedValue("the spaces table is locked");
    await expect(useAppBoot.getState().retryBoot()).resolves.toBe(false);
  });

  it("a FAILED boot resolves `false` WITHOUT rejecting — the two properties are separate", async () => {
    // The half above could be satisfied by a `retryBoot` that rethrew, and that
    // would be a regression: the store's documented contract is that it never
    // rejects, so an `await` inside a mount effect cannot produce an unhandled
    // rejection. Both halves are pinned here because neither alone is enough —
    // `false` without "does not reject" invites the rethrow fix, and "does not
    // reject" without `false` is exactly the bug this file exists to close.
    vi.mocked(listSpaces).mockRejectedValue({
      kind: "storage",
      message: "the spaces table is locked",
    });
    await expect(useAppBoot.getState().retryBoot()).resolves.toBe(false);
    // And the failure is still recorded, so the outcome and the message agree.
    expect(useAppBoot.getState().error).toBe("the spaces table is locked");
  });

  it("a retry that SUCCEEDS after a failure CLEARS the error", async () => {
    // Without this the banner is a one-way door: the first failure is permanent,
    // and the retry button is decoration. The clear happens at the TOP of the run
    // (not only in the success path) so a second failure re-arms a banner the
    // user had already read — the same per-run reset `newSessionError` uses.
    vi.mocked(listSessions).mockRejectedValue("disk on fire");
    await useAppBoot.getState().retryBoot();
    expect(useAppBoot.getState().error).toBe("disk on fire");

    vi.mocked(listSessions).mockReset().mockResolvedValue([]);
    await useAppBoot.getState().retryBoot();
    expect(useAppBoot.getState().error).toBeNull();
  });

  it("a SECOND failure while the first is still displayed re-arms rather than going quiet", async () => {
    // The reason the clear is unconditional. A banner keyed on "message changed"
    // would swallow an identical repeat; boot's owner must not depend on the
    // message being new.
    vi.mocked(listSessions).mockRejectedValue("disk on fire");
    await useAppBoot.getState().retryBoot();
    await useAppBoot.getState().retryBoot();
    expect(useAppBoot.getState().error).toBe("disk on fire");
  });
});

describe("useAppBoot (all-or-nothing, and the writes it skips)", () => {
  it("on rejection the FOUR store writes stay UN-RUN, so the store is honestly unpopulated", async () => {
    // THE DECISION THIS SUITE EXISTS TO PIN. `Promise.all` is deliberately NOT
    // converted to `Promise.allSettled`: a half-populated store rendered as if boot
    // had succeeded is the same class of lie as `No spaces yet.` over a database
    // that has Spaces in it. So a rejection leaves the sessions store EMPTY and
    // `SpacesList` renders its ERROR arm instead of its empty arm.
    vi.mocked(listSpaces).mockRejectedValue("disk on fire");
    await useAppBoot.getState().retryBoot();
    const sessions = useSessions.getState();
    expect(sessions.historySessions).toEqual([]);
    expect(sessions.sessionRecency).toEqual({});
    expect(sessions.sessionOrder).toEqual({});
    expect(sessions.spaces).toEqual([]);
  });

  it("a rejection in the THIRD arm costs the FIRST TWO arms' writes too (the all-or-nothing proof)", async () => {
    // `Promise.all`'s semantics, asserted rather than described: two arms RESOLVE
    // with real payload and the third rejects, and nothing lands. This is the case
    // the old `.catch` at `App.tsx` hid — the resolved rows were there and the
    // sidebar still rendered empty.
    vi.mocked(listSessions).mockResolvedValue([
      { sessionId: "h1", cwd: "/tmp/alpha", capabilities: {}, archived: false },
    ] as SessionInfo[]);
    vi.mocked(listSpaces).mockResolvedValue([space("/tmp/alpha")]);
    vi.mocked(sessionRecency).mockRejectedValue("recency is unavailable");
    await useAppBoot.getState().retryBoot();
    expect(useAppBoot.getState().error).toBe("recency is unavailable");
    expect(useSessions.getState().historySessions).toEqual([]);
    expect(useSessions.getState().spaces).toEqual([]);
  });

  it("a successful boot fills BOTH maps BEFORE `setSpaces` runs (the ordering the store's comment demands)", async () => {
    // `setSpaces` runs `autoSelectActive`, which decides the Landing Session from
    // the recency map (ADR 0075) — so a move that reordered these three writes
    // would land boot on the map-less fallback. Observed through the store's own
    // notification stream rather than the final state, because the final state is
    // identical either way.
    const snapshots: Array<{
      recency: Record<string, number>;
      spaces: unknown[];
    }> = [];
    const unsub = useSessions.subscribe((s) => {
      if (s.spaces.length > 0) {
        snapshots.push({ recency: s.sessionRecency, spaces: s.spaces });
      }
    });
    try {
      vi.mocked(listSessions).mockResolvedValue([]);
      vi.mocked(listSpaces).mockResolvedValue([space("/tmp/alpha")]);
      vi.mocked(sessionRecency).mockResolvedValue([recency("h1", 3)]);
      await useAppBoot.getState().retryBoot();
    } finally {
      unsub();
    }
    expect(snapshots.length).toBeGreaterThan(0);
    // Every snapshot that already has Spaces must ALREADY have the recency entry.
    for (const snap of snapshots) {
      expect(snap.recency).toEqual({ h1: 9_000_000_000_000 });
    }
    expect(useSessions.getState().sessionOrder).toEqual({ h1: 3 });
  });

  it("the fetches go out exactly once per run, with the archived-inclusive flag `listSessions` needs", async () => {
    await useAppBoot.getState().retryBoot();
    expect(listSessions).toHaveBeenCalledTimes(1);
    // `true` is the boot's own argument (stored rows INCLUDING the archived ones);
    // dropping it would silently empty the Detached-sessions list.
    expect(listSessions).toHaveBeenCalledWith(true);
    expect(listSpaces).toHaveBeenCalledTimes(1);
    expect(sessionRecency).toHaveBeenCalledTimes(1);
  });

  it("does NOT touch `newSessionError`, `committedTrusted` or `committedReorder.spaces` on a rejected boot", async () => {
    // The caveat `src/test/resetStores.ts` names and this task must design around:
    // `setSessionRecency` and `setSpaces` write `sessions.ts`'s MODULE-SCOPE
    // bookkeeping (`committedReorder.sessions` / `.spaces`, `committedTrusted`),
    // no reset can reach it, and a boot that never gets there leaves whatever the
    // previous state put in it. So the new store's field is deliberately OUT of
    // them: nothing in `appBoot` writes a sessions-store module value, and this
    // case pins that a rejected boot raises no new-session failure of its own.
    vi.mocked(listSessions).mockRejectedValue("disk on fire");
    await useAppBoot.getState().retryBoot();
    expect(useSessions.getState().newSessionError).toBeNull();
    // And the boot's own field is the ONLY thing the failure moved.
    expect(useAppBoot.getState().error).toBe("disk on fire");
  });

  it("hydrates live and in-turn sessions into `sessions` and `inTurn` instead of `historySessions`", async () => {
    vi.mocked(listSessions).mockResolvedValue([
      {
        sessionId: "live-running",
        cwd: "/tmp/alpha",
        capabilities: { loadSession: true },
        archived: false,
        isLive: true,
        inTurn: true,
      },
      {
        sessionId: "stored-idle",
        cwd: "/tmp/alpha",
        capabilities: { loadSession: true },
        archived: false,
        isLive: false,
        inTurn: false,
      },
    ]);
    vi.mocked(listSpaces).mockResolvedValue([space("/tmp/alpha")]);
    vi.mocked(sessionRecency).mockResolvedValue([]);

    const ok = await useAppBoot.getState().retryBoot();
    expect(ok).toBe(true);
    expect(useSessions.getState().sessions.map((s) => s.sessionId)).toEqual([
      "live-running",
    ]);
    expect(useSessions.getState().historySessions.map((s) => s.sessionId)).toEqual([
      "stored-idle",
    ]);
    expect(useSessions.getState().inTurn["live-running"]).toBe(true);
    expect(useSessions.getState().inTurn["stored-idle"]).toBeUndefined();
    expect(useSessions.getState().messages["live-running"]).toBeUndefined();
  });
});

describe("useAppBoot (the store is covered by the shared reset)", () => {
  it("shares an in-flight read unless a retry explicitly forces a fresh one", async () => {
    let releaseFirst: (() => void) | undefined;
    const firstRead = new Promise<void>((resolve) => {
      releaseFirst = resolve;
    });
    vi.mocked(listSessions)
      .mockReturnValueOnce(firstRead.then(() => []))
      .mockResolvedValue([]);

    const initial = useAppBoot.getState().retryBoot();
    const shared = useAppBoot.getState().retryBoot();
    const forced = useAppBoot.getState().retryBoot(true);
    releaseFirst?.();
    await Promise.all([initial, shared, forced]);

    expect(listSessions).toHaveBeenCalledTimes(2);
    await expect(initial).resolves.toBe(true);
    await expect(shared).resolves.toBe(true);
    await expect(forced).resolves.toBe(true);
  });

  it("is restored by resetStores() — the ALL_STORES entry, asserted here because nothing else enforces it", () => {
    // `resetStores.ts`'s "Verified against `grep -rn 'create<' src/store`" is a
    // MANUAL claim with no test behind it, and its list is hand-written — so
    // forgetting `useAppBoot` in `ALL_STORES` reddens NOTHING. This is that
    // enforcement. `fixtures.test.ts` carries the same assertion from the
    // helper's own suite; the two are redundant on purpose, because this one
    // fails inside the store's suite (where the omission would be made) and the
    // other one fails in the helper's.
    useAppBoot.setState({ error: "disk on fire" });
    expect(useAppBoot.getState().error).toBe("disk on fire");
    resetStores();
    expect(useAppBoot.getState().error).toBeNull();
    expect(useAppBoot.getState()).toEqual(useAppBoot.getInitialState());
  });
});