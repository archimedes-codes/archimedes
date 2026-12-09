import { beforeEach, describe, expect, it } from "vitest";
import { act, renderHook } from "@testing-library/react";
import { resetStores } from "../test/resetStores";
import { useDrafts, useScopedDraft } from "./drafts";

describe("useDrafts / useScopedDraft", () => {
  beforeEach(() => {
    resetStores();
  });

  it("isolates drafts per key and restores unsent text when switching back", () => {
    const { result, rerender } = renderHook(
      ({ scope }: { scope: string | null }) => useScopedDraft(scope),
      { initialProps: { scope: "session:a" as string | null } },
    );

    expect(result.current[0]).toBe("");
    act(() => {
      result.current[1]("unfinished thought in A");
    });
    expect(result.current[0]).toBe("unfinished thought in A");

    // Switch to session B: starts empty
    rerender({ scope: "session:b" });
    expect(result.current[0]).toBe("");
    act(() => {
      result.current[1]("draft for B");
    });
    expect(result.current[0]).toBe("draft for B");

    // Switch back to session A: unsent draft is still there
    rerender({ scope: "session:a" });
    expect(result.current[0]).toBe("unfinished thought in A");

    // Clearing removes the key cleanly
    act(() => {
      result.current[1]("");
    });
    expect(useDrafts.getState().byKey["session:a"]).toBeUndefined();
    expect(useDrafts.getState().byKey["session:b"]).toBe("draft for B");
  });

  it("supports functional updater form", () => {
    const { result } = renderHook(() => useScopedDraft("session:fn"));
    act(() => {
      result.current[1]("hello");
      result.current[1]((prev) => `${prev} world`);
    });
    expect(result.current[0]).toBe("hello world");
  });
});
