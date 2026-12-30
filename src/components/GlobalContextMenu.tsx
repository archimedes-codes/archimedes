import { useEffect, useRef, useState } from "react";
import {
  BotIcon,
  ClipboardListIcon,
  ClipboardPasteIcon,
  Code2Icon,
  CopyIcon,
  ExternalLinkIcon,
  FileCodeIcon,
  FolderOpenIcon,
  Link2Icon,
  MessageSquareTextIcon,
  PaperclipIcon,
  PencilIcon,
  RotateCcwIcon,
  ScissorsIcon,
  SparklesIcon,
  TextSelectIcon,
} from "lucide-react";
import { externalOpen } from "../lib/tauri";
import {
  deleteEditableSelection,
  findCodeBlockText,
  findEditableTarget,
  findFileTarget,
  findLinkHref,
  findMessageTarget,
  insertIntoEditable,
  selectAllInEditable,
  type EditableTargetInfo,
} from "../lib/contextMenuGuard";
import { useRemoteTarget } from "../store/remoteTarget";
import { MutedCaption } from "./MutedCaption";

interface GlobalMenuState {
  x: number;
  y: number;
  editable: EditableTargetInfo | null;
  href: string | null;
  selectedText: string;
  codeText: string | null;
  file: { path: string; cwd?: string } | null;
  message: {
    text: string;
    editButton: HTMLButtonElement | null;
    resendButton: HTMLButtonElement | null;
  } | null;
}

/**
 * Global right-click menu and native browser context-menu suppressor.
 *
 * - Respects component-level Radix `ContextMenu` triggers (which call
 *   `event.preventDefault()` before bubbling to `window`).
 * - Blocks the webview's built-in browser menu everywhere, rendering our own
 *   styled menu for text inputs (including composer Skill/Agent/Task/Attach
 *   actions), links, selected text, code blocks, file paths, and messages.
 */
export function GlobalContextMenu() {
  const [menu, setMenu] = useState<GlobalMenuState | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const isLocal = useRemoteTarget((s) => s.activeTarget.kind === "local");

  useEffect(() => {
    const onContextMenu = (event: MouseEvent) => {
      if (event.defaultPrevented) {
        setMenu(null);
        return;
      }
      event.preventDefault();

      const editable = findEditableTarget(event.target);
      if (editable) {
        const maxX = Math.max(8, window.innerWidth - 220);
        const maxY = Math.max(8, window.innerHeight - 320);
        setMenu({
          x: Math.min(Math.max(8, event.clientX), maxX),
          y: Math.min(Math.max(8, event.clientY), maxY),
          editable,
          href: null,
          selectedText: "",
          codeText: null,
          file: null,
          message: null,
        });
        return;
      }

      const href = findLinkHref(event.target);
      const selectedText = window.getSelection()?.toString() ?? "";
      const codeText = findCodeBlockText(event.target);
      const file = findFileTarget(event.target);
      const message = findMessageTarget(event.target);

      if (!href && selectedText.length === 0 && !codeText && !file && !message) {
        setMenu(null);
        return;
      }

      const maxX = Math.max(8, window.innerWidth - 220);
      const maxY = Math.max(8, window.innerHeight - 260);
      setMenu({
        x: Math.min(Math.max(8, event.clientX), maxX),
        y: Math.min(Math.max(8, event.clientY), maxY),
        editable: null,
        href,
        selectedText,
        codeText,
        file,
        message,
      });
    };

    window.addEventListener("contextmenu", onContextMenu);
    return () => window.removeEventListener("contextmenu", onContextMenu);
  }, []);

  useEffect(() => {
    if (!menu) return;
    const prevFocus =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    const getItems = () =>
      Array.from(
        menuRef.current?.querySelectorAll<HTMLButtonElement>(
          'button[role="menuitem"]:not(:disabled)',
        ) ?? [],
      );
    // Move focus into the menu so keyboard users can navigate immediately.
    const initialItems = getItems();
    initialItems[0]?.focus();

    const dismiss = (restoreFocus = false) => {
      setMenu(null);
      if (restoreFocus && prevFocus && prevFocus.isConnected) {
        prevFocus.focus();
      }
    };
    const onPointerDown = (event: PointerEvent) => {
      if (
        menuRef.current &&
        event.target instanceof Node &&
        menuRef.current.contains(event.target)
      ) {
        return;
      }
      dismiss(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        dismiss(true);
        return;
      }
      const items = getItems();
      if (items.length === 0) return;
      const activeIdx = items.indexOf(
        document.activeElement as HTMLButtonElement,
      );
      if (event.key === "ArrowDown") {
        event.preventDefault();
        items[(activeIdx + 1) % items.length]?.focus();
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        items[(activeIdx - 1 + items.length) % items.length]?.focus();
      } else if (event.key === "Home") {
        event.preventDefault();
        items[0]?.focus();
      } else if (event.key === "End") {
        event.preventDefault();
        items[items.length - 1]?.focus();
      } else if (event.key === "Tab") {
        event.preventDefault();
        dismiss(true);
      }
    };
    const onDismiss = () => dismiss(false);

    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("blur", onDismiss);
    window.addEventListener("resize", onDismiss);
    window.addEventListener("scroll", onDismiss, true);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("blur", onDismiss);
      window.removeEventListener("resize", onDismiss);
      window.removeEventListener("scroll", onDismiss, true);
    };
  }, [menu]);

  if (!menu) return null;

  const copyText = (text: string) => {
    setMenu(null);
    void navigator.clipboard?.writeText(text).catch((err) => {
      console.error("Failed to copy to clipboard:", err);
    });
  };

  const openTarget = (target: string, cwd?: string) => {
    setMenu(null);
    void externalOpen(target, cwd).catch((err) => {
      console.error("Failed to open target:", err);
    });
  };

  const itemClass =
    "relative flex min-h-8 w-full cursor-default items-center gap-2 rounded-[10px] px-2.5 py-1.5 text-left text-ui-base/relaxed text-foreground outline-hidden select-none transition-colors hover:bg-menu-hover focus:bg-menu-hover disabled:pointer-events-none disabled:text-foreground-subtlest [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg]:size-4";

  if (menu.editable) {
    const {
      element,
      isComposer,
      hasSelection,
      selectedText,
      readOnly,
      disabled,
      attachButton,
    } = menu.editable;
    const canEdit = !readOnly && !disabled;

    return (
      <div
        ref={menuRef}
        role="menu"
        data-slot="global-context-menu"
        style={{ left: menu.x, top: menu.y }}
        className="fixed z-[70] flex min-w-44 flex-col gap-0.5 rounded-2xl border border-popover-border bg-menu p-1.5 text-foreground !shadow-md"
      >
        <button
          type="button"
          role="menuitem"
          disabled={!canEdit || !hasSelection}
          className={itemClass}
          onClick={() => {
            setMenu(null);
            if (!navigator.clipboard?.writeText) return;
            void navigator.clipboard
              .writeText(selectedText)
              .then(() => {
                deleteEditableSelection(element);
              })
              .catch((err) => {
                console.error("Failed to cut to clipboard:", err);
              });
          }}
        >
          <ScissorsIcon className="size-4" />
          <span>Cut</span>
        </button>
        <button
          type="button"
          role="menuitem"
          disabled={!hasSelection}
          className={itemClass}
          onClick={() => copyText(selectedText)}
        >
          <CopyIcon className="size-4" />
          <span>Copy</span>
        </button>
        <button
          type="button"
          role="menuitem"
          disabled={!canEdit}
          className={itemClass}
          onClick={() => {
            setMenu(null);
            void navigator.clipboard
              ?.readText()
              .then((text) => {
                if (text) insertIntoEditable(element, text);
              })
              .catch((err) => {
                console.error("Failed to read clipboard:", err);
              });
          }}
        >
          <ClipboardPasteIcon className="size-4" />
          <span>Paste</span>
        </button>
        <button
          type="button"
          role="menuitem"
          className={itemClass}
          onClick={() => {
            setMenu(null);
            selectAllInEditable(element);
          }}
        >
          <TextSelectIcon className="size-4" />
          <span>Select all</span>
        </button>
        {isComposer && canEdit && (
          <>
            <div role="separator" className="-mx-1 my-1 h-px bg-border/60" />
            <button
              type="button"
              role="menuitem"
              className={itemClass}
              onClick={() => {
                setMenu(null);
                insertIntoEditable(element, "$", true);
              }}
            >
              <SparklesIcon className="size-4" />
              <span>Add skill</span>
              <MutedCaption className="ml-auto font-mono">$</MutedCaption>
            </button>
            <button
              type="button"
              role="menuitem"
              className={itemClass}
              onClick={() => {
                setMenu(null);
                insertIntoEditable(element, "@", true);
              }}
            >
              <BotIcon className="size-4" />
              <span>Add agent</span>
              <MutedCaption className="ml-auto font-mono">@</MutedCaption>
            </button>
            <button
              type="button"
              role="menuitem"
              className={itemClass}
              onClick={() => {
                setMenu(null);
                insertIntoEditable(element, "#", true);
              }}
            >
              <ClipboardListIcon className="size-4" />
              <span>Mention task</span>
              <MutedCaption className="ml-auto font-mono">#</MutedCaption>
            </button>
            {attachButton && (
              <button
                type="button"
                role="menuitem"
                className={itemClass}
                onClick={() => {
                  setMenu(null);
                  attachButton.click();
                }}
              >
                <PaperclipIcon className="size-4" />
                <span>Attach files</span>
              </button>
            )}
          </>
        )}
      </div>
    );
  }

  const hasTopSection = Boolean(menu.href) || menu.selectedText.length > 0;
  const hasCodeOrFile = Boolean(menu.codeText) || Boolean(menu.file);

  return (
    <div
      ref={menuRef}
      role="menu"
      data-slot="global-context-menu"
      style={{ left: menu.x, top: menu.y }}
      className="fixed z-[70] flex min-w-44 flex-col gap-0.5 rounded-2xl border border-popover-border bg-menu p-1.5 text-foreground !shadow-md"
    >
      {menu.href && (
        <>
          <button
            type="button"
            role="menuitem"
            className={itemClass}
            onClick={() => openTarget(menu.href!)}
          >
            <ExternalLinkIcon className="size-4" />
            <span>Open link</span>
          </button>
          <button
            type="button"
            role="menuitem"
            className={itemClass}
            onClick={() => copyText(menu.href!)}
          >
            <Link2Icon className="size-4" />
            <span>Copy link</span>
          </button>
        </>
      )}
      {menu.selectedText.length > 0 && (
        <button
          type="button"
          role="menuitem"
          className={itemClass}
          onClick={() => copyText(menu.selectedText)}
        >
          <CopyIcon className="size-4" />
          <span>Copy</span>
        </button>
      )}
      {hasTopSection && hasCodeOrFile && (
        <div role="separator" className="-mx-1 my-1 h-px bg-border/60" />
      )}
      {menu.codeText && (
        <button
          type="button"
          role="menuitem"
          className={itemClass}
          onClick={() => copyText(menu.codeText!)}
        >
          <Code2Icon className="size-4" />
          <span>Copy code</span>
        </button>
      )}
      {menu.file && (
        <>
          <button
            type="button"
            role="menuitem"
            className={itemClass}
            onClick={() => copyText(menu.file!.path)}
          >
            <FileCodeIcon className="size-4" />
            <span>Copy path</span>
          </button>
          {isLocal && (
            <button
              type="button"
              role="menuitem"
              className={itemClass}
              onClick={() => openTarget(menu.file!.path, menu.file!.cwd)}
            >
              <FolderOpenIcon className="size-4" />
              <span>Open file</span>
            </button>
          )}
        </>
      )}
      {(hasTopSection || hasCodeOrFile) && menu.message && (
        <div role="separator" className="-mx-1 my-1 h-px bg-border/60" />
      )}
      {menu.message && (
        <>
          <button
            type="button"
            role="menuitem"
            className={itemClass}
            onClick={() => copyText(menu.message!.text)}
          >
            <MessageSquareTextIcon className="size-4" />
            <span>Copy message</span>
          </button>
          {menu.message.editButton && (
            <button
              type="button"
              role="menuitem"
              className={itemClass}
              onClick={() => {
                const btn = menu.message?.editButton;
                setMenu(null);
                btn?.click();
              }}
            >
              <PencilIcon className="size-4" />
              <span>Rewind &amp; edit</span>
            </button>
          )}
          {menu.message.resendButton && (
            <button
              type="button"
              role="menuitem"
              className={itemClass}
              onClick={() => {
                const btn = menu.message?.resendButton;
                setMenu(null);
                btn?.click();
              }}
            >
              <RotateCcwIcon className="size-4" />
              <span>Resend from here</span>
            </button>
          )}
        </>
      )}
    </div>
  );
}
