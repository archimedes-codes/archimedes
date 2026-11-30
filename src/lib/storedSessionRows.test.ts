import { describe, expect, it } from "vitest";

import {
  mergeArchivedRowLists,
  splitStoredRows,
} from "./storedSessionRows";
import type { SessionInfo } from "./tauri";

/**
 * `src/lib/storedSessionRows.ts` — the two readings of a `list_sessions` snapshot
 * (ADR 0113's mirror sibling of the module).
 *
 * ## Why the split lives in a module and not inline in the store
 *
 * `sessions.ts` is ledgered at its exact code-line count in
 * `scripts/file-size-baseline.txt` and the ratchet refuses a baselined file gaining
 * even one, so the second reading of the snapshot could not have been added beside the
 * first. That is the shape `AGENTS.md` prescribes anyway (the default move is to
 * extract), and the subject boundary is real: "what does a `list_sessions` snapshot
 * mean for the two stored lists" is one question with two answers, and the store keeps
 * the part that is about the store — which fields to write, and when.
 *
 * ## Why these two functions are worth their own file
 *
 * They differ on ONE id and the difference is a silently un-archived Session.
 * `splitStoredRows` drops live ids from both lists; `mergeArchivedRowLists` refuses to
 * remove an id the store already holds. A caller that picks the wrong one compiles,
 * runs green for every ordinary row, and breaks only on the sticky live+archived pair —
 * so both are pinned here against the SAME fixture, where the difference is the
 * assertion and not a paragraph of prose.
 *
 * Pure functions over plain arrays: no store, no IPC, no mocks.
 */

/** A stored row. `capabilities: {}` is required on the wire type, so a fixture
 *  that omitted it would type-check only behind a cast. */
function row(sessionId: string, over: Partial<SessionInfo> = {}): SessionInfo {
  return { sessionId, cwd: "/w/alpha", capabilities: {}, archived: false, ...over };
}

const live = row("s-live");
const archived = row("s-arch", { archived: true });
const stored = row("s-stored");

describe("splitStoredRows — the boot split", () => {
  it("partitions by the archived flag and puts a live id in NEITHER list", () => {
    const out = splitStoredRows([live], [live, archived, stored]);
    expect(out.historySessions.map((s) => s.sessionId)).toEqual(["s-stored"]);
    expect(out.archivedSessions.map((s) => s.sessionId)).toEqual(["s-arch"]);
  });

  it("keeps the snapshot's order in both lists", () => {
    // The Archived section sorts by recency itself (`archivedInSpace`), but the
    // History list renders in input order, which since ADR 0075 IS the database's
    // manual order — a `sort()` here would present a manual arrangement shuffled.
    const out = splitStoredRows([], [
      row("b", { archived: true }),
      row("a", { archived: true }),
      row("z"),
      row("y"),
    ]);
    expect(out.archivedSessions.map((s) => s.sessionId)).toEqual(["b", "a"]);
    expect(out.historySessions.map((s) => s.sessionId)).toEqual(["z", "y"]);
  });

  it("reads the FLAG and not the live list to decide the archived arm", () => {
    // A stored row the snapshot flags is archived even though nothing is live at all,
    // and a live row the snapshot does NOT flag is not. The flag is the only input the
    // partition looks at; the live list only removes ids from the output.
    const out = splitStoredRows([row("s-live")], [row("s-live", { archived: true })]);
    expect(out.archivedSessions).toEqual([]);
    expect(out.historySessions).toEqual([]);
    expect(splitStoredRows([], [archived]).archivedSessions).toEqual([archived]);
  });
});

describe("mergeArchivedRowLists — the mid-run merge (ADR 0124's sidebar refresh)", () => {
  /** The sticky state `resumeSession` leaves behind: the id is LIVE and it is in
   *  `archivedSessions`, deliberately, because the Archived view filters live ids out
   *  at render time so the row shows once, in its Space group. */
  const sticky = {
    historySessions: [stored],
    archivedSessions: [archived],
  };
  /** The snapshot for that same world: the row is live, so the LIVE copy carries no
   *  flag, and `splitStoredRows`'s live-id filter is what erases it. */
  const snapshot = [
    { ...archived, archived: false },
    row("s-new", { archived: true }),
    stored,
  ];

  it("KEEPS a sticky live+archived entry the snapshot would drop", () => {
    // THE PIN. Drive both readings over the same store state and the same snapshot:
    // the boot split erases the sticky entry, the merge keeps it. That contrast is the
    // whole reason the refresh cannot call the boot setter — and the erasure is what
    // silently un-archives on the next close, because `handleSessionClosed`'s sticky
    // guard reads `isArchived` off this list.
    const liveRow = { ...archived, archived: false };
    const boot = splitStoredRows([liveRow], [liveRow, stored]);
    expect(boot.archivedSessions).toEqual([]);

    const merged = mergeArchivedRowLists(sticky, [liveRow], snapshot);
    expect(merged.archivedSessions.map((s) => s.sessionId)).toEqual([
      "s-arch",
      "s-new",
    ]);
  });

  it("APPENDS a newly-archived row and preserves the store's order", () => {
    const merged = mergeArchivedRowLists(
      { historySessions: [], archivedSessions: [archived] },
      [],
      [row("s-new", { archived: true }), archived],
    );
    // The store's row first (its order is what the section renders), then the arrival.
    expect(merged.archivedSessions.map((s) => s.sessionId)).toEqual([
      "s-arch",
      "s-new",
    ]);
  });

  it("never duplicates an id the store already holds", () => {
    // The snapshot repeats the sticky row (it is flagged archived in the database and
    // it is the same row). A second entry is a duplicate sidebar row.
    const merged = mergeArchivedRowLists(sticky, [], [archived, archived]);
    expect(merged.archivedSessions.map((s) => s.sessionId)).toEqual(["s-arch"]);
  });

  it("never duplicates an id the SNAPSHOT repeats within itself", () => {
    // The case above is already-held, so `held` catches it before the loop. This one
    // arrives fresh: an id the store does NOT hold that the snapshot names TWICE. A
    // `held` built once from the store and never grown while appending cannot see the
    // second copy, and both land — a duplicate sidebar row for a Session the database
    // has one row for. `list_sessions` selects from `sessions`, whose `id` is a
    // `TEXT PRIMARY KEY`, so no caller can produce this today; the pin is on the
    // function's own promise, which the docblock states outright.
    const merged = mergeArchivedRowLists(
      { historySessions: [], archivedSessions: [] },
      [],
      [archived, archived],
    );
    expect(merged.archivedSessions.map((s) => s.sessionId)).toEqual(["s-arch"]);
  });

  it("still REPLACES `historySessions` from the snapshot — only the archived arm grows", () => {
    // Which arm is NOT about append-only. A stored row the database dropped leaves the
    // History list, because the snapshot is the authority there. A row the store holds
    // that the snapshot omits from the ARCHIVED arm is the one that survives — see the
    // doc's cost note.
    const merged = mergeArchivedRowLists(
      { historySessions: [stored, row("s-gone")], archivedSessions: [archived] },
      [],
      [archived],
    );
    expect(merged.historySessions.map((s) => s.sessionId)).toEqual([]);
    expect(merged.archivedSessions.map((s) => s.sessionId)).toEqual(["s-arch"]);
  });

  it("drops a live id from `historySessions` (a row in two lists is a duplicate row)", () => {
    // The live-id filter survives on the arm that needs it. A resumed Session is live
    // and the snapshot still lists it as stored; leaving it here puts the same row in
    // the Space group AND the History list.
    const merged = mergeArchivedRowLists(
      { historySessions: [], archivedSessions: [] },
      [live],
      [live, stored],
    );
    expect(merged.historySessions.map((s) => s.sessionId)).toEqual(["s-stored"]);
    expect(merged.archivedSessions).toEqual([]);
  });

  it("holds the store's row REFERENCE for an id the snapshot repeats", () => {
    // The store's copy is the one that carries the fields the snapshot's row may lack
    // (the run's `costUsd` that `handleSessionClosed` filed, a recovered `title`).
    // Replacing it with the snapshot's row would drop them, so the merge must not even
    // construct a new object for an id it already holds.
    const held = { ...archived, costUsd: 1.25 };
    const merged = mergeArchivedRowLists(
      { historySessions: [], archivedSessions: [held] },
      [],
      [{ ...archived, costUsd: null }],
    );
    expect(merged.archivedSessions[0]).toBe(held);
    expect(merged.archivedSessions[0]?.costUsd).toBe(1.25);
  });

  it("is a no-op on an EMPTY snapshot (a read that knows nothing removes nothing)", () => {
    // The merge must not be able to empty the Archived section. `list_sessions(true)`
    // omits archived rows only when called WITHOUT the flag, and a caller that made
    // that mistake would otherwise wipe the section this exists to fill.
    const merged = mergeArchivedRowLists(sticky, [], []);
    expect(merged.archivedSessions).toEqual([archived]);
  });
});
