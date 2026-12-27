import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { leverReplaceCorpus } from "./tauri";

const mockedInvoke = vi.mocked(invoke);

describe("leverReplaceCorpus (the confirmed corpus replacement)", () => {
  beforeEach(() => {
    mockedInvoke.mockReset();
  });

  it("invokes `lever_replace_corpus` with no payload and returns its five-key outcome", async () => {
    mockedInvoke.mockResolvedValue({
      applied: 7,
      deleted: 2,
      skipped: 1,
      cursor: 42,
      pages: 3,
    });
    await expect(leverReplaceCorpus()).resolves.toEqual({
      applied: 7,
      deleted: 2,
      skipped: 1,
      cursor: 42,
      pages: 3,
    });
    expect(mockedInvoke).toHaveBeenCalledWith("lever_replace_corpus");
    expect(mockedInvoke).toHaveBeenCalledTimes(1);
  });

  it("keeps Replace's outcome distinct from Pull's five-key sync outcome", async () => {
    mockedInvoke.mockResolvedValue({
      applied: 3,
      deleted: 2,
      skipped: 1,
      cursor: 9,
      pages: 1,
    });
    const outcome = await leverReplaceCorpus();
    expect(Object.keys(outcome).sort()).toEqual([
      "applied",
      "cursor",
      "deleted",
      "pages",
      "skipped",
    ]);
    expect(outcome).not.toHaveProperty("mode");
    expect(outcome).not.toHaveProperty("pushed");
  });

  it.each([
    "lever_snapshot_unsupported",
    "lever_snapshot_incomplete",
    "lever_snapshot_invalid",
    "lever_replace_conflict",
    "lever_cursor_ahead",
  ])("passes the Rust refusal `%s` through unchanged", async (kind) => {
    const message = `rust sentence for ${kind}`;
    mockedInvoke.mockRejectedValue({ kind, message });
    await expect(leverReplaceCorpus()).rejects.toEqual({ kind, message });
  });
});
