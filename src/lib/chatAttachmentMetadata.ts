/**
 * Checks if the text content should be preferred over HTML when pasting from a spreadsheet.
 * Spreadsheet apps often put tab-separated values in text/plain and a complex HTML table in text/html.
 */
const SPREADSHEET_CLIPBOARD_HTML_PATTERN = /Excel\.Sheet/i;

export function shouldPreferSpreadsheetClipboardText(text: string, html: string): boolean {
  if (!text) return false;
  return text.includes("\t") || SPREADSHEET_CLIPBOARD_HTML_PATTERN.test(html);
}

/**
 * Maps common file extensions to MIME types.
 */
export function inferAttachmentMimeType(filename: string): string {
  const ext = filename.split(".").pop()?.toLowerCase();
  switch (ext) {
    case "png": return "image/png";
    case "jpg":
    case "jpeg": return "image/jpeg";
    case "gif": return "image/gif";
    case "webp": return "image/webp";
    case "svg": return "image/svg+xml";
    case "txt":
    case "log": return "text/plain";
    case "csv": return "text/csv";
    case "tsv": return "text/tab-separated-values";
    case "json":
    case "jsonc":
    case "jsonl": return "application/json";
    case "md":
    case "markdown":
    case "mdx": return "text/markdown";
    case "html":
    case "htm": return "text/html";
    case "css":
    case "scss":
    case "sass":
    case "less": return "text/css";
    case "xml": return "application/xml";
    case "yaml":
    case "yml": return "text/yaml";
    case "toml": return "application/toml";
    case "js":
    case "mjs":
    case "cjs":
    case "jsx": return "text/javascript";
    case "ts":
    case "mts":
    case "cts":
    case "tsx": return "text/typescript";
    case "rs": return "text/x-rust";
    case "py": return "text/x-python";
    case "go": return "text/x-go";
    case "sql": return "application/sql";
    case "sh":
    case "bash":
    case "zsh": return "text/x-shellscript";
    case "pdf": return "application/pdf";
    case "zip": return "application/zip";
    case "gz":
    case "tgz": return "application/gzip";
    case "tar": return "application/x-tar";
    case "mp3": return "audio/mpeg";
    case "wav": return "audio/wav";
    case "mp4": return "video/mp4";
    case "webm": return "video/webm";
    case "docx":
      return "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
    case "xlsx":
      return "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
    case "pptx":
      return "application/vnd.openxmlformats-officedocument.presentationml.presentation";
    default: return "application/octet-stream";
  }
}
