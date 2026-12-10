import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CollapsibleArchivedSection } from "./CollapsibleArchivedSection";
import { SidebarArchivedSessionRow } from "./SidebarSessionRow";

describe("CollapsibleArchivedSection", () => {
  afterEach(() => {
    cleanup();
  });

  it("hides the delete-all button when count is 0", () => {
    render(
      <CollapsibleArchivedSection
        count={0}
        holdsActiveRow={false}
        onDeleteAll={vi.fn()}
      >
        {null}
      </CollapsibleArchivedSection>,
    );

    expect(
      screen.queryByRole("button", { name: "Delete all archived sessions" }),
    ).toBeNull();
  });

  it("opens a confirm dialog without toggling collapse, cancels cleanly, and deletes all on confirm", () => {
    const onDeleteAll = vi.fn();
    render(
      <CollapsibleArchivedSection
        count={2}
        holdsActiveRow={false}
        onDeleteAll={onDeleteAll}
      >
        <div>Hidden row</div>
      </CollapsibleArchivedSection>,
    );

    // Collapsed initially; clicking Delete all must NOT expand the section.
    expect(screen.queryByText("Hidden row")).toBeNull();
    fireEvent.click(
      screen.getByRole("button", { name: "Delete all archived sessions" }),
    );
    expect(screen.queryByText("Hidden row")).toBeNull();
    expect(screen.getByText("Delete 2 archived sessions?")).toBeTruthy();
    expect(onDeleteAll).not.toHaveBeenCalled();

    // Cancel closes without deleting.
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByText("Delete 2 archived sessions?")).toBeNull();
    expect(onDeleteAll).not.toHaveBeenCalled();

    // Re-open and confirm.
    fireEvent.click(
      screen.getByRole("button", { name: "Delete all archived sessions" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Delete all" }));
    expect(onDeleteAll).toHaveBeenCalledTimes(1);
    expect(screen.queryByText("Delete 2 archived sessions?")).toBeNull();
  });

  it("renders archived rows flush with the left rail (no leading spacer)", () => {
    render(
      <SidebarArchivedSessionRow
        title="Archived item"
        active={false}
        time="1h"
        onOpen={vi.fn()}
        onUnarchive={vi.fn()}
        onDelete={vi.fn()}
      />,
    );

    const row = screen.getByText("Archived item").closest('[role="button"]')!;
    expect(row.firstElementChild?.textContent).toBe("Archived item");
  });
});
