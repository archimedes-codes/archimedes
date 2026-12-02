import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { resetStores } from "../test/resetStores";
import SpacesList from "./SpacesList";

beforeEach(() => {
  resetStores();
});

afterEach(() => {
  cleanup();
});

describe("SpacesList — Agents & Skills moved out of the sidebar", () => {
  it("does not render Skills or Agents buttons in the sidebar footer", () => {
    render(<SpacesList />);
    expect(screen.queryByRole("button", { name: "Agents" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Skills" })).toBeNull();
    expect(screen.getByRole("button", { name: "Settings" })).toBeTruthy();
  });
});
