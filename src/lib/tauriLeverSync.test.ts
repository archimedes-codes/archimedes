import { beforeEach, describe, expect, it, vi } from "vitest";

// The total-sync TRIGGER wrappers — `leverPair` (the pairing entry point) and
// `leverSyncNow` (the Seed/Cycle/Pull trigger) — are ONE subject: both are the
// total-sync IPC boundary, and both are tested here rather than inside the
// general `tauri.test.ts` IPC file. Replace has its own wrapper and its own file
// (`tauriLeverReplace.test.ts`); the total-sync pair stays together because they
// share the pairing → enrol → sync story.
//
// Mock the Tauri IPC core: the wrappers are ONE-LINE `invoke` calls, so the only
// thing worth pinning is the WIRE CONTRACT — the command name and the argument
// keys.
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

import { invoke } from "@tauri-apps/api/core";
import { leverPair, leverSyncNow } from "./tauri";

const mockedInvoke = vi.mocked(invoke);

describe("leverPair (the total-sync pairing entry point)", () => {
  beforeEach(() => {
    mockedInvoke.mockReset();
  });

  it("invokes `lever_pair` with the `baseUrl`/`code` argument keys", async () => {
    // The command name and the two argument keys are the whole wire contract: a
    // drift (`base_url` vs Rust's `base_url` parameter, or a renamed command) would
    // pass every test on BOTH sides and fail only at runtime, in the desktop app —
    // no Rust test registers `commands::lever::lever_pair` over IPC.
    mockedInvoke.mockResolvedValue({
      paired: true,
      ownerHint: "usr_0123456789abcdef",
      deviceName: "laptop",
    });
    await expect(leverPair("https://lever.example", "lever_pair_x")).resolves.toEqual({
      paired: true,
      ownerHint: "usr_0123456789abcdef",
      deviceName: "laptop",
    });
    expect(mockedInvoke).toHaveBeenCalledWith("lever_pair", {
      baseUrl: "https://lever.example",
      code: "lever_pair_x",
    });
    expect(mockedInvoke).toHaveBeenCalledTimes(1);
  });

  it("forwards the code VERBATIM — no trimming, no case folding, no re-encoding", async () => {
    // ⚠ THE SHAPE CHECK IS RUST'S AND RUST'S ALONE. `commands/lever.rs` refuses an
    // unshaped code with `lever_bad_code` BEFORE the claim limiter is spent, and a
    // wrapper that trimmed or upper-cased the code would turn a paste with a
    // trailing newline into a DIFFERENT code rather than into a refusal.
    const code = "  lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_______\n ";
    mockedInvoke.mockResolvedValue({ paired: true, ownerHint: "u", deviceName: null });
    await leverPair("https://lever.example", code);
    expect(mockedInvoke).toHaveBeenCalledWith("lever_pair", {
      baseUrl: "https://lever.example",
      code,
    });
  });

  it("returns the payload UNCHANGED — an ownerless refusal is a REJECTION, not a payload", async () => {
    // ⚠ `lever_ownerless` arrives as a REJECTION carrying `{kind, message}`, never as an
    // `Ok` with `paired: false`: Rust writes NO credential on that arm, so a
    // resolved pairing always means a token is on disk. The panel renders the
    // `kind` verbatim (see `SyncSection`), which is why the states stay distinct.
    mockedInvoke.mockRejectedValue({
      kind: "lever_ownerless",
      message: "this device has no owner on the lever deployment",
    });
    await expect(leverPair("https://lever.example", "lever_pair_x")).rejects.toMatchObject({
      kind: "lever_ownerless",
    });
  });
});

describe("leverSyncNow (the total-sync trigger)", () => {
  beforeEach(() => {
    mockedInvoke.mockReset();
  });

  it("invokes `lever_sync_now` with the `mode` argument key", async () => {
    // The command name and the ONE argument key are the whole wire contract, and no Rust
    // test registers `commands::lever::sync::lever_sync_now` over IPC — so a drift
    // (`mode` vs Rust's `mode` parameter, or a renamed command) would pass every test on
    // BOTH sides and fail only at runtime, in the desktop app.
    mockedInvoke.mockResolvedValue({
      mode: "cycle",
      pushed: 12,
      cursor: 77,
      pages: 1,
      applied: 3,
    });
    await expect(leverSyncNow("cycle")).resolves.toEqual({
      mode: "cycle",
      pushed: 12,
      cursor: 77,
      pages: 1,
      applied: 3,
    });
    expect(mockedInvoke).toHaveBeenCalledWith("lever_sync_now", { mode: "cycle" });
    expect(mockedInvoke).toHaveBeenCalledTimes(1);
  });

  it("forwards the mode VERBATIM — no trimming, no case folding", async () => {
    // ⚠ THE VOCABULARY CHECK IS RUST'S AND RUST'S ALONE. `commands/lever/sync.rs` refuses a
    // third word with `lever_unknown_mode` BEFORE anything is spent, and a wrapper that
    // trimmed or lower-cased the mode would turn a malformed argument into a DIFFERENT
    // argument rather than into a refusal — the same rule `leverPair`'s code and
    // `leverEnrol`'s password are forwarded under.
    mockedInvoke.mockResolvedValue({
      mode: "seed",
      pushed: 0,
      cursor: 0,
      pages: 0,
      applied: 0,
    });
    await leverSyncNow("seed");
    expect(mockedInvoke).toHaveBeenCalledWith("lever_sync_now", { mode: "seed" });
  });

  it("returns the payload UNCHANGED — an unenrolled refusal is a REJECTION, not a payload", async () => {
    // ⚠ `lever_not_enrolled` arrives as a REJECTION carrying `{kind, message}`, never as an
    // `Ok` with `pushed: 0`: Rust refuses the pass BEFORE any request, and the residue
    // report's "worst UX shape available" is a device pushing a corpus nobody can recover.
    // The panel renders the `kind` verbatim (see `SyncSection`), which is why the states
    // stay distinct.
    mockedInvoke.mockRejectedValue({
      kind: "lever_not_enrolled",
      message: "this install has not enrolled an encryption password",
    });
    await expect(leverSyncNow("seed")).rejects.toMatchObject({
      kind: "lever_not_enrolled",
    });
  });

  it("NEVER carries a key, a blob or a password in the resolved payload", async () => {
    // ⚠ THE ABSENCE IS THE DESIGN. `LeverSyncOutcome` is `Serialize` on the Rust side, so
    // its JSON is the whole claim a reviewer can check: **FIVE** keys and none of them a
    // key, a blob or a password. A command that answered with the `WK` would put 32 raw key
    // bytes on the IPC wire, which is the same leak the Rust side's hand-written `Debug`
    // refuses.
    //
    // ⚠ **THE FIGURE IS RE-MEASURED, NOT INCREMENTED.** It read SIX while `keyRecovered` was
    // on the type, and that field is GONE: it was documented as "whether this pass recovered
    // the key", a state no pass can reach, and it travelled as a hard-coded `false`. Five is
    // what this payload carries now — `mode`, `pushed`, `cursor`, `pages`, `applied`.
    mockedInvoke.mockResolvedValue({
      mode: "cycle",
      pushed: 1,
      cursor: 7,
      pages: 1,
      applied: 1,
    });
    const outcome = await leverSyncNow("cycle");
    const keys = Object.keys(outcome).sort();
    expect(keys).toEqual(["applied", "cursor", "mode", "pages", "pushed"]);
    expect(keys).not.toContain("keyRecovered");
  });

  it("accepts `pull` as a mode and forwards it VERBATIM", async () => {
    // ⚠ **PULL IS THE THIRD SUPPORTED MODE** alongside `seed` and `cycle`. The wrapper
    // forwards it unchanged — the vocabulary check is Rust's alone, and a wrapper that
    // trimmed or re-mapped `"pull"` would turn it into a different argument than the one
    // the user asked for.
    mockedInvoke.mockResolvedValue({
      mode: "pull",
      pushed: 0,
      cursor: 9,
      pages: 2,
      applied: 5,
    });
    await expect(leverSyncNow("pull")).resolves.toEqual({
      mode: "pull",
      pushed: 0,
      cursor: 9,
      pages: 2,
      applied: 5,
    });
    expect(mockedInvoke).toHaveBeenCalledWith("lever_sync_now", { mode: "pull" });
    expect(mockedInvoke).toHaveBeenCalledTimes(1);
  });

  it("keeps the five-key outcome contract for `pull` — no extra count fields", async () => {
    // ⚠ Pull reports `pushed = 0` and the existing `applied`/`cursor`/`pages` fields.
    // The public contract does NOT grow deleted/skipped/refused/conflict/parked fields,
    // and the wrapper returns the payload unchanged.
    mockedInvoke.mockResolvedValue({
      mode: "pull",
      pushed: 0,
      cursor: 9,
      pages: 1,
      applied: 3,
    });
    const outcome = await leverSyncNow("pull");
    const keys = Object.keys(outcome).sort();
    expect(keys).toEqual(["applied", "cursor", "mode", "pages", "pushed"]);
    expect(outcome.pushed).toBe(0);
  });
});
