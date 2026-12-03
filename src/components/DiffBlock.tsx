import { memo, useEffect, useMemo, useState } from "react";
import { bundledLanguages, type BundledLanguage, type ThemedToken } from "shiki";
import { parseDiffStats } from "../lib/diff";
import { fileIconFor } from "../lib/fileIcons";
import { paletteFor, paletteModeFor, shikiThemeFor } from "../lib/palettes";
import { modeOf } from "../lib/theme";
import { parseDiffLines, shikiLangForPath, type DiffRow } from "../lib/toolDiff";
import { useSettings } from "../store/settings";
import { getShikiHighlighter } from "./AgentMarkdown";
import DiffCount from "./DiffCount";
import { cn } from "./lib/utils";

/**
 * Counts `DiffBlock` render executions for `DiffBlock.test.tsx`'s memo
 * regression (the component is a leaf with no child component to mock,
 * so the suite's child-mock memo test is impossible here): the memo
 * skips this body entirely on an identical-props re-render.
 *
 * TEST-ONLY STATE, DEAD-CODED OUT OF THE SHIPPED BUNDLE. The increment runs
 * only under vitest (`MODE === "test"`), so production pays nothing but the
 * one comparison, and the unbounded module global never accumulates in a user
 * session. `import.meta.env` exists because `src/vite-env.d.ts` carries
 * `/// <reference types="vite/client" />`; the `?.` guard is the cheap
 * insurance for an environment that strips the env object (a plain `esbuild`
 * transform of this file, e.g.), which would otherwise throw on the read
 * inside a render. Gating it on `MODE` rather than `DEV` matters: a production
 * `vite build` runs with `MODE === "production"`, so the counter stays off
 * there, and vitest reports `MODE === "test"`, so the regression test keeps
 * counting — which is what keeps that test a proof and not a decoration.
 */
let renderCount = 0;
export const diffBlockRenderCount = (): number => renderCount;

/** Cap Shiki tokenization on massive generated diffs to keep expansion instant. */
const MAX_HIGHLIGHT_LINES = 600;

/**
 * Inner Shiki-highlighted diff renderer. Kept separate from the memoized
 * `DiffBlock` shell so async token resolution updates only this subtree and
 * never causes the outer `memo(DiffBlock)` render counter to tick on unchanged
 * `(path, patch)` props.
 */
function ShikiDiffView({ path, patch }: { path: string; patch: string }) {
  const palette = useSettings((s) => s.settings?.palette ?? "default");
  const theme = useSettings((s) => s.settings?.theme ?? "dark");
  const shikiMode = paletteModeFor(paletteFor(palette), modeOf(theme));
  const shikiTheme = shikiThemeFor(palette, shikiMode);

  const rows = useMemo(() => parseDiffLines(patch), [patch]);
  const stats = useMemo(() => parseDiffStats(patch), [patch]);
  const lang = useMemo(() => shikiLangForPath(path), [path]);
  const descriptor = useMemo(() => fileIconFor(path), [path]);
  const Icon = descriptor.icon;

  const hasLineNumbers = useMemo(
    () => rows.some((r) => r.oldLine !== undefined || r.newLine !== undefined),
    [rows],
  );

  // Map each row index to its Shiki token line once highlighted.
  const [tokenMap, setTokenMap] = useState<Map<number, ThemedToken[]> | null>(null);

  useEffect(() => {
    const codeRows = rows.filter((r) => r.kind !== "hunk");
    if (
      lang === "plaintext" ||
      codeRows.length === 0 ||
      codeRows.length > MAX_HIGHLIGHT_LINES
    ) {
      setTokenMap(null);
      return;
    }

    let cancelled = false;
    void (async () => {
      try {
        const highlighter = await getShikiHighlighter();
        if (cancelled) return;

        let effectiveLang = lang;
        if (!highlighter.getLoadedLanguages().includes(effectiveLang)) {
          if (effectiveLang in bundledLanguages) {
            await highlighter.loadLanguage(effectiveLang as BundledLanguage);
          } else {
            effectiveLang = "plaintext";
          }
        }
        if (cancelled || effectiveLang === "plaintext") return;

        // Tokenize old (`ctx` + `del`) and new (`ctx` + `add`) sides separately
        // so multi-line comments, strings, and JSX keep accurate syntax state.
        const oldIndices: number[] = [];
        const oldLines: string[] = [];
        const newIndices: number[] = [];
        const newLines: string[] = [];

        rows.forEach((row, idx) => {
          if (row.kind === "del") {
            oldIndices.push(idx);
            oldLines.push(row.content);
          } else if (row.kind === "add") {
            newIndices.push(idx);
            newLines.push(row.content);
          } else if (row.kind === "ctx") {
            oldIndices.push(idx);
            oldLines.push(row.content);
            newIndices.push(idx);
            newLines.push(row.content);
          }
        });

        const nextMap = new Map<number, ThemedToken[]>();
        const opts = {
          lang: effectiveLang as BundledLanguage,
          theme: shikiTheme,
        };

        if (oldLines.length > 0) {
          const oldTokens = highlighter.codeToTokens(oldLines.join("\n"), opts).tokens;
          oldIndices.forEach((rowIdx, i) => {
            if (oldTokens[i]) nextMap.set(rowIdx, oldTokens[i]);
          });
        }
        if (newLines.length > 0) {
          const newTokens = highlighter.codeToTokens(newLines.join("\n"), opts).tokens;
          newIndices.forEach((rowIdx, i) => {
            if (newTokens[i]) nextMap.set(rowIdx, newTokens[i]);
          });
        }

        if (!cancelled) {
          setTokenMap(nextMap);
        }
      } catch {
        if (!cancelled) setTokenMap(null);
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [rows, lang, shikiTheme]);

  const hasStats = stats.additions > 0 || stats.deletions > 0;
  const highlighted = tokenMap !== null;

  return (
    <div
      className="overflow-hidden rounded-lg border border-border bg-panel"
      data-testid="diff-block"
    >
      <div className="flex items-center justify-between gap-2 border-b border-border bg-panel px-3 py-1.5">
        <span className="flex min-w-0 items-center gap-1.5">
          <Icon className={cn("size-3.5 shrink-0", descriptor.className)} />
          <span
            className="truncate font-mono text-ui-sm text-foreground-subtle"
            title={path}
          >
            {path}
          </span>
        </span>
        {hasStats && (
          <DiffCount stat={{ added: stats.additions, removed: stats.deletions }} />
        )}
      </div>

      {rows.length === 0 ? (
        <div className="px-3 py-2 font-mono text-ui-sm text-foreground-subtlest">
          Empty file.
        </div>
      ) : (
        <div
          className="max-h-96 overflow-y-auto overflow-x-hidden py-1 font-mono text-sm leading-5"
          data-testid="diff-block-body"
          data-shiki-diff={highlighted ? "true" : "false"}
        >
          <div className="min-w-0 w-full">
            {rows.map((row, idx) => (
              <DiffRowLine
                key={idx}
                row={row}
                tokens={tokenMap?.get(idx)}
                hasLineNumbers={hasLineNumbers}
              />
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

function DiffRowLine({
  row,
  tokens,
  hasLineNumbers,
}: {
  row: DiffRow;
  tokens: ThemedToken[] | undefined;
  hasLineNumbers: boolean;
}) {
  if (row.kind === "hunk") {
    return (
      <div className="border-l-2 border-transparent bg-surface/60 px-3 py-0.5 text-ui-xs text-icon-blue whitespace-pre-wrap break-words select-none">
        {row.content}
      </div>
    );
  }

  const isAdd = row.kind === "add";
  const isDel = row.kind === "del";

  const rowBg = isAdd
    ? "border-diff-added bg-diff-added/12"
    : isDel
      ? "border-diff-removed bg-diff-removed/12"
      : "border-transparent";

  const gutterCls = isAdd
    ? "text-diff-added/70"
    : isDel
      ? "text-diff-removed/70"
      : "text-foreground-subtlest/60";

  const sigilCls = isAdd
    ? "text-diff-added font-semibold"
    : isDel
      ? "text-diff-removed font-semibold"
      : "text-foreground-subtlest";

  const fallbackTextCls = isAdd
    ? "text-diff-added"
    : isDel
      ? "text-diff-removed"
      : "text-foreground-subtle";

  return (
    <div className={cn("flex min-w-0 border-l-2 pr-3", rowBg)}>
      {hasLineNumbers && (
        <span
          aria-hidden="true"
          className={cn(
            "flex shrink-0 select-none gap-1.5 pl-2.5 pr-2 text-right text-ui-xs leading-5",
            gutterCls,
          )}
        >
          <span className="w-7">{row.oldLine ?? ""}</span>
          <span className="w-7">{row.newLine ?? ""}</span>
        </span>
      )}
      <div
        data-testid="diff-line-code"
        className={cn(
          "min-w-0 flex-1 whitespace-pre-wrap break-words [overflow-wrap:anywhere]",
          !hasLineNumbers && "pl-2.5",
          !tokens && fallbackTextCls,
        )}
      >
        {tokens ? (
          <>
            {row.sigil !== "" && <span className={sigilCls}>{row.sigil}</span>}
            {tokens.length === 0
              ? " "
              : tokens.map((tok, j) => (
                  <span
                    key={j}
                    style={tok.color ? { color: tok.color } : undefined}
                  >
                    {tok.content}
                  </span>
                ))}
          </>
        ) : (
          `${row.sigil}${row.content}` || " "
        )}
      </div>
    </div>
  );
}

/**
 * Renders a unified patch string with Shiki syntax highlighting and line-level
 * red/green diff tinting.
 *
 * Memoized at the export below (issue #155): both props are strings, so `memo`'s
 * shallow compare is a VALUE compare, and a re-render carrying the identical
 * patch skips the render body entirely.
 */
function DiffBlock({
  path,
  patch,
}: {
  path: string;
  patch: string;
}) {
  if (import.meta.env?.MODE === "test") renderCount += 1;
  return <ShikiDiffView path={path} patch={patch} />;
}

export default memo(DiffBlock);
