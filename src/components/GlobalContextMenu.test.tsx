import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

vi.mock("../lib/tauri", () => ({
  externalOpen: vi.fn(),
}));

import { externalOpen } from "../lib/tauri";
import { GlobalContextMenu } from "./GlobalContextMenu";

describe("GlobalContextMenu", () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  const readText = vi.fn().mockResolvedValue("pasted");

  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(externalOpen).mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText, readText },
      configurable: true,
    });
  });

  afterEach(() => {
    cleanup();
    window.getSelection()?.removeAllRanges();
  });

  it("shows Open link and Copy link when right-clicking an anchor", () => {
    render(
      <>
        <a href="https://example.com/docs">Docs</a>
        <GlobalContextMenu />
      </>,
    );

    const link = screen.getByText("Docs");
    const event = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
      clientX: 40,
      clientY: 60,
    });
    fireEvent(link, event);
    expect(event.defaultPrevented).toBe(true);

    const openItem = screen.getByRole("menuitem", { name: "Open link" });
    const copyItem = screen.getByRole("menuitem", { name: "Copy link" });
    expect(openItem).toBeTruthy();
    expect(copyItem).toBeTruthy();

    fireEvent.click(openItem);
    expect(externalOpen).toHaveBeenCalledWith("https://example.com/docs", undefined);
    expect(screen.queryByRole("menu")).toBeNull();

    // Open again and copy the link.
    fireEvent.contextMenu(link);
    fireEvent.click(screen.getByRole("menuitem", { name: "Copy link" }));
    expect(writeText).toHaveBeenCalledWith("https://example.com/docs");
  });

  it("shows Copy code on <pre>, Copy path / Open file on [data-file-path], and Copy message / Rewind on messages", () => {
    const onRewind = vi.fn();
    render(
      <>
        <div data-message-copy="user prompt">
          <pre>
            <code>const x = 1;</code>
          </pre>
          <button
            type="button"
            data-testid="edit-user-message"
            onClick={onRewind}
          >
            Edit
          </button>
        </div>
        <div data-file-path="src/App.tsx" data-file-cwd="/tmp/repo">
          tool card
        </div>
        <GlobalContextMenu />
      </>,
    );

    fireEvent.contextMenu(screen.getByText("const x = 1;"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Copy code" }));
    expect(writeText).toHaveBeenCalledWith("const x = 1;");

    fireEvent.contextMenu(screen.getByText("const x = 1;"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Copy message" }));
    expect(writeText).toHaveBeenCalledWith("user prompt");

    fireEvent.contextMenu(screen.getByText("const x = 1;"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Rewind & edit" }));
    expect(onRewind).toHaveBeenCalledTimes(1);

    fireEvent.contextMenu(screen.getByText("tool card"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Copy path" }));
    expect(writeText).toHaveBeenCalledWith("src/App.tsx");

    fireEvent.contextMenu(screen.getByText("tool card"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Open file" }));
    expect(externalOpen).toHaveBeenCalledWith("src/App.tsx", "/tmp/repo");
  });

  it("renders our custom menu on composer textareas with Cut/Copy/Paste and Add skill/agent/task/attach", () => {
    const onAttach = vi.fn();
    render(
      <div>
        <textarea data-composer-input="true" defaultValue="hello" />
        <button type="button" aria-label="Attach files" onClick={onAttach}>
          Attach
        </button>
        <GlobalContextMenu />
      </div>,
    );

    const ta = screen.getByRole("textbox") as HTMLTextAreaElement;
    ta.setSelectionRange(5, 5);
    const event = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
    });
    fireEvent(ta, event);
    expect(event.defaultPrevented).toBe(true);

    expect(screen.getByRole("menuitem", { name: "Cut" })).toBeTruthy();
    expect(screen.getByRole("menuitem", { name: "Copy" })).toBeTruthy();
    expect(screen.getByRole("menuitem", { name: "Paste" })).toBeTruthy();
    expect(screen.getByRole("menuitem", { name: "Select all" })).toBeTruthy();

    fireEvent.click(screen.getByRole("menuitem", { name: /Add skill/ }));
    expect(ta.value).toBe("hello $");

    fireEvent.contextMenu(ta);
    fireEvent.click(screen.getByRole("menuitem", { name: /Add agent/ }));
    expect(ta.value).toBe("hello $ @");

    fireEvent.contextMenu(ta);
    fireEvent.click(screen.getByRole("menuitem", { name: "Attach files" }));
    expect(onAttach).toHaveBeenCalledTimes(1);
  });

  it("shows Copy when right-clicking with selected text", () => {
    render(
      <>
        <p>hello world</p>
        <GlobalContextMenu />
      </>,
    );

    const p = screen.getByText("hello world");
    const range = document.createRange();
    range.selectNodeContents(p);
    const selection = window.getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);

    fireEvent.contextMenu(p);
    const copyItem = screen.getByRole("menuitem", { name: "Copy" });
    expect(copyItem).toBeTruthy();
    fireEvent.click(copyItem);
    expect(writeText).toHaveBeenCalledWith("hello world");
  });

  it("blocks the native menu on plain chrome without showing a custom menu", () => {
    render(
      <>
        <div>empty chrome</div>
        <GlobalContextMenu />
      </>,
    );

    const el = screen.getByText("empty chrome");
    const event = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
    });
    el.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    expect(screen.queryByRole("menu")).toBeNull();
  });
});
