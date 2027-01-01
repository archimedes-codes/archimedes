import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import AutoCompactThresholdInput from "./AutoCompactThresholdInput";

afterEach(() => {
  cleanup();
});

function renderInput(value: number | null | undefined = null) {
  const onCommit = vi.fn();
  render(<AutoCompactThresholdInput value={value} onCommit={onCommit} />);
  const input = screen.getByRole("textbox", {
    name: "Auto-compact threshold tokens",
  }) as HTMLInputElement;
  return { input, onCommit };
}

function commit(input: HTMLInputElement, value: string): void {
  fireEvent.change(input, { target: { value } });
  fireEvent.blur(input);
}

describe("AutoCompactThresholdInput", () => {
  it("renders an absent or null value with the 32k default", () => {
    const { input } = renderInput(null);
    expect(input.value).toBe("32000");
    expect(input.placeholder).toBe("32000");
  });

  it("commits 32000 when a configured threshold is cleared", () => {
    const { input, onCommit } = renderInput(64000);
    commit(input, "");
    expect(onCommit).toHaveBeenCalledTimes(1);
    expect(onCommit).toHaveBeenCalledWith(32000);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("commits 32000 when a blank draft is already at the default", () => {
    const { input, onCommit } = renderInput(null);
    commit(input, "");
    expect(onCommit).toHaveBeenCalledTimes(1);
    expect(onCommit).toHaveBeenCalledWith(32000);
  });

  it("commits a positive safe integer as a number", () => {
    const { input, onCommit } = renderInput(null);
    commit(input, "64000");
    expect(onCommit).toHaveBeenCalledTimes(1);
    expect(onCommit).toHaveBeenCalledWith(64000);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it.each([
    "0",
    "-1",
    "1.5",
    "abc",
    "9007199254740992",
    "4294967296",
  ])(
    "rejects %s without saving and exposes accessible validation",
    (value) => {
      const { input, onCommit } = renderInput(null);
      commit(input, value);
      expect(onCommit).not.toHaveBeenCalled();
      const alert = screen.getByRole("alert");
      expect(alert.textContent).toContain("positive whole number");
      expect(input.getAttribute("aria-invalid")).toBe("true");
      expect(input.getAttribute("aria-describedby")).toBe(alert.id);
    },
  );
});
