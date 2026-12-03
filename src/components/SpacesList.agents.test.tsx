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

describe("SpacesList — Agents, Skills & Settings moved out of the SpacesList footer", () => {
  it("does not render Skills, Agents, or Settings buttons in standalone SpacesList", () => {
    render(<SpacesList />);
    expect(screen.queryByRole("button", { name: "Agents" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Skills" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Settings" })).toBeNull();
  });
});
