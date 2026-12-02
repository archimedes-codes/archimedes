import type { DiffRef, ToolCallUiStatus } from "./sessionTypes";
import { unifiedPatch } from "./diff";
import { basenameOfPath } from "./paths";

export type DiffRowKind = "hunk" | "add" | "del" | "ctx";

export interface DiffRow {
  kind: DiffRowKind;
  /** The full raw line as it appears in the patch. */
  raw: string;
  /** Leading diff marker (`+`, `-`, or ` `) for code lines; empty for hunks. */
  sigil: "" | "+" | "-" | " ";
  /** Line content without the leading diff marker. */
  content: string;
  /** 1-based line number in the old file (context and deletion rows). */
  oldLine?: number;
  /** 1-based line number in the new file (context and addition rows). */
  newLine?: number;
}

const HUNK_RE = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/;

/**
 * Parse a unified diff string into renderable rows with tracked old/new line
 * numbers. Metadata headers (`diff --git`, `index`, `---`, `+++`) that appear
 * before the first `@@` hunk are omitted because the DiffBlock header already
 * displays the file path; raw line fragments with no `@@` header are preserved
 * verbatim so single-line synthetic patches still render cleanly.
 */
export function parseDiffLines(patch: string): DiffRow[] {
  if (!patch) return [];
  const rawLines = patch.split("\n");
  // Drop a single trailing empty string caused by a trailing newline in the patch.
  if (rawLines.length > 0 && rawLines[rawLines.length - 1] === "") {
    rawLines.pop();
  }

  const rows: DiffRow[] = [];
  let hunkSeen = false;
  let sawFileHeader = false;
  let oldLine = 0;
  let newLine = 0;

  for (const raw of rawLines) {
    if (!hunkSeen) {
      if (
        raw.startsWith("diff --git ") ||
        raw.startsWith("index ") ||
        raw.startsWith("--- ") ||
        raw.startsWith("+++ ")
      ) {
        sawFileHeader = true;
        continue;
      }
      // `unifiedPatch` inserts an empty separator line between `+++ …` and `@@`.
      if (sawFileHeader && raw === "") {
        continue;
      }
    }

    const hunkMatch = HUNK_RE.exec(raw);
    if (hunkMatch) {
      hunkSeen = true;
      oldLine = Number.parseInt(hunkMatch[1], 10);
      newLine = Number.parseInt(hunkMatch[2], 10);
      rows.push({ kind: "hunk", raw, sigil: "", content: raw });
      continue;
    }

    if (raw === "\\ No newline at end of file") {
      continue;
    }

    if (raw.startsWith("+")) {
      const row: DiffRow = {
        kind: "add",
        raw,
        sigil: "+",
        content: raw.slice(1),
        ...(hunkSeen ? { newLine } : {}),
      };
      if (hunkSeen) newLine += 1;
      rows.push(row);
    } else if (raw.startsWith("-")) {
      const row: DiffRow = {
        kind: "del",
        raw,
        sigil: "-",
        content: raw.slice(1),
        ...(hunkSeen ? { oldLine } : {}),
      };
      if (hunkSeen) oldLine += 1;
      rows.push(row);
    } else if (raw.startsWith(" ")) {
      const row: DiffRow = {
        kind: "ctx",
        raw,
        sigil: " ",
        content: raw.slice(1),
        ...(hunkSeen ? { oldLine, newLine } : {}),
      };
      if (hunkSeen) {
        oldLine += 1;
        newLine += 1;
      }
      rows.push(row);
    } else {
      const row: DiffRow = {
        kind: "ctx",
        raw,
        sigil: " ",
        content: raw,
        ...(hunkSeen ? { oldLine, newLine } : {}),
      };
      if (hunkSeen) {
        oldLine += 1;
        newLine += 1;
      }
      rows.push(row);
    }
  }

  return rows;
}

const EXT_TO_SHIKI_LANG: Record<string, string> = {
  ts: "typescript",
  mts: "typescript",
  cts: "typescript",
  tsx: "tsx",
  js: "javascript",
  mjs: "javascript",
  cjs: "javascript",
  jsx: "jsx",
  rs: "rust",
  py: "python",
  json: "json",
  jsonc: "jsonc",
  jsonl: "json",
  toml: "toml",
  yaml: "yaml",
  yml: "yaml",
  sh: "bash",
  bash: "bash",
  zsh: "bash",
  css: "css",
  scss: "scss",
  sass: "sass",
  html: "html",
  htm: "html",
  md: "markdown",
  markdown: "markdown",
  mdx: "mdx",
  go: "go",
  sql: "sql",
  java: "java",
  kt: "kotlin",
  swift: "swift",
  c: "c",
  h: "c",
  cpp: "cpp",
  cc: "cpp",
  cxx: "cpp",
  hpp: "cpp",
  cs: "csharp",
  php: "php",
  rb: "ruby",
  lua: "lua",
  zig: "zig",
  xml: "xml",
  svg: "xml",
  vue: "vue",
  svelte: "svelte",
  graphql: "graphql",
  gql: "graphql",
  ini: "ini",
  dockerfile: "dockerfile",
};

const BASENAME_TO_SHIKI_LANG: Record<string, string> = {
  dockerfile: "dockerfile",
  makefile: "makefile",
  gnumakefile: "makefile",
};

/** Resolve a Shiki language id from a file path, falling back to `plaintext`. */
export function shikiLangForPath(path: string): string {
  const name = basenameOfPath(path).toLowerCase();
  if (name in BASENAME_TO_SHIKI_LANG) {
    return BASENAME_TO_SHIKI_LANG[name];
  }
  const dot = name.lastIndexOf(".");
  if (dot >= 0 && dot < name.length - 1) {
    const ext = name.slice(dot + 1);
    if (ext in EXT_TO_SHIKI_LANG) {
      return EXT_TO_SHIKI_LANG[ext];
    }
  }
  return "plaintext";
}

function asRecord(v: unknown): Record<string, unknown> | undefined {
  return typeof v === "object" && v !== null ? (v as Record<string, unknown>) : undefined;
}

function readString(obj: Record<string, unknown> | undefined, ...keys: string[]): string | undefined {
  if (!obj) return undefined;
  for (const key of keys) {
    const val = obj[key];
    if (typeof val === "string") return val;
  }
  return undefined;
}

function stripPatchHeaders(patch: string): string {
  const lines = patch.split("\n");
  const idx = lines.findIndex((l) => l.startsWith("@@"));
  return idx >= 0 ? lines.slice(idx).join("\n") : patch;
}

function synthesizeEditPatch(
  path: string,
  input: Record<string, unknown>,
): string | undefined {
  const edits = input.edits;
  if (Array.isArray(edits) && edits.length > 0) {
    const hunks: string[] = [];
    for (const rawEdit of edits) {
      const edit = asRecord(rawEdit);
      if (!edit) continue;
      const oldText = readString(edit, "oldText", "old_text");
      const newText = readString(edit, "newText", "new_text");
      if (oldText === undefined && newText === undefined) continue;
      const single = unifiedPatch(path, oldText ?? "", newText ?? "");
      hunks.push(hunks.length === 0 ? single : stripPatchHeaders(single));
    }
    return hunks.length > 0 ? hunks.join("\n") : undefined;
  }

  const oldText = readString(input, "oldText", "old_text");
  const newText = readString(input, "newText", "new_text");
  if (oldText !== undefined || newText !== undefined) {
    return unifiedPatch(path, oldText ?? "", newText ?? "");
  }
  return undefined;
}

/**
 * Derive a renderable `DiffRef` for `edit` and `write` tool calls so expanding
 * them shows a syntax-highlighted diff view instead of raw byte-count JSON.
 *
 * Precedence:
 *  1. An explicit `diff` prop attached by the transcript reducer always wins.
 *  2. Failed `edit` / `write` calls return `undefined` so the card displays
 *     the failure message instead of pretending the change landed.
 *  3. `edit` prefers the authoritative unified diff in `rawOutput.details.diff`
 *     (which carries real file line numbers and context) and falls back to
 *     synthesizing a patch from `rawInput.edits` (or `oldText`/`newText`).
 *  4. `write` synthesizes an all-additions patch from `rawInput.content`.
 */
export function resolveToolDiff(
  title: string,
  diff: DiffRef | undefined,
  rawInput: unknown,
  rawOutput: unknown,
  status: ToolCallUiStatus,
): DiffRef | undefined {
  if (diff) return diff;
  if (status === "failed") return undefined;
  if (title !== "edit" && title !== "write") return undefined;

  const input = asRecord(rawInput);
  const output = asRecord(rawOutput);
  const details = asRecord(output?.details);

  const path =
    readString(input, "path") ??
    readString(details, "path");
  if (!path) return undefined;

  if (title === "edit") {
    const detailsDiff = readString(details, "diff");
    if (detailsDiff && detailsDiff.trim() !== "") {
      return { path, patch: detailsDiff };
    }
    if (input) {
      const synthesized = synthesizeEditPatch(path, input);
      if (synthesized) return { path, patch: synthesized };
    }
    return undefined;
  }

  // `write` (file create / overwrite)
  const content = readString(input, "content");
  if (content !== undefined) {
    return { path, patch: unifiedPatch(path, null, content) };
  }
  return undefined;
}
