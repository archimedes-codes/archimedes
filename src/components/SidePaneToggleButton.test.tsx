import { beforeEach, describe, expect, it } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { resetStores } from "../test/resetStores";
import { useSidePane } from "../store/sidePane";
import { useSessions } from "../store/sessions";
import SidePane from "./SidePane";
import { SidePaneToggleButton } from "./SidePaneToggleButton";

describe("SidePaneToggleButton + SidePane visibility", () => {
  beforeEach(() => {
    localStorage.removeItem("side-pane-open");
    resetStores();
    useSidePane.setState({ open: true });
    useSessions.setState({
      activeSessionId: "s1",
      sessions: [
        {
          sessionId: "s1",
          cwd: "/w/alpha",
          capabilities: {},
          archived: false,
          title: "Alpha session",
        },
      ],
    });
  });

  it("hides and shows SidePane when clicked and persists state to localStorage", () => {
    render(
      <>
        <SidePaneToggleButton visible={true} />
        <SidePane />
      </>,
    );

    expect(screen.getByText("Alpha session")).toBeTruthy();
    const toggle = screen.getByTestId("toggle-side-pane");
    expect(toggle.getAttribute("aria-label")).toBe("Hide sidebar");

    fireEvent.click(toggle);
    expect(screen.queryByText("Alpha session")).toBeNull();
    expect(toggle.getAttribute("aria-label")).toBe("Show sidebar");
    expect(localStorage.getItem("side-pane-open")).toBe("false");

    fireEvent.click(toggle);
    expect(screen.getByText("Alpha session")).toBeTruthy();
    expect(toggle.getAttribute("aria-label")).toBe("Hide sidebar");
    expect(localStorage.getItem("side-pane-open")).toBe("true");
  });

  it("renders nothing when visible is false", () => {
    const { container } = render(<SidePaneToggleButton visible={false} />);
    expect(container.firstChild).toBeNull();
  });
});
