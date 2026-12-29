//! Smart inspection for arbitrary files attached via the composer's `+` picker.
//!
//! Unlike `image.rs` (which reads up to 10 MiB of vision-image bytes), this
//! module handles ANY file type safely without OOMing the webview:
//! - reads metadata first (exact `size_bytes` without loading the file);
//! - refuses non-regular files (FIFOs, directories, devices) without blocking
//!   via `O_NONBLOCK` on Unix;
//! - reads at most `INLINE_TEXT_MAX_BYTES + 1` bytes (32 KiB + 1);
//! - classifies the file as `image`, `text`, or `binary` based on extension +
//!   UTF-8 / NUL-byte sniffing;
//! - returns full text for small UTF-8 files (`<= 32 KiB`), a bounded 4 KiB
//!   head preview (`truncated = true`) for large UTF-8 text files, and
//!   metadata-only (`text_content = None`) for binary files.

use crate::agent::FilesError;
use crate::commands::files::is_supported_image_path;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;

/// Maximum UTF-8 text file size inlined in full into an `<attached_file>` block.
pub const INLINE_TEXT_MAX_BYTES: usize = 32 * 1024;

/// Maximum UTF-8 head preview size included when a text file exceeds
/// `INLINE_TEXT_MAX_BYTES`, giving the agent structure/headers while pointing
/// it to the full path on disk for `read` / `grep`.
pub const PREVIEW_TEXT_MAX_BYTES: usize = 4 * 1024;

/// Known binary file extensions that should never be sniffed as text even if
/// their leading bytes happen to be ASCII (e.g. `%PDF-1.7`).
const KNOWN_BINARY_EXTENSIONS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "zip", "tar", "gz",
    "tgz", "bz2", "xz", "7z", "rar", "zst", "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico",
    "tiff", "tif", "avif", "heic", "heif", "mp3", "wav", "ogg", "flac", "aac", "m4a", "mp4",
    "webm", "mov", "avi", "mkv", "wasm", "exe", "dll", "so", "dylib", "bin", "dmg", "iso", "img",
    "deb", "rpm", "msi", "pkg", "apk", "db", "sqlite", "sqlite3", "parquet", "arrow", "ttf", "otf",
    "woff", "woff2", "eot", "pyc", "pyo", "class", "jar", "o", "a", "lib", "obj",
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AttachedFileKind {
    Image,
    Text,
    Binary,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AttachedFileInfo {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub mime_type: String,
    pub kind: AttachedFileKind,
    pub text_content: Option<String>,
    pub truncated: bool,
}

pub fn infer_mime_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("pdf") => "application/pdf",
        Some("json" | "jsonc" | "jsonl") => "application/json",
        Some("md" | "markdown" | "mdx") => "text/markdown",
        Some("txt" | "log") => "text/plain",
        Some("csv") => "text/csv",
        Some("tsv") => "text/tab-separated-values",
        Some("html" | "htm") => "text/html",
        Some("css" | "scss" | "sass" | "less") => "text/css",
        Some("xml") => "application/xml",
        Some("yaml" | "yml") => "text/yaml",
        Some("toml") => "application/toml",
        Some("js" | "mjs" | "cjs" | "jsx") => "text/javascript",
        Some("ts" | "mts" | "cts" | "tsx") => "text/typescript",
        Some("rs") => "text/x-rust",
        Some("py") => "text/x-python",
        Some("go") => "text/x-go",
        Some("sql") => "application/sql",
        Some("sh" | "bash" | "zsh") => "text/x-shellscript",
        Some("zip") => "application/zip",
        Some("gz" | "tgz") => "application/gzip",
        Some("tar") => "application/x-tar",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

fn is_known_binary_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| KNOWN_BINARY_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Decode a byte slice as UTF-8, allowing a partial multibyte sequence only at
/// the very end when `allow_trailing_incomplete` is true (because we stopped
/// reading at an arbitrary byte cap).
fn decode_utf8_prefix(bytes: &[u8], allow_trailing_incomplete: bool) -> Option<&str> {
    if bytes.contains(&0) {
        return None;
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => Some(s),
        Err(err) if allow_trailing_incomplete && err.error_len().is_none() => {
            std::str::from_utf8(&bytes[..err.valid_up_to()]).ok()
        }
        Err(_) => None,
    }
}

/// Truncate a UTF-8 string cleanly at a char boundary not exceeding `max_bytes`,
/// preferring to break at the last newline when one exists in the second half.
fn truncate_utf8_preview(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let slice = &text[..end];
    if let Some(nl) = slice.rfind('\n') {
        if nl >= end / 2 {
            return slice[..nl].to_string();
        }
    }
    slice.to_string()
}

/// Inspect a local file safely and classify it for smart prompt attachment.
///
/// Returns `Ok(None)` for non-regular files (directories, FIFOs, devices).
pub fn inspect_file(path: &Path) -> Result<Option<AttachedFileInfo>, FilesError> {
    let md = std::fs::metadata(path).map_err(|e| FilesError::Io(e.to_string()))?;
    if !md.is_file() {
        return Ok(None);
    }

    let path_str = path.to_string_lossy().into_owned();
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&path_str)
        .to_string();
    let mime_type = infer_mime_type(path).to_string();

    if is_supported_image_path(&path_str) {
        return Ok(Some(AttachedFileInfo {
            path: path_str,
            name,
            size_bytes: md.len(),
            mime_type,
            kind: AttachedFileKind::Image,
            text_content: None,
            truncated: false,
        }));
    }

    if is_known_binary_extension(path) {
        return Ok(Some(AttachedFileInfo {
            path: path_str,
            name,
            size_bytes: md.len(),
            mime_type,
            kind: AttachedFileKind::Binary,
            text_content: None,
            truncated: false,
        }));
    }

    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            .map_err(|e| FilesError::Io(e.to_string()))?
    };
    #[cfg(not(unix))]
    let file = std::fs::File::open(path).map_err(|e| FilesError::Io(e.to_string()))?;

    let file_md = file.metadata().map_err(|e| FilesError::Io(e.to_string()))?;
    if !file_md.is_file() {
        return Ok(None);
    }
    let size_bytes = file_md.len();

    let cap = INLINE_TEXT_MAX_BYTES + 1;
    let mut buf = Vec::with_capacity(cap.min(size_bytes as usize));
    file.take(cap as u64)
        .read_to_end(&mut buf)
        .map_err(|e| FilesError::Io(e.to_string()))?;

    let exceeded = buf.len() > INLINE_TEXT_MAX_BYTES;
    let sniff_slice = if exceeded {
        &buf[..INLINE_TEXT_MAX_BYTES]
    } else {
        &buf[..]
    };

    let Some(decoded) = decode_utf8_prefix(sniff_slice, exceeded) else {
        return Ok(Some(AttachedFileInfo {
            path: path_str,
            name,
            size_bytes,
            mime_type,
            kind: AttachedFileKind::Binary,
            text_content: None,
            truncated: false,
        }));
    };

    let final_mime = if mime_type == "application/octet-stream" {
        "text/plain".to_string()
    } else {
        mime_type
    };

    if exceeded {
        Ok(Some(AttachedFileInfo {
            path: path_str,
            name,
            size_bytes,
            mime_type: final_mime,
            kind: AttachedFileKind::Text,
            text_content: Some(truncate_utf8_preview(decoded, PREVIEW_TEXT_MAX_BYTES)),
            truncated: true,
        }))
    } else {
        Ok(Some(AttachedFileInfo {
            path: path_str,
            name,
            size_bytes,
            mime_type: final_mime,
            kind: AttachedFileKind::Text,
            text_content: Some(decoded.to_string()),
            truncated: false,
        }))
    }
}
