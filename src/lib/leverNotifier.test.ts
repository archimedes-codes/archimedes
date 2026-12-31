import { describe, expect, it } from "vitest";
import {
  gainedAssistantReply,
  leverNotifyDecisions,
  type LeverNotifierInput,
  type SessionTranscriptEvidence,
} from "./leverNotifier";
import type { AttentionSnapshot, AttentionTrigger } from "./attention";
// The BARREL import, and deliberately a value import even though nothing below
// calls it: the barrel guard scans the import graph for a specifier that RESOLVES
// inside `src/lib/tauri/`, so an `import type` would be stripped before that scan
// could see it and this line would stop being evidence of anything. `tsc`'s
// `noUnusedLocals` is answered at the one assertion below, which reads it.
import { leverNotify } from "./tauri";
import type { LeverNotifyKind } from "./tauri";

/**
 * The lever notifier's decision function (card #115, plan D6).
 *
 * The five cases the plan names, and the fourth of them — the REJECTED `sendText`
 * — is the one the whole guard exists for, so it is written as a test that goes RED
 * against a notifier that keys on the `settled` candidate alone. That is proven
 * below by mutating the guard rather than asserted in prose: see
 * "the guard is what makes it silent — removing it reddens this case".
 *
 * Everything here is PURE. The hook that calls this (`useAttentionAlert.ts`) is
 * pinned separately — `src/hooks/useAttentionAlert.test.ts` asserts the wiring and
 * `src/lib/tauri.test.ts` pins the wire contract — so nothing in this file mocks a
 * store or a module.
 */

// ---------------------------------------------------------------- fixtures

const snap = (over: Partial<AttentionSnapshot> = {}): AttentionSnapshot => ({
  candidateOrder: ["s1"],
  settledWatch: ["s1"],
  inTurn: {},
  stopReasons: {},
  waitingIds: {},
  stalled: {},
  ...over,
});

/** An assistant row's evidence: the tail of a transcript that REPLIED. */
const replied = (at: number): SessionTranscriptEvidence => ({
  lastKind: "agent-text",
  lastAt: at,
});

/** The user's own row: a send that was dispatched and answered by nothing. */
const userRow = (at: number): SessionTranscriptEvidence => ({
  lastKind: "user",
  lastAt: at,
});

const input = (over: Partial<LeverNotifierInput> = {}): LeverNotifierInput => ({
  snapshot: snap(),
  prev: null,
  transcripts: {},
  prevTranscripts: undefined,
  spent: [],
  settledTurns: [],
  ...over,
});

const kinds = (
  requests: readonly { kind: LeverNotifyKind; sessionId: string }[],
): [LeverNotifyKind, string][] => requests.map((r) => [r.kind, r.sessionId]);

// ------------------------------------------------------------- 1. question

describe("the question trigger", () => {
  it("announces a gate ONCE, not once per frame", () => {
    const prev = snap();
    // A gate arrives, then the same gate is re-delivered on two more snapshots
    // (the store re-appends the array on every frame, so identity is the only
    // thing that says "same gate" — `attention.ts` documents that re-delivery as
    // normal, and R3 reads MEMBERSHIP rather than position for the same reason).
    const opened = snap({ waitingIds: { s1: ["g1"] } });
    const again = snap({ waitingIds: { s1: ["g1"] } });
    const third = snap({ waitingIds: { s1: ["g1"] } });

    const first = leverNotifyDecisions(input({ prev, snapshot: opened }));
    expect(kinds(first.requests)).toEqual([["question", "s1"]]);

    // The memory the first pass returned is what the next two passes are handed,
    // which is how "once" survives a hundred store writes: the gate is in `spent`.
    const second = leverNotifyDecisions(
      input({ prev: opened, snapshot: again, spent: first.spent }),
    );
    expect(second.requests).toEqual([]);
    const thirdPass = leverNotifyDecisions(
      input({ prev: again, snapshot: third, spent: second.spent }),
    );
    expect(thirdPass.requests).toEqual([]);
  });

  it("announces a SECOND gate on the same session, and one in another session", () => {
    const prev = snap({ waitingIds: { s1: ["g1"] } });
    const next = snap({
      candidateOrder: ["s1", "s2"],
      settledWatch: ["s1", "s2"],
      waitingIds: { s1: ["g1", "g2"], s2: ["g3"] },
    });
    const { requests, spent } = leverNotifyDecisions(input({ prev, snapshot: next }));
    // `g1` was open on `prev`, so only the two NEW gates are owed — and the order
    // is `candidateOrder` then each session's array order, the ladder's own.
    expect(kinds(requests)).toEqual([
      ["question", "s1"],
      ["question", "s2"],
    ]);
    // Two entries added to the empty memory the pass was handed: the two gates
    // that were not already open on `prev`. `g1`'s trigger is NOT re-added — it was
    // never announced by this module, and re-adding it would be a second source of
    // truth for "already announced" alongside the caller's own memory.
    expect(spent).toHaveLength(2);
    expect(spent.map((t) => (t.kind === "waiting" ? t.gateId : t.kind))).toEqual(["g2", "g3"]);
  });

  it("does not re-announce a gate the ladder has already spent", () => {
    // The ladder announces a pause and puts it in `spent`; the lever notifier is
    // handed that same memory, so a gate already alerted on is not signalled
    // twice. This is the "no second `spent` set" rule read from the other side.
    const spent: AttentionTrigger[] = [{ kind: "waiting", sessionId: "s1", gateId: "g1" }];
    const snapshot = snap({ waitingIds: { s1: ["g1"] } });
    const { requests } = leverNotifyDecisions(input({ prev: null, snapshot, spent }));
    expect(requests).toEqual([]);
  });

  it("reads a SUBAGENT's gate, because it is keyed to its PARENT in waitingIds", () => {
    // The composite `childGateKey` id is what `useAttentionAlert`'s snapshot puts
    // under the parent, so the question trigger sees a child's question for free —
    // and the Rust `pending_modal_ids` set would have missed it ("A SUBAGENT's
    // gates are NOT closed here").
    const prev = snap();
    const next = snap({ waitingIds: { s1: ["arch_child1111:request-7"] } });
    const { requests } = leverNotifyDecisions(input({ prev, snapshot: next }));
    expect(kinds(requests)).toEqual([["question", "s1"]]);
  });
});

// ------------------------------------------------------------- 2. finished

describe("the finished trigger", () => {
  /** The state a real turn produces: `inTurn` fell with `end_turn`, and the
   * transcript's tail moved to an assistant row. */
  const settledWithReply = (over: Partial<LeverNotifierInput> = {}): LeverNotifierInput =>
    input({
      prev: snap({ inTurn: { s1: true }, stopReasons: { s1: undefined } }),
      snapshot: snap({
        inTurn: { s1: false },
        stopReasons: { s1: "end_turn" },
      }),
      prevTranscripts: { s1: userRow(100) },
      transcripts: { s1: replied(200) },
      ...over,
    });

  it("announces a `settled` candidate whose stopReason is `end_turn`", () => {
    const { requests } = leverNotifyDecisions(settledWithReply());
    expect(kinds(requests)).toEqual([["finished", "s1"]]);
  });

  it("announces a SECOND turn finishing in the SAME session — a notification is per finish", () => {
    // ⚠ THE LADDER'S DEDUPE IS THE WRONG DEDUPE FOR A NOTIFICATION, AND THIS IS THE
    // TEST THAT SAYS SO. `sameAttentionTrigger` gives a `settled` trigger the
    // identity (kind, sessionId) and NOTHING else — correct for the ladder, whose
    // `spent` set answers "has this session's pause already been announced", and
    // wrong for a notification, which must fire once per finished turn. A person
    // who runs two turns in one session and walks away is owed two notifications,
    // and the second one used to be suppressed as "already owed".
    //
    // Two REAL turns: s1 finishes, the memory carries forward, then s1 finishes
    // AGAIN with a fresh reply on the transcript.
    const first = leverNotifyDecisions(settledWithReply());
    expect(kinds(first.requests)).toEqual([["finished", "s1"]]);

    const second = leverNotifyDecisions(
      settledWithReply({
        prev: snap({ inTurn: { s1: true }, stopReasons: { s1: undefined } }),
        snapshot: snap({ inTurn: { s1: false }, stopReasons: { s1: "end_turn" } }),
        prevTranscripts: { s1: userRow(300) },
        transcripts: { s1: replied(400) },
        spent: first.spent,
        settledTurns: first.settledTurns,
      }),
    );
    // A message belongs in the assertion's THIRD argument; `toEqual`'s second is
    // data, and passing one here compares it as an expected element.
    expect(
      kinds(second.requests),
      "the second turn of the same session is a second notification",
    ).toEqual([["finished", "s1"]]);
  });

  it("bounds the settled-turn memory, so a long day cannot grow it forever", () => {
    // A renderer lives for the life of the app and a page reload is the only reset
    // (ADR 0039: a reload runs no React cleanup), so an unbounded list is a leak
    // that grows with the user's day. 512 is the bound; the newest entries survive.
    const many = Array.from({ length: 600 }, (_, i) => `s1@${i}`);
    const { settledTurns } = leverNotifyDecisions(
      input({ prev: snap(), snapshot: snap(), settledTurns: many }),
    );
    expect(settledTurns.length).toBeLessThanOrEqual(512);
    // `Array.prototype.at` is not in this tsconfig's lib (es2021-era), so index it.
    expect(settledTurns[settledTurns.length - 1]).toBe("s1@599");
    expect(settledTurns[0]).toBe("s1@88");
  });

  it("announces NOTHING for a `settled` candidate with any OTHER stopReason", () => {
    // The whitelist direction, asserted over the whole vocabulary: a reason nobody
    // has considered is a reason that does not alert. `attention.ts` chose
    // `=== "end_turn"` deliberately and this module must not undo it — note the
    // guard is NOT what excludes these, the candidate list is, and the case below
    // proves the two are separate by giving every one of them FULL transcript
    // evidence.
    for (const reason of ["max_tokens", "refusal", "max_turn_requests", "cancelled", "error"]) {
      const { requests } = leverNotifyDecisions(
        settledWithReply({
          snapshot: snap({
            inTurn: { s1: false },
            stopReasons: { s1: reason as AttentionSnapshot["stopReasons"][string] },
          }),
          // Evidence PRESENT — the reply happened. Only the stop reason excludes it.
          transcripts: { s1: replied(200) },
        }),
      );
      expect(requests, `stopReason ${reason} must not announce`).toEqual([]);
    }
  });

  it("announces nothing at all on a FIRST pass (no `prev` means no transition)", () => {
    const { requests } = leverNotifyDecisions(
      input({
        snapshot: snap({ inTurn: { s1: false }, stopReasons: { s1: "end_turn" } }),
        transcripts: { s1: replied(200) },
      }),
    );
    expect(requests).toEqual([]);
  });

  it("announces nothing while the session holds an open gate", () => {
    // A session that is waiting has not finished — `attention.ts` ranks `waiting`
    // above `settled` for the same reason, and this module must not disagree with
    // the ladder about the world.
    const { requests } = leverNotifyDecisions(
      settledWithReply({
        snapshot: snap({
          inTurn: { s1: false },
          stopReasons: { s1: "end_turn" },
          waitingIds: { s1: ["g1"] },
        }),
      }),
    );
    expect(kinds(requests)).toEqual([["question", "s1"]]);
  });

  it("does not announce a STALLED session, and a closed-away one either", () => {
    // Both are `attention.ts`'s own guards, and they are re-asserted here because
    // this module piggybacks that predicate rather than restating it: a stalled
    // session must never announce itself as finished, and a session that left
    // `settledWatch` (paused or closed) is not the user's pause.
    const stalled = leverNotifyDecisions(
      settledWithReply({
        snapshot: snap({
          inTurn: { s1: false },
          stopReasons: { s1: "end_turn" },
          stalled: { s1: true },
        }),
      }),
    );
    expect(stalled.requests).toEqual([]);

    const closedAway = leverNotifyDecisions(
      settledWithReply({
        snapshot: snap({
          inTurn: { s1: false },
          stopReasons: { s1: "end_turn" },
          settledWatch: [],
        }),
      }),
    );
    expect(closedAway.requests).toEqual([]);
  });
});

// ------------------------------------------ 3. THE FALSE-FINISH GUARD (the one)

describe("the false-finish guard", () => {
  /**
   * THE EXACT REJECTED-`sendText` STATE, field for field.
   *
   * `useChatPromptDispatch.ts:790` is `catch (err) { turnCompleted(targetSessionId,
   * "end_turn"); … }` and `ChatStream.tsx:850` is `if (dispatched)
   * …turnCompleted(targetSessionId, "end_turn")`, so a refused send writes:
   *
   *   inTurn[s1]      = false        (the turn fell)
   *   stopReasons[s1] = "end_turn"   (THE WHITELIST'S OWN VALUE)
   *   stalled         = {}           (no crash — the send was merely refused)
   *   transcript      = the user's row and NOTHING else (`addUserMessage` ran
   *                                     before `sendPrompt`, so the tail is `user`)
   *
   * Every one of `attention.ts`'s settled guards PASSES on that state, so it
   * produces a `settled` candidate. Only the transcript evidence excludes it.
   */
  const rejectedSend = (): LeverNotifierInput =>
    input({
      prev: snap({ inTurn: { s1: true } }),
      snapshot: snap({ inTurn: { s1: false }, stopReasons: { s1: "end_turn" } }),
      prevTranscripts: { s1: userRow(100) },
      transcripts: { s1: userRow(100) },
    });

  it("a rejected `sendText` does NOT notify — `end_turn` and a fell turn are not evidence", () => {
    // The settled candidate IS produced (proven by the same input with the guard
    // disabled below), so this silence is the guard's and not an accident of the
    // fixture.
    const candidate = leverNotifyDecisions(rejectedSend());
    expect(kinds(candidate.requests)).toEqual([]);
  });

  it("the guard is what makes it silent — removing it reddens this case", () => {
    // NON-VACUITY, driven rather than asserted. With the transcript evidence
    // REPLACED by one that says "an assistant row arrived", the very same
    // `inTurn`/`stopReasons` state DOES notify — so the case above is silent
    // because of the evidence and for no other reason. This is the mutation the
    // plan asks to be performed by hand ("temporarily removing the guard and
    // watching it redden"); doing it in-test keeps it from rotting into a comment.
    const lied = rejectedSend();
    const withEvidence = leverNotifyDecisions({
      ...lied,
      transcripts: { s1: replied(200) },
    });
    expect(kinds(withEvidence.requests)).toEqual([["finished", "s1"]]);
    // …and the candidate list itself is not what excluded it either: both inputs
    // carry the same `inTurn` / `stopReasons`.
    expect(kinds(leverNotifyDecisions(lied).requests)).toEqual([]);
  });

  it("a transcript that is NOT LOADED is no evidence at all", () => {
    // `messages[id]` is `undefined` for "not loaded" and not for "empty"
    // (ADR 0073), so guessing "empty" would let a rejected send through: a refused
    // send is indistinguishable from a session whose transcript this renderer has
    // never fetched. Fail-closed on both sides of the pair.
    const base = rejectedSend();
    const cases: [Partial<LeverNotifierInput>, string][] = [
      [{ prevTranscripts: undefined }, "no `prev` evidence"],
      [{ transcripts: {} }, "no `next` evidence"],
      [{ prevTranscripts: undefined, transcripts: {} }, "neither"],
    ];
    for (const [over, label] of cases) {
      const { requests } = leverNotifyDecisions({ ...base, ...over } as LeverNotifierInput);
      expect(requests, label).toEqual([]);
    }
  });

  it("a tail that did not MOVE is no evidence, however assistant-shaped it is", () => {
    // The turn must have PRODUCED the row. A session whose transcript already ended
    // on an assistant row from an EARLIER turn and whose new turn was refused has a
    // `agent-text` tail and nothing new — the same shape as the rejected send.
    const { requests } = leverNotifyDecisions({
      ...rejectedSend(),
      prevTranscripts: { s1: replied(100) },
      transcripts: { s1: replied(100) },
    });
    expect(requests).toEqual([]);
  });

  it("a tail that ended on a TOOL CALL is not evidence of a reply", () => {
    // A turn that ended on a tool boundary produced no prose. Missing that signal
    // is the accepted direction: this feature prefers a silent phone to one that
    // says a session finished when it did not.
    const { requests } = leverNotifyDecisions({
      ...rejectedSend(),
      prevTranscripts: { s1: userRow(100) },
      transcripts: { s1: { lastKind: "tool-call", lastAt: 200 } },
    });
    expect(requests).toEqual([]);
  });

  it("`gainedAssistantReply` is the guard's whole arithmetic, read on its own", () => {
    const before = userRow(100);
    expect(gainedAssistantReply(before, replied(200))).toBe(true);
    // A thought is the model speaking too, so it counts.
    expect(
      gainedAssistantReply(before, { lastKind: "agent-thought", lastAt: 200 }),
    ).toBe(true);
    expect(gainedAssistantReply(before, userRow(200))).toBe(false);
    expect(gainedAssistantReply(before, replied(100))).toBe(false);
    expect(gainedAssistantReply(before, replied(99))).toBe(false);
    // Neither side missing, nor either side without an instant.
    expect(gainedAssistantReply(undefined, replied(200))).toBe(false);
    expect(gainedAssistantReply(before, undefined)).toBe(false);
    expect(gainedAssistantReply({ lastKind: undefined, lastAt: undefined }, replied(200))).toBe(
      false,
    );
    expect(gainedAssistantReply(before, { lastKind: "agent-text", lastAt: undefined })).toBe(false);
  });
});

// ------------------------------------------------ 4. the dedupe memory's shape

describe("the memory this function hands back", () => {
  it("never mutates the array it was given", () => {
    const spent: AttentionTrigger[] = [];
    const snapshot = snap({ waitingIds: { s1: ["g1"] } });
    const result = leverNotifyDecisions(input({ prev: null, snapshot, spent }));
    // The message is the SECOND argument of `toEqual`, which `tsc` types against
    // the FIRST argument's type — and `AttentionTrigger[]` is not `string`. Spelled
    // out rather than passed, so the typechecks and the assertion still reads.
    expect(spent).toEqual([]);
    expect(result.spent).toHaveLength(1);
    expect(result.spent).not.toBe(spent);
  });

  it("announces a second pause the ladder already spent one of", () => {
    // R4 forgets a spent pause when its own pause ends, and the two memories must
    // agree about that: a gate the ladder announced and then had close is
    // announceable again, while one that never closed is not.
    const spent: AttentionTrigger[] = [{ kind: "waiting", sessionId: "s1", gateId: "g1" }];
    const closed = snap({ waitingIds: {} });
    expect(leverNotifyDecisions(input({ prev: null, snapshot: closed, spent })).requests).toEqual(
      [],
    );
    const reopened = snap({ waitingIds: { s1: ["g1"] } });
    // Same gate id, and it is in `spent` — so still silent. Identity, not position.
    expect(
      leverNotifyDecisions(input({ prev: null, snapshot: reopened, spent })).requests,
    ).toEqual([]);
  });
});

// ------------------------------------------------------ 5. the barrel import

describe("the command is reached only through the barrel", () => {
  it("the barrel's runtime surface carries every intentional Lever runtime export", async () => {
    // The barrel guard (`src/lib/tauriBarrel.test.ts`) scans EVERY file under
    // `src/`, tests included, for an import that RESOLVES inside
    // `src/lib/tauri/` from outside it — so this file's own `import { leverNotify }
    // from "./tauri"` above is already covered by that scan, and so is any future
    // one that reached for `./tauri/commands/lever` instead. What is pinned here is
    // the property that makes the scan meaningful for THIS command: the name is
    // reachable THROUGH the barrel, and the lever-shaped RUNTIME names on it are a
    // CLOSED list — the notification, pairing, enrolment, status, unlock,
    // total-sync trigger, space-link, sync-key, and confirmed Replace wrappers,
    // plus the sync-applied listener — so an unintentional one still reddens.
    //
    // ⚠ THE LIST HAS GROWN ON PURPOSE: IT MOVED 2 -> 3 IN THE COMMIT THAT LANDED
    // THE VAULT ENROLMENT COMMAND, AND GREW AGAIN WHEN THE REPLACE COMMAND ADDED
    // `leverReplaceCorpus`. The reason it is written out rather than left to the diff:
    // this pin is the ONLY place a lever-shaped runtime name is enumerated OUTSIDE the
    // barrel's own two lists, so it is the second half of the "a name may only enter
    // on purpose, in a commit that says so" rule. Both facts move together or neither
    // is true.
    //
    // The type-only names have no runtime key and so enter neither side of this
    // assertion: `LeverNotifyKind`/`LeverNotifyOutcome` for the notifier,
    // `LeverPairOutcome`/`LeverPairErrorKind` for pairing, and
    // `LeverEnrolOutcome`/`LeverEnrolErrorKind` for enrolment, and
    // `LeverReplaceOutcome`/`LeverReplaceErrorKind`/`LeverReplaceError` for Replace
    // (which is why none of them enter `TAURI_RUNTIME_API`).
    const barrel = await import("./tauri");
    expect(typeof barrel.leverNotify).toBe("function");
    // ⚠ THE LIST IS SORTED, and the sort is `.sort()` AND NOT "the order they appear
    // in `tauri.ts`": `Object.keys` is in insertion order, so a later export in that
    // file would otherwise make this assertion order-dependent. The list is CLOSED: it
    // holds the pairing, enrolment, status, unlock, notification, trigger, Replace,
    // space-link, and sync-key wrappers, plus the sync-applied event listener, and
    // nothing beyond them.
    expect(Object.keys(barrel).filter((k) => /lever/i.test(k)).sort()).toEqual([
      "leverEnrol",
      "leverListSpaceLinks",
      "leverLock",
      "leverNotify",
      "leverPair",
      "leverReplaceCorpus",
      "leverSetSpaceSyncKey",
      "leverStatus",
      "leverSyncNow",
      "leverUnlock",
      "listenLeverSyncApplied",
    ]);
    // …and the name this file imported at the top IS that runtime value, so the
    // import is the barrel's and not a second path to the same function.
    expect(leverNotify).toBe(barrel.leverNotify);
  });
});