import { afterEach, describe, expect, it } from "vitest";
import { installContextMenuGuard } from "./contextMenuGuard";

describe("installContextMenuGuard", () => {
  let uninstall: (() => void) | null = null;

  afterEach(() => {
    uninstall?.();
    uninstall = null;
    document.body.innerHTML = "";
  });

  it("blocks the built-in browser context menu on app chrome", () => {
    uninstall = installContextMenuGuard();
    const div = document.createElement("div");
    document.body.appendChild(div);

    const event = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
    });
    div.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
  });

  it("blocks the native browser context menu on text inputs so our custom menu can own them", () => {
    uninstall = installContextMenuGuard();
    const input = document.createElement("input");
    input.type = "text";
    const textarea = document.createElement("textarea");
    document.body.append(input, textarea);

    const inputEvent = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
    });
    input.dispatchEvent(inputEvent);
    expect(inputEvent.defaultPrevented).toBe(true);

    const textareaEvent = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
    });
    textarea.dispatchEvent(textareaEvent);
    expect(textareaEvent.defaultPrevented).toBe(true);
  });
});
