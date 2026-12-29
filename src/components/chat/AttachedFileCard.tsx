import { useState } from "react";
import { ChevronRightIcon } from "lucide-react";
import { fileIconFor } from "../../lib/fileIcons";
import {
  fileTypeBadge,
  formatFileSize,
  type ParsedAttachedFile,
} from "../../lib/fileAttachments";
import { MutedCaption } from "../MutedCaption";
import { Button } from "../ui/button";
import { cn } from "../lib/utils";

const HEADER_WALL =
  "border-0 h-auto px-0 justify-start whitespace-normal transition-none select-auto text-[length:inherit] hover:bg-transparent aria-expanded:bg-transparent";

/**
 * Renders one attached non-image file inside a sent user message in the chat
 * stream: colored file-type icon, filename, type/size metadata, and (for text
 * files) a clean collapsible preview so code/logs stay inspectable without
 * flooding the chat column.
 */
export function AttachedFileCard({ file }: { file: ParsedAttachedFile }) {
  const [open, setOpen] = useState(false);
  const { icon: Icon, className: iconClass } = fileIconFor(file.name);
  const badge = fileTypeBadge(file.name, file.mimeType);
  const size = formatFileSize(file.sizeBytes);
  const hasPreview =
    file.kind === "text" &&
    typeof file.previewText === "string" &&
    file.previewText.length > 0;

  const headerContent = (
    <>
      <span
        aria-hidden="true"
        className="flex size-8 shrink-0 items-center justify-center rounded-xl bg-composer"
      >
        <Icon className={cn("size-4 shrink-0", iconClass)} />
      </span>
      <span className="flex min-w-0 flex-1 flex-col text-left">
        <span
          className="truncate text-ui-sm font-medium text-foreground"
          title={file.path ?? file.name}
        >
          {file.name}
        </span>
        <MutedCaption className="flex items-center gap-1.5">
          <span>{badge}</span>
          <span aria-hidden="true">·</span>
          <span>{size}</span>
          {file.truncated && (
            <>
              <span aria-hidden="true">·</span>
              <span>preview</span>
            </>
          )}
        </MutedCaption>
      </span>
      {hasPreview && (
        <ChevronRightIcon
          aria-hidden="true"
          className={cn(
            "ml-1 size-4 shrink-0 text-foreground-subtlest transition-transform",
            open ? "rotate-90" : "rotate-0",
          )}
        />
      )}
    </>
  );

  return (
    <div
      data-testid="attached-file-card"
      className={cn(
        "rounded-2xl border border-m3-outline-variant/60 bg-input px-3 py-2",
        open ? "w-full max-w-full" : "max-w-full",
      )}
    >
      {hasPreview ? (
        <Button
          type="button"
          variant="ghost"
          size="default"
          onClick={() => setOpen((o) => !o)}
          aria-expanded={open}
          aria-label={`Toggle preview for ${file.name}`}
          className={cn(HEADER_WALL, "flex w-full items-center gap-2.5 text-left")}
        >
          {headerContent}
        </Button>
      ) : (
        <div className="flex items-center gap-2.5">{headerContent}</div>
      )}
      {open && hasPreview && (
        <pre
          data-testid="attached-file-preview"
          className="mt-2 max-h-56 overflow-auto whitespace-pre-wrap rounded-xl bg-composer/70 p-2.5 font-mono text-ui-xs text-foreground-subtle [overflow-wrap:anywhere]"
        >
          {file.previewText}
        </pre>
      )}
    </div>
  );
}
