import { beforeEach, describe, expect, it } from "vitest";
import { MAX_CLOSED_ENTRIES, useSubagents } from "./subagents";

const A1 = {
  sessionId: "sub1",
  parentSessionId: "main1",
  agentName: "reviewer",
  task: "review the diff",
  status: "running" as const,
};

const A2 = {
  sessionId: "sub2",
  parentSessionId: "main1",
  agentName: "explorer",
  task: "explore the codebase",
  status: "running" as const,
};

beforeEach(() => {
  // Reset: dismiss every entry a previous test may have left behind.
  for (const id of Object.keys(useSubagents.getState().entries)) {
    useSubagents.getState().dismiss(id);
  }
});

describe("addSession", () => {
  it("adds an entry keyed by the subagent session id", () => {
    useSubagents.getState().addSession(A1);
    expect(useSubagents.getState().entries["sub1"]).toMatchObject({
      parentSessionId: "main1",
      agentName: "reviewer",
      task: "review the diff",
      status: "running",
    });
  });

  it("replaces the entry on re-delivery (latest wins)", () => {
    const add = useSubagents.getState().addSession;
    add(A1);
    add({ ...A1, task: "review v2" });
    expect(useSubagents.getState().entries["sub1"]).toMatchObject({
      task: "review v2",
      status: "running",
    });
  });

  it("keeps entries in arrival order", () => {
    const add = useSubagents.getState().addSession;
    add(A1);
    add(A2);
    expect(Object.keys(useSubagents.getState().entries)).toEqual([
      "sub1",
      "sub2",
    ]);
  });

  it("keeps entries for different sessions separate", () => {
    const add = useSubagents.getState().addSession;
    add(A1);
    add(A2);
    expect(useSubagents.getState().entries["sub1"].agentName).toBe("reviewer");
    expect(useSubagents.getState().entries["sub2"].agentName).toBe("explorer");
  });

  it("stamps `startedAt` on arrival (the directory's relative-time source)", () => {
    const before = Date.now();
    useSubagents.getState().addSession(A1);
    const after = Date.now();
    const startedAt = useSubagents.getState().entries["sub1"].startedAt;
    expect(startedAt).toBeGreaterThanOrEqual(before);
    expect(startedAt).toBeLessThanOrEqual(after);
  });

  it("keeps the ORIGINAL `startedAt` on re-delivery (a re-sent frame must not reset the clock)", () => {
    const add = useSubagents.getState().addSession;
    add(A1);
    const original = useSubagents.getState().entries["sub1"].startedAt;
    add({ ...A1, task: "review v2" });
    expect(useSubagents.getState().entries["sub1"].startedAt).toBe(original);
  });

  it("carries `nameResolution` through `addSession`, and leaves it absent when the payload omits it", () => {
    // (issue #47) The store COPIES the tri-state and never derives it. The
    // second half matters as much as the first: the card and the sheet branch
    // on `=== "unmatched"`, and an `undefined`-valued key reads differently to
    // an absent one in an `in` / `toEqual` assertion downstream — so a payload
    // from a backend that predates the field must not gain one here.
    useSubagents.getState().addSession({ ...A1, nameResolution: "unmatched" });
    expect(useSubagents.getState().entries["sub1"].nameResolution).toBe(
      "unmatched",
    );
    useSubagents.getState().addSession(A2);
    expect("nameResolution" in useSubagents.getState().entries["sub2"]).toBe(
      false,
    );
  });
});

describe("markClosed", () => {
  it("marks an entry completed", () => {
    useSubagents.getState().addSession(A1);
    useSubagents.getState().markClosed("sub1", "completed");
    expect(useSubagents.getState().entries["sub1"].status).toBe("completed");
  });

  it("marks an entry failed with the error", () => {
    useSubagents.getState().addSession(A1);
    useSubagents.getState().markClosed("sub1", "failed", "boom");
    expect(useSubagents.getState().entries["sub1"]).toMatchObject({
      status: "failed",
      error: "boom",
    });
  });

  it("stores the metrics snapshot (the `subagent-closed` payload)", () => {
    useSubagents.getState().addSession(A1);
    const metrics = { inputTokens: 0, outputTokens: 0, cost: 0, durationMs: 1234 };
    useSubagents.getState().markClosed("sub1", "completed", undefined, metrics);
    expect(useSubagents.getState().entries["sub1"].metrics).toEqual(metrics);
  });

  it("stores the machine-readable `reason` (ADR 0055 — the card's short line)", () => {
    useSubagents.getState().addSession(A1);
    useSubagents.getState().markClosed(
      "sub1",
      "failed",
      "the subagent worker exited unexpectedly (code 137)",
      undefined,
      "crashed",
    );
    expect(useSubagents.getState().entries["sub1"]).toMatchObject({
      status: "failed",
      reason: "crashed",
    });
  });

  it("leaves `reason` unset when the payload omits it (an older backend)", () => {
    // `reason` is OPTIONAL on the wire: a `subagent-closed` from a backend
    // predating ADR 0055 carries only `error`, and the card must then fall back
    // to rendering that. Storing `undefined` is what makes the fallback arm fire.
    useSubagents.getState().addSession(A1);
    useSubagents.getState().markClosed("sub1", "failed", "boom");
    expect(useSubagents.getState().entries["sub1"].reason).toBeUndefined();
    expect(useSubagents.getState().entries["sub1"].error).toBe("boom");
  });

  it("is a no-op for an unknown session id", () => {
    useSubagents.getState().markClosed("unknown", "completed");
    expect(useSubagents.getState().entries["unknown"]).toBeUndefined();
    expect(Object.keys(useSubagents.getState().entries)).toEqual([]);
  });

  it("stamps `endedAt` when the session closes", () => {
    useSubagents.getState().addSession(A1);
    const before = Date.now();
    useSubagents.getState().markClosed("sub1", "completed");
    const entry = useSubagents.getState().entries["sub1"];
    expect(entry.endedAt).toBeGreaterThanOrEqual(before);
    expect(entry.endedAt).toBeGreaterThanOrEqual(entry.startedAt);
  });

  it("keeps the entry's identity fields (only status/error/metrics change)", () => {
    useSubagents.getState().addSession(A1);
    useSubagents.getState().markClosed("sub1", "failed", "e");
    expect(useSubagents.getState().entries["sub1"]).toMatchObject({
      sessionId: "sub1",
      parentSessionId: "main1",
      agentName: "reviewer",
      task: "review the diff",
    });
  });
});

describe("dismiss", () => {
  it("removes the entry", () => {
    useSubagents.getState().addSession(A1);
    useSubagents.getState().dismiss("sub1");
    expect(useSubagents.getState().entries["sub1"]).toBeUndefined();
  });

  it("is a no-op for an unknown session id", () => {
    useSubagents.getState().addSession(A1);
    useSubagents.getState().dismiss("unknown");
    expect(useSubagents.getState().entries["sub1"]).toBeDefined();
  });

  it("a later `markClosed` does not resurrect a dismissed entry", () => {
    useSubagents.getState().addSession(A1);
    useSubagents.getState().dismiss("sub1");
    useSubagents.getState().markClosed("sub1", "completed");
    expect(useSubagents.getState().entries["sub1"]).toBeUndefined();
  });
});

describe("bounded retention (MAX_CLOSED_ENTRIES)", () => {
  it("evicts the oldest closed entries beyond the cap, keeping the most recent K", () => {
    const { addSession, markClosed } = useSubagents.getState();
    for (let i = 0; i < MAX_CLOSED_ENTRIES + 1; i++) {
      const id = `cap${i}`;
      addSession({ ...A1, sessionId: id });
      markClosed(id, "completed");
    }
    // 21 closed > cap of 20: the OLDEST closed (cap0) is evicted, the most
    // recent 20 survive in insertion order.
    expect(Object.keys(useSubagents.getState().entries)).toEqual(
      Array.from({ length: MAX_CLOSED_ENTRIES }, (_, i) => `cap${i + 1}`),
    );
  });

  it("never evicts running entries", () => {
    const { addSession, markClosed } = useSubagents.getState();
    for (let i = 0; i < MAX_CLOSED_ENTRIES + 4; i++) {
      const id = `run${i}`;
      addSession({ ...A1, sessionId: id });
    }
    // Close the first 21 (beyond the cap): the oldest closed is evicted,
    // every running entry survives.
    for (let i = 0; i < MAX_CLOSED_ENTRIES + 1; i++) {
      markClosed(`run${i}`, "completed");
    }
    const keys = Object.keys(useSubagents.getState().entries);
    expect(keys).toEqual(
      Array.from({ length: MAX_CLOSED_ENTRIES + 3 }, (_, i) => `run${i + 1}`),
    );
    expect(keys).toContain("run23"); // the last running entry
  });

  it("`addSession` also enforces the cap (re-delivering a frame as closed)", () => {
    const { addSession, markClosed } = useSubagents.getState();
    for (let i = 0; i < MAX_CLOSED_ENTRIES + 1; i++) {
      const id = `k${i}`;
      addSession({ ...A1, sessionId: id });
    }
    // Close k1..k20 (20 = exactly the cap; k0 is still running):
    // nothing evicted.
    for (let i = 1; i <= MAX_CLOSED_ENTRIES; i++) {
      markClosed(`k${i}`, "failed", "e");
    }
    expect(Object.keys(useSubagents.getState().entries).length).toBe(
      MAX_CLOSED_ENTRIES + 1,
    );
    // Re-deliver k0 as CLOSED ("latest wins" replaces it): the closed
    // count is now 21 > the cap, and k0's INSERTION position is the
    // oldest — so k0 itself is evicted, the rest survive.
    addSession({ ...A1, sessionId: "k0", status: "failed" });
    const keys = Object.keys(useSubagents.getState().entries);
    expect(keys).toEqual(
      Array.from({ length: MAX_CLOSED_ENTRIES }, (_, i) => `k${i + 1}`),
    );
  });

  it("a user `dismiss` of a closed entry does not trigger a re-eviction", () => {
    const { addSession, markClosed, dismiss } = useSubagents.getState();
    for (let i = 0; i < MAX_CLOSED_ENTRIES + 2; i++) {
      const id = `d${i}`;
      addSession({ ...A1, sessionId: id });
      markClosed(id, "completed");
    }
    // Already evicted down to the cap by markClosed.
    expect(Object.keys(useSubagents.getState().entries)).toEqual(
      Array.from({ length: MAX_CLOSED_ENTRIES }, (_, i) => `d${i + 2}`),
    );
    dismiss("d2"); // user dismiss stays as-is: just removes the entry.
    expect(useSubagents.getState().entries["d2"]).toBeUndefined();
    expect(Object.keys(useSubagents.getState().entries).length).toBe(
      MAX_CLOSED_ENTRIES - 1,
    );
  });
});

describe("markStalled — a CRASHED child leaves the running list", () => {
  // The file-level `beforeEach` above already dismisses every entry, so this
  // describe needs no reset of its own — matching the other describes here.
  const child = (id: string, name: string) => ({
    sessionId: id,
    parentSessionId: "main-1",
    agentName: name,
    task: "t",
    status: "running" as const,
  });

  it("marks a known child FAILED, so the sidebar drops it", () => {
    // A Worker crash emits `session-stalled` and NO `subagent-closed`, so the
    // child's entry stayed `running` forever and the sidebar kept showing a
    // child that was no longer running.
    const s = useSubagents.getState();
    s.addSession(child("a", "Explore"));
    s.addSession(child("b", "Reviewer"));
    s.markStalled("b", "worker crashed");

    const entries = useSubagents.getState().entries;
    expect(entries.b!.status).toBe("failed");
    expect(entries.b!.error).toBe("worker crashed");
    // The healthy sibling is untouched, and the ended entry gains its clock.
    expect(entries.a!.status).toBe("running");
    expect(entries.b!.endedAt).toBeTypeOf("number");
  });

  it("is a NO-OP for an id that is not a child", () => {
    // A main session stalling must not invent a subagent entry for it.
    const s = useSubagents.getState();
    s.addSession(child("a", "Explore"));
    s.markStalled("not-a-child", "boom");
    expect(Object.keys(useSubagents.getState().entries)).toEqual(["a"]);
    expect(useSubagents.getState().entries.a!.status).toBe("running");
  });

  it("does not re-fail an entry that already CLOSED", () => {
    // A late stall for a child that already settled must not overwrite its
    // real outcome or its metrics.
    const s = useSubagents.getState();
    s.addSession(child("a", "Explore"));
    s.markClosed("a", "completed", undefined, {
      inputTokens: 10,
      outputTokens: 20,
      cost: null,
      durationMs: 1200,
    });
    s.markStalled("a", "late crash");
    const e = useSubagents.getState().entries.a!;
    expect(e.status).toBe("completed");
    expect(e.metrics?.durationMs).toBe(1200);
    expect(e.error).toBeUndefined();
  });
});
