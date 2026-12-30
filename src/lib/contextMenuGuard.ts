/**
 * Helpers for the global right-click context menu and native-menu suppression.
 */
export function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  const tag = target.tagName;
  if (tag === "TEXTAREA") return true;
  if (tag === "INPUT") {
    const type = (target as HTMLInputElement).type.toLowerCase();
    return (
      type !== "checkbox" &&
      type !== "radio" &&
      type !== "button" &&
      type !== "submit" &&
      type !== "reset" &&
      type !== "range" &&
      type !== "color" &&
      type !== "file"
    );
  }
  return target.closest("[contenteditable='true']") !== null;
}

export interface EditableTargetInfo {
  element: HTMLInputElement | HTMLTextAreaElement | HTMLElement;
  isComposer: boolean;
  hasSelection: boolean;
  selectedText: string;
  readOnly: boolean;
  disabled: boolean;
  attachButton: HTMLButtonElement | null;
}

/** Resolve editable target metadata for our custom text-input context menu. */
export function findEditableTarget(
  target: EventTarget | null,
): EditableTargetInfo | null {
  if (!(target instanceof HTMLElement)) return null;
  if (!isEditableTarget(target)) return null;

  if (
    target instanceof HTMLTextAreaElement ||
    target instanceof HTMLInputElement
  ) {
    const start = target.selectionStart ?? 0;
    const end = target.selectionEnd ?? 0;
    const selectedText = end > start ? target.value.slice(start, end) : "";
    const isComposer = target.getAttribute("data-composer-input") === "true";
    const attachButton = isComposer
      ? (target
          .closest("form, [data-testid='composer-row'], div")
          ?.parentElement?.querySelector<HTMLButtonElement>(
            'button[aria-label="Attach files"]:not(:disabled)',
          ) ??
          document.querySelector<HTMLButtonElement>(
            'button[aria-label="Attach files"]:not(:disabled)',
          ))
      : null;
    return {
      element: target,
      isComposer,
      hasSelection: selectedText.length > 0,
      selectedText,
      readOnly: target.readOnly,
      disabled: target.disabled,
      attachButton,
    };
  }

  const editableHost =
    (target.closest("[contenteditable='true']") as HTMLElement | null) ??
    target;
  const selectedText = window.getSelection()?.toString() ?? "";
  return {
    element: editableHost,
    isComposer: false,
    hasSelection: selectedText.length > 0,
    selectedText,
    readOnly: false,
    disabled: false,
    attachButton: null,
  };
}

function supportsSelectionRange(
  el: HTMLInputElement | HTMLTextAreaElement,
): boolean {
  if (el instanceof HTMLTextAreaElement) return true;
  return /^(text|search|url|tel|password)$/i.test(el.type);
}

function setReactInputValue(
  el: HTMLInputElement | HTMLTextAreaElement,
  nextValue: string,
  cursorPos: number | null,
): void {
  const proto =
    el instanceof HTMLTextAreaElement
      ? HTMLTextAreaElement.prototype
      : HTMLInputElement.prototype;
  const setter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
  if (setter) {
    setter.call(el, nextValue);
  } else {
    el.value = nextValue;
  }
  el.focus();
  if (cursorPos !== null && supportsSelectionRange(el)) {
    try {
      el.setSelectionRange(cursorPos, cursorPos);
    } catch {
      // Non-text input types (e.g. number) reject setSelectionRange; ignore.
    }
  }
  el.dispatchEvent(new Event("input", { bubbles: true }));
}

/** Replace the current selection (or insert at caret) in an editable target,
 *  triggering React controlled-input `onChange` listeners cleanly. */
export function insertIntoEditable(
  el: HTMLInputElement | HTMLTextAreaElement | HTMLElement,
  text: string,
  padLeadingSpace = false,
): void {
  if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
    if (!supportsSelectionRange(el) || el.selectionStart === null) {
      setReactInputValue(el, text, null);
      return;
    }
    const start = el.selectionStart;
    const end = el.selectionEnd ?? start;
    const before = el.value.slice(0, start);
    const after = el.value.slice(end);
    const needsSpace =
      padLeadingSpace && before.length > 0 && !/\s$/.test(before);
    const inserted = needsSpace ? ` ${text}` : text;
    const nextValue = `${before}${inserted}${after}`;
    setReactInputValue(el, nextValue, start + inserted.length);
    return;
  }
  el.focus();
  document.execCommand?.("insertText", false, text);
}

/** Delete the currently selected text in an editable target. */
export function deleteEditableSelection(
  el: HTMLInputElement | HTMLTextAreaElement | HTMLElement,
): void {
  if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
    if (!supportsSelectionRange(el) || el.selectionStart === null) {
      setReactInputValue(el, "", null);
      return;
    }
    const start = el.selectionStart;
    const end = el.selectionEnd ?? start;
    if (end <= start) return;
    const nextValue = `${el.value.slice(0, start)}${el.value.slice(end)}`;
    setReactInputValue(el, nextValue, start);
    return;
  }
  el.focus();
  document.execCommand?.("delete");
}

/** Select all text inside an editable target. */
export function selectAllInEditable(
  el: HTMLInputElement | HTMLTextAreaElement | HTMLElement,
): void {
  el.focus();
  if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
    el.select();
    return;
  }
  const range = document.createRange();
  range.selectNodeContents(el);
  const selection = window.getSelection();
  selection?.removeAllRanges();
  selection?.addRange(range);
}

/** Resolve the link URL if `target` is inside an `<a href="...">` element. */
export function findLinkHref(target: EventTarget | null): string | null {
  if (!(target instanceof Element)) return null;
  const anchor = target.closest("a[href]") as HTMLAnchorElement | null;
  if (!anchor) return null;
  const raw = anchor.getAttribute("href")?.trim();
  if (!raw || raw.startsWith("#")) return null;
  return anchor.href || raw;
}

/** Resolve the code text if `target` is inside a `<pre>` code block. */
export function findCodeBlockText(target: EventTarget | null): string | null {
  if (!(target instanceof Element)) return null;
  const pre = target.closest("pre");
  if (!pre) return null;
  const text = pre.textContent ?? "";
  return text.length > 0 ? text : null;
}

/** Resolve file path metadata if `target` is inside a `[data-file-path]` card/chip. */
export function findFileTarget(
  target: EventTarget | null,
): { path: string; cwd?: string } | null {
  if (!(target instanceof Element)) return null;
  const el = target.closest("[data-file-path]");
  if (!el) return null;
  const path = el.getAttribute("data-file-path")?.trim();
  if (!path) return null;
  const cwd = el.getAttribute("data-file-cwd")?.trim() || undefined;
  return { path, cwd };
}

/** Resolve message copy text and optional rewind action buttons if `target` is
 *  inside a transcript message bubble (`[data-message-copy]`). */
export function findMessageTarget(target: EventTarget | null): {
  text: string;
  editButton: HTMLButtonElement | null;
  resendButton: HTMLButtonElement | null;
} | null {
  if (!(target instanceof Element)) return null;
  const el = target.closest("[data-message-copy]");
  if (!el) return null;
  const text = el.getAttribute("data-message-copy") ?? "";
  if (text.length === 0) return null;
  const editButton = el.querySelector<HTMLButtonElement>(
    'button[data-testid="edit-user-message"]:not(:disabled)',
  );
  const resendButton = el.querySelector<HTMLButtonElement>(
    'button[data-testid="resend-user-message"]:not(:disabled)',
  );
  return { text, editButton, resendButton };
}

export function handleGlobalContextMenu(event: MouseEvent): void {
  if (event.defaultPrevented) return;
  event.preventDefault();
}

export function installContextMenuGuard(): () => void {
  window.addEventListener("contextmenu", handleGlobalContextMenu);
  return () => {
    window.removeEventListener("contextmenu", handleGlobalContextMenu);
  };
}
