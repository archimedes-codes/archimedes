import type { ChatComposerAttachment } from "./chatAttachments";
import { inferAttachmentMimeType } from "./chatAttachmentMetadata";
import { basenameOfPath } from "./paths";
import { escapeAttr, unescapeAttr } from "./taskPrompt";
import type { AttachedFileInfo } from "./tauri";

export const INLINE_TEXT_MAX_BYTES = 32 * 1024;
export const PREVIEW_TEXT_MAX_BYTES = 4 * 1024;

const KNOWN_BINARY_EXTENSIONS = new Set([
  "pdf",
  "doc",
  "docx",
  "xls",
  "xlsx",
  "ppt",
  "pptx",
  "odt",
  "ods",
  "odp",
  "zip",
  "tar",
  "gz",
  "tgz",
  "bz2",
  "xz",
  "7z",
  "rar",
  "zst",
  "png",
  "jpg",
  "jpeg",
  "gif",
  "webp",
  "bmp",
  "ico",
  "tiff",
  "tif",
  "avif",
  "heic",
  "heif",
  "mp3",
  "wav",
  "ogg",
  "flac",
  "aac",
  "m4a",
  "mp4",
  "webm",
  "mov",
  "avi",
  "mkv",
  "wasm",
  "exe",
  "dll",
  "so",
  "dylib",
  "bin",
  "dmg",
  "iso",
  "img",
  "deb",
  "rpm",
  "msi",
  "pkg",
  "apk",
  "db",
  "sqlite",
  "sqlite3",
  "parquet",
  "arrow",
  "ttf",
  "otf",
  "woff",
  "woff2",
  "eot",
  "pyc",
  "pyo",
  "class",
  "jar",
  "o",
  "a",
  "lib",
  "obj",
]);

const VISION_IMAGE_EXTENSIONS = new Set(["png", "jpg", "jpeg", "gif", "webp"]);

export function isVisionImageExtension(pathOrName: string): boolean {
  const base = basenameOfPath(pathOrName);
  const dot = base.lastIndexOf(".");
  if (dot < 0) return false;
  return VISION_IMAGE_EXTENSIONS.has(base.slice(dot + 1).toLowerCase());
}

export function isImageAttachment(att: ChatComposerAttachment): boolean {
  return (att.kind ?? "image") === "image";
}

export function isFileAttachment(att: ChatComposerAttachment): boolean {
  return att.kind === "file";
}

export function hasSendableAttachments(
  attachments: readonly ChatComposerAttachment[],
  imageCapable: boolean,
): boolean {
  return attachments.some((att) =>
    isFileAttachment(att) ? true : imageCapable,
  );
}

export function formatFileSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "0 B";
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb < 10 ? kb.toFixed(1) : Math.round(kb)} KB`;
  const mb = kb / 1024;
  if (mb < 1024) return `${mb < 10 ? mb.toFixed(1) : Math.round(mb)} MB`;
  const gb = mb / 1024;
  return `${gb < 10 ? gb.toFixed(1) : Math.round(gb)} GB`;
}

export function fileTypeBadge(filename: string, mimeType?: string): string {
  const base = basenameOfPath(filename);
  const dot = base.lastIndexOf(".");
  if (dot > 0 && dot < base.length - 1) {
    const ext = base.slice(dot + 1).toUpperCase();
    if (ext.length <= 6) return ext;
  }
  if (mimeType) {
    const sub = mimeType.split("/")[1]?.split(";")[0]?.trim().toUpperCase();
    if (sub && sub !== "OCTET-STREAM" && sub.length <= 8) return sub;
  }
  return "FILE";
}

export function attachedFileInfoToComposerAttachment(
  info: AttachedFileInfo,
): ChatComposerAttachment {
  return {
    id: crypto.randomUUID(),
    kind: "file",
    filename: info.name,
    mimeType: info.mimeType,
    sizeBytes: info.sizeBytes,
    objectUrl: "",
    localPath: info.path,
    contentKind: info.kind === "text" ? "text" : "binary",
    textContent: info.textContent ?? undefined,
    truncated: info.truncated,
  };
}

function extensionOf(filename: string): string {
  const base = basenameOfPath(filename);
  const dot = base.lastIndexOf(".");
  return dot >= 0 ? base.slice(dot + 1).toLowerCase() : "";
}

function truncatePreviewText(text: string, maxChars: number): string {
  if (text.length <= maxChars) return text;
  const slice = text.slice(0, maxChars);
  const nl = slice.lastIndexOf("\n");
  if (nl >= Math.floor(maxChars / 2)) {
    return slice.slice(0, nl);
  }
  return slice;
}

/**
 * Inspect a browser `File` (drag-and-drop / clipboard) without reading huge
 * binaries into memory: slices at most 32 KiB + 1 byte and classifies as
 * `text` (full or bounded preview) or `binary`.
 */
export async function inspectDroppedFile(
  file: File,
): Promise<ChatComposerAttachment> {
  const filename = file.name || "attached-file";
  const rawMime = (file.type || inferAttachmentMimeType(filename))
    .split(";", 1)[0]!
    .trim()
    .toLowerCase();
  const ext = extensionOf(filename);

  if (KNOWN_BINARY_EXTENSIONS.has(ext)) {
    return {
      id: crypto.randomUUID(),
      kind: "file",
      filename,
      mimeType: rawMime || "application/octet-stream",
      sizeBytes: file.size,
      objectUrl: "",
      contentKind: "binary",
      truncated: false,
    };
  }

  let bytes: Uint8Array;
  try {
    const slice = file.slice(0, INLINE_TEXT_MAX_BYTES + 1);
    if (typeof slice.arrayBuffer === "function") {
      bytes = new Uint8Array(await slice.arrayBuffer());
    } else {
      const ab = await new Promise<ArrayBuffer>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () =>
          reader.result instanceof ArrayBuffer
            ? resolve(reader.result)
            : reject(new Error("failed to read file"));
        reader.onerror = () =>
          reject(reader.error ?? new Error("failed to read file"));
        reader.readAsArrayBuffer(slice);
      });
      bytes = new Uint8Array(ab);
    }
  } catch {
    return {
      id: crypto.randomUUID(),
      kind: "file",
      filename,
      mimeType: rawMime || "application/octet-stream",
      sizeBytes: file.size,
      objectUrl: "",
      contentKind: "binary",
      truncated: false,
    };
  }

  const exceeded = bytes.length > INLINE_TEXT_MAX_BYTES || file.size > INLINE_TEXT_MAX_BYTES;
  const sniff = exceeded ? bytes.subarray(0, INLINE_TEXT_MAX_BYTES) : bytes;

  if (sniff.includes(0)) {
    return {
      id: crypto.randomUUID(),
      kind: "file",
      filename,
      mimeType: rawMime || "application/octet-stream",
      sizeBytes: file.size,
      objectUrl: "",
      contentKind: "binary",
      truncated: false,
    };
  }

  let decoded: string | null = null;
  try {
    const decoder = new TextDecoder("utf-8", { fatal: true });
    // If we sliced mid-multibyte char on a truncated file, back off up to 3 trailing bytes.
    let end = sniff.length;
    for (let trim = 0; trim <= (exceeded ? 3 : 0) && end >= 0; trim++) {
      try {
        decoded = decoder.decode(sniff.subarray(0, end));
        break;
      } catch {
        end -= 1;
      }
    }
  } catch {
    decoded = null;
  }

  if (decoded === null) {
    return {
      id: crypto.randomUUID(),
      kind: "file",
      filename,
      mimeType: rawMime || "application/octet-stream",
      sizeBytes: file.size,
      objectUrl: "",
      contentKind: "binary",
      truncated: false,
    };
  }

  const finalMime =
    !rawMime || rawMime === "application/octet-stream" ? "text/plain" : rawMime;

  return {
    id: crypto.randomUUID(),
    kind: "file",
    filename,
    mimeType: finalMime,
    sizeBytes: file.size,
    objectUrl: "",
    contentKind: "text",
    textContent: exceeded
      ? truncatePreviewText(decoded, PREVIEW_TEXT_MAX_BYTES)
      : decoded,
    truncated: exceeded,
  };
}

/** One `<attached_file ...>...</attached_file>` block parsed from a user message. */
export interface ParsedAttachedFile {
  name: string;
  path?: string;
  mimeType: string;
  sizeBytes: number;
  kind: "text" | "binary";
  truncated: boolean;
  /** Clean display preview/content (without the synthetic `[Showing first ...]` notice). */
  previewText?: string;
  /** Raw inner body (retained verbatim for Edit/Resend round-tripping). */
  rawBody: string;
}

export function parsedAttachedFileToComposerAttachment(
  file: ParsedAttachedFile,
): ChatComposerAttachment {
  return {
    id: crypto.randomUUID(),
    kind: "file",
    filename: file.name,
    mimeType: file.mimeType,
    sizeBytes: file.sizeBytes,
    objectUrl: "",
    localPath: file.path,
    contentKind: file.kind,
    textContent: file.previewText,
    truncated: file.truncated,
  };
}

const OPENER_RE = /<attached_file(?=[ >])/gi;
const ESCAPED_OPENER_RE = /&lt;attached_file(?=[ >])/gi;
const CLOSER_RE = /<\/attached_file>/gi;
const ESCAPED_CLOSER_RE = /&lt;\/attached_file>/gi;

function escapeAttachedBody(raw: string): string {
  // Escape ampersands FIRST so an already-escaped literal such as
  // `&lt;/attached_file>` cannot be decoded a second time on the read side.
  // The tag escapes are deliberately narrow: the block grammar only needs to
  // protect its own opener/closer, while ampersands need a general escape.
  return raw
    .replace(/&/g, "&amp;")
    .replace(OPENER_RE, "&lt;attached_file")
    .replace(CLOSER_RE, "&lt;/attached_file>");
}

function unescapeAttachedBody(raw: string): string {
  // Decode ampersands LAST, after the tag forms have been restored. This is
  // the exact inverse of escapeAttachedBody: `&amp;lt;` becomes the literal
  // text `&lt;`, not a real `<`.
  return raw
    .replace(ESCAPED_CLOSER_RE, "</attached_file>")
    .replace(ESCAPED_OPENER_RE, "<attached_file")
    .replace(/&amp;/g, "&");
}

function buildTruncatedNotice(att: ChatComposerAttachment): string {
  const shown = att.textContent?.length ?? 0;
  const total = formatFileSize(att.sizeBytes);
  return att.localPath
    ? `[Showing first ${formatFileSize(shown)} of ${total}. Read the full file at ${att.localPath} with your file tools.]`
    : `[Showing first ${formatFileSize(shown)} of ${total}.]`;
}

function buildBinaryNotice(att: ChatComposerAttachment): string {
  const size = formatFileSize(att.sizeBytes);
  if (att.localPath) {
    return `[Binary file attached: ${att.filename} (${att.mimeType}, ${size}) at ${att.localPath}. Use your tools to inspect or process this file if needed.]`;
  }
  return `[Binary file attached: ${att.filename} (${att.mimeType}, ${size}). Local path unavailable because it was dropped from the browser; ask the user to attach it via the + picker if you need to read it from disk.]`;
}

/**
 * Format one staged file attachment into an `<attached_file>` block appended
 * AFTER mention expansion so code/text inside the file never triggers mentions.
 */
export function formatAttachedFileBlock(att: ChatComposerAttachment): string {
  const attrs: string[] = [`name="${escapeAttr(att.filename)}"`];
  if (att.localPath) attrs.push(`path="${escapeAttr(att.localPath)}"`);
  attrs.push(`mime="${escapeAttr(att.mimeType)}"`);
  attrs.push(`size="${Math.max(0, Math.floor(att.sizeBytes))}"`);
  const kind = att.contentKind === "text" ? "text" : "binary";
  attrs.push(`kind="${kind}"`);
  if (att.truncated) attrs.push(`truncated="true"`);

  const open = `<attached_file ${attrs.join(" ")}>`;
  let body: string;
  if (kind === "text") {
    const escapedText = escapeAttachedBody(att.textContent ?? "");
    body = att.truncated
      ? `${buildTruncatedNotice(att)}\n${escapedText}`
      : escapedText;
  } else {
    body = escapeAttachedBody(buildBinaryNotice(att));
  }

  return body ? `${open}\n${body}\n</attached_file>` : `${open}\n</attached_file>`;
}

export function buildAttachedFilesSuffix(
  attachments: readonly ChatComposerAttachment[],
): string {
  const files = attachments.filter(isFileAttachment);
  if (files.length === 0) return "";
  return files.map(formatAttachedFileBlock).join("\n\n");
}

export function attachFileBlocks(
  text: string,
  attachments: readonly ChatComposerAttachment[],
): string {
  const suffix = buildAttachedFilesSuffix(attachments);
  if (!suffix) return text;
  if (text.trim() === "") return suffix;
  return `${text}\n\n${suffix}`;
}

export function attachRawFileBlocks(
  text: string,
  rawBlock: string | null,
): string {
  if (!rawBlock) return text;
  if (text.trim() === "") return rawBlock;
  return `${text}\n\n${rawBlock}`;
}

const SINGLE_ATTACHED_FILE_RE =
  /^<attached_file\s+([^>]+)>\n([\s\S]*?)<\/attached_file>\s*$/;
const ATTR_PAIR_RE = /([a-z]+)="([^"]*)"/g;
const TRUNCATED_HEADER_LINE_RE = /^\[Showing first [^\]]+\]\n?/;

function parseAttrs(raw: string): Record<string, string> {
  const out: Record<string, string> = {};
  ATTR_PAIR_RE.lastIndex = 0;
  let m: RegExpExecArray | null;
  while ((m = ATTR_PAIR_RE.exec(raw)) !== null) {
    out[m[1]!] = unescapeAttr(m[2]!);
  }
  return out;
}

/**
 * Split trailing `<attached_file ...>...</attached_file>` blocks off a user
 * message for display-only card rendering (no-loss policy: only strips cleanly
 * matched trailing blocks, preserving prose verbatim).
 */
export function splitAttachedFiles(text: string): {
  text: string;
  files: ParsedAttachedFile[];
} {
  if (!text.includes("<attached_file ")) {
    return { text, files: [] };
  }

  let remaining = text;
  const reversed: ParsedAttachedFile[] = [];

  while (true) {
    const startIdx = remaining.lastIndexOf("<attached_file ");
    if (startIdx === -1) break;
    const candidate = remaining.slice(startIdx);
    const match = SINGLE_ATTACHED_FILE_RE.exec(candidate);
    if (!match) break;

    const attrs = parseAttrs(match[1]!);
    if (!attrs.name) break;

    const rawBody = unescapeAttachedBody(match[2]!.replace(/\n$/, ""));
    const kind = attrs.kind === "text" ? "text" : "binary";
    const truncated = attrs.truncated === "true";
    const sizeBytes = Number.parseInt(attrs.size ?? "0", 10);

    let previewText: string | undefined;
    if (kind === "text") {
      previewText = truncated
        ? rawBody.replace(TRUNCATED_HEADER_LINE_RE, "")
        : rawBody;
    }

    reversed.push({
      name: attrs.name,
      path: attrs.path || undefined,
      mimeType: attrs.mime || inferAttachmentMimeType(attrs.name),
      sizeBytes: Number.isFinite(sizeBytes) && sizeBytes >= 0 ? sizeBytes : 0,
      kind,
      truncated,
      previewText,
      rawBody,
    });

    remaining = remaining.slice(0, startIdx).replace(/\s+$/, "");
  }

  if (reversed.length === 0) {
    return { text, files: [] };
  }

  reversed.reverse();
  return { text: remaining, files: reversed };
}

/**
 * Extract the verbatim trailing `<attached_file ...>...</attached_file>` suffix
 * (or `null` when none is present) so Resend preserves it untouched.
 */
export function extractTrailingAttachedFilesBlock(
  text: string,
): string | null {
  const { text: prefix, files } = splitAttachedFiles(text);
  if (files.length === 0) return null;
  return text.slice(prefix.length).trimStart();
}
