import { useState } from "react";
import type { DiffRef, StreamingToolArgs, ToolCallUiStatus } from "../store/sessions";
import {
  fileSummaries,
  normalizeToolOutput,
  readLineRange,
} from "../lib/toolOutput";
import {
  streamingEditStat,
  streamingPreviewText,
  streamingProgressLabel,
} from "../lib/streamingToolProgress";
import { resolveToolDiff } from "../lib/toolDiff";
import FileChip from "./FileChip";
import DiffCount from "./DiffCount";
import DiffBlock from "./DiffBlock";
import { ToolCallCardHeader } from "./ToolCallCardHeader";
import { linkifyText } from "./linkify";
import { useSpaceCwd } from "./SpaceCwd";
import { cn } from "./lib/utils";
import { externalOpen } from "../lib/tauri";

const SHELL_TOOLS = new Set(["bash", "powershell", "sudo_exec"]);

/**
 * One `h-8` tool row in the ZCode style: a static per-tool icon + a
 * past-tense verb (shimmer — `animated-gradient-text` — while running;
 * the past tense is the "done" signal, no check icon) + the primary
 * text (a file chip for read/write/edit, the command in `font-sans`
 * for shell tools, the `summarizeToolCall` summary otherwise) + a
 * `+N -M` change stat (edit only) + a red `Failed` word with a
 * dotted-underline tooltip (error text + copy) on failure + a hover
 * chevron. Expandable body: the diff via `DiffBlock` when present — the
 * edit view is deliberately INERT, no anchor — else a `rounded-xl bg-panel`
 * panel: a `$` prompt + mono command for shell tools, the file chip + stat
 * for file tools (the ONLY clickable `FileChip` — the row sits outside the
 * header button), then the normalized `rawOutput` (scrollable, capped at 20k
 * chars) run through `linkifyText` so a URL the tool printed is openable, or
 * the muted `No output.` line.
 */
export default function ToolCallCard({
  title,
  status,
  diff,
  rawInput,
  rawOutput,
  streamingArgs,
}: {
  title: string;
  status: ToolCallUiStatus;
  diff?: DiffRef;
  rawInput?: unknown;
  rawOutput?: unknown;
  streamingArgs?: StreamingToolArgs;
}) {
  const [open, setOpen] = useState(false);
  // The Space folder to resolve a relative file path against (hoisted — a hook
  // may not sit inside the conditional JSX branch that renders the chip).
  const cwd = useSpaceCwd();
  // NO auto-open. A single `write`/`edit` card used to open ITSELF once on the
  // `pending → finished` edge (ZCode's one-shot `autoOpen`, "the user sees the
  // result without clicking"), and `ChangesGroupCard` mirrored it for a RUN of
  // them — so a turn that touched several files left their diffs open on
  // arrival and pushed everything below down, and the transcript read as a wall
  // of patches rather than as a list of what happened. The header row carries
  // the same information at a glance (verb + path + `+N -M`), and the body is
  // one click away — the disclosure below is unchanged.
  const files = fileSummaries(title, rawInput);
  const stat = streamingEditStat(title, rawInput, streamingArgs);
  const streamingLabel = streamingProgressLabel(title, rawInput, streamingArgs);
  const range = readLineRange(rawInput);
  const isShell = SHELL_TOOLS.has(title);
  const command =
    isShell && typeof rawInput === "object" && rawInput !== null
      ? ((rawInput as Record<string, unknown>).command as string | undefined)
      : undefined;
  // Defer diff derivation and output normalization until the card is expanded:
  // the body is the only consumer, and computing patches or serializing large
  // results on every streaming render while collapsed is wasted work.
  const resolvedDiff = open
    ? resolveToolDiff(title, diff, rawInput, rawOutput, status)
    : undefined;
  const output =
    open && !resolvedDiff
      ? normalizeToolOutput(rawOutput, status === "failed", title)
      : undefined;
  const livePreview =
    open && !resolvedDiff && output === undefined
      ? streamingPreviewText(title, rawInput, streamingArgs)
      : undefined;

  const primaryFilePath = files[0]?.path ?? resolvedDiff?.path;

  return (
    <div
      className="flex w-full flex-col"
      data-file-path={primaryFilePath}
      data-file-cwd={primaryFilePath ? (cwd ?? undefined) : undefined}
    >
      <ToolCallCardHeader
        title={title}
        status={status}
        rawInput={rawInput}
        rawOutput={rawOutput}
        open={open}
        onToggle={() => setOpen((o) => !o)}
        files={files}
        stat={stat}
        range={range}
        isShell={isShell}
        command={command}
        streamingLabel={streamingLabel}
      />
      {open && (
        <div
          className={cn(
            "mt-1 rounded-xl bg-panel",
            resolvedDiff ? "p-2" : "px-4 py-3",
          )}
        >
          {resolvedDiff ? (
            [resolvedDiff, ...(resolvedDiff.additional ?? [])].map((file, index) => (
              <div
                key={`${index}:${file.path}`}
                data-file-path={file.path}
                data-file-cwd={cwd ?? undefined}
              >
                <DiffBlock path={file.path} patch={file.patch} />
              </div>
            ))
          ) : (
            <>
              {(isShell && typeof command === "string" || files.length > 0) && (
                <div className="mb-2 space-y-1">
                  {isShell && typeof command === "string" && command !== "" && (
                    <div className="flex items-start gap-2 font-sans text-ui-base text-foreground">
                      <span className="shrink-0 text-foreground-subtle">$</span>
                      <pre className="block min-w-0 max-h-15 flex-1 overflow-auto whitespace-pre-wrap break-words font-mono">
                        {linkifyText(command)}
                      </pre>
                    </div>
                  )}
                  {files.length > 0 && (
                    <div
                      data-testid="tool-call-file-row"
                      className="flex min-w-0 overflow-hidden items-center gap-2"
                    >
                      <FileChip
                        path={files[0].path}
                        onOpen={() => void externalOpen(files[0].path, cwd)}
                      />
                      {range && (
                        <span className="shrink-0 text-ui-sm text-foreground-subtlest">
                          {range}
                        </span>
                      )}
                      {stat && <DiffCount stat={stat} />}
                    </div>
                  )}
                </div>
              )}
              {output !== undefined ? (
                <div>
                  {/* Linkified AFTER the cap, so the truncation the tests pin
                      is unchanged (and a URL cut in half by the cap does not
                      become a wrong link). No `useMemo`: re-splitting a
                      ≤ 20 000-char string on a status change is not a cost
                      worth the wrong-deps risk. */}
                  <pre className="font-mono max-h-80 overflow-auto whitespace-pre-wrap [overflow-wrap:anywhere] text-ui-sm">
                    {linkifyText(
                      output.length > 20000
                        ? output.slice(0, 20000) + "…"
                        : output,
                    )}
                  </pre>
                  {output.length > 20000 && (
                    <p className="text-ui-sm text-foreground-subtlest">
                      … (truncated — {output.length} chars total)
                    </p>
                  )}
                </div>
              ) : livePreview ? (
                <pre className="font-mono max-h-80 overflow-auto whitespace-pre-wrap [overflow-wrap:anywhere] text-ui-sm">
                  {livePreview.text.length > 20000
                    ? livePreview.text.slice(0, 20000) + "…"
                    : livePreview.text}
                </pre>
              ) : streamingArgs ? (
                <p className="font-mono text-ui-base text-foreground-subtle">
                  Streaming arguments…
                </p>
              ) : (
                <p className="font-mono text-ui-base text-foreground-subtle">
                  No output.
                </p>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
}
