//! Minimal loopback HTTP/1.1 transport for [`super::AcpMcpBridge`].
//!
//! Supports persistent keep-alive connections, `Content-Length`,
//! `Transfer-Encoding: chunked`, and `Expect: 100-continue` with zero
//! additional HTTP server dependencies.

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use super::{handle_mcp_message, RegisteredAcpSession, MCP_PATH};

const MAX_REQUEST_LINE_BYTES: usize = 8 * 1024;
const MAX_HEADER_LINE_BYTES: usize = 16 * 1024;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_HEADER_COUNT: usize = 128;
const MAX_CHUNK_LINE_BYTES: usize = 1024;
const MAX_CHUNK_TRAILERS_BYTES: usize = 8 * 1024;
const MAX_CHUNK_TRAILER_COUNT: usize = 64;
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const IDLE_READ_TIMEOUT: Duration = Duration::from_secs(60);

enum LineReadError {
    TooLong,
    InvalidUtf8,
    UnexpectedEof,
    Io,
    Timeout,
}

/// Read one `\n`-terminated UTF-8 line without buffering more than `max_bytes`
/// bytes (including the trailing `\n`). Returns `Ok(None)` on clean EOF before
/// any byte is read, and returns `Err(LineReadError::TooLong)` the instant the
/// incoming bytes exceed `max_bytes` without waiting for a newline.
async fn read_line_bounded<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, LineReadError> {
    if max_bytes == 0 {
        return Err(LineReadError::TooLong);
    }
    let mut buf = Vec::new();
    let deadline = tokio::time::Instant::now() + IDLE_READ_TIMEOUT;
    loop {
        let remaining_time = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining_time.is_zero() {
            return Err(LineReadError::Timeout);
        }
        let chunk = match tokio::time::timeout(remaining_time, reader.fill_buf()).await {
            Ok(Ok(c)) => c,
            Ok(Err(_)) => return Err(LineReadError::Io),
            Err(_) => return Err(LineReadError::Timeout),
        };
        if chunk.is_empty() {
            return if buf.is_empty() {
                Ok(None)
            } else {
                Err(LineReadError::UnexpectedEof)
            };
        }

        if let Some(nl_pos) = chunk.iter().position(|&b| b == b'\n') {
            let take = nl_pos + 1;
            if buf.len().saturating_add(take) > max_bytes {
                return Err(LineReadError::TooLong);
            }
            buf.extend_from_slice(&chunk[..take]);
            reader.consume(take);
            return String::from_utf8(buf)
                .map(Some)
                .map_err(|_| LineReadError::InvalidUtf8);
        }

        // No `\n` in this chunk: even a single trailing `\n` would push the
        // line past `max_bytes` if we already reached `max_bytes` bytes.
        if buf.len().saturating_add(chunk.len()) >= max_bytes {
            return Err(LineReadError::TooLong);
        }
        buf.extend_from_slice(chunk);
        let consumed = chunk.len();
        reader.consume(consumed);
    }
}

struct HttpRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
    close_after: bool,
}

enum ReadRequestOutcome {
    Request(HttpRequest),
    Eof,
    BadRequest(&'static str),
    PayloadTooLarge,
}

enum BodyReadError {
    Malformed,
    TooLarge,
}

pub(super) async fn handle_connection(
    stream: TcpStream,
    sessions: Arc<StdMutex<HashMap<String, RegisteredAcpSession>>>,
) {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);

    loop {
        let req = match read_http_request(&mut reader, &mut write_half).await {
            ReadRequestOutcome::Request(r) => r,
            ReadRequestOutcome::Eof => break,
            ReadRequestOutcome::BadRequest(msg) => {
                let _ = write_http_response(
                    &mut write_half,
                    "400 Bad Request",
                    &[("Content-Type", "text/plain")],
                    msg.as_bytes(),
                    true,
                )
                .await;
                break;
            }
            ReadRequestOutcome::PayloadTooLarge => {
                let _ = write_http_response(
                    &mut write_half,
                    "413 Payload Too Large",
                    &[],
                    b"payload too large",
                    true,
                )
                .await;
                break;
            }
        };

        let close = req.close_after;
        let write_ok = dispatch_http_request(&req, &sessions, &mut write_half, close).await;
        if close || write_ok.is_err() {
            break;
        }
    }
}

async fn read_http_request<R, W>(reader: &mut R, writer: &mut W) -> ReadRequestOutcome
where
    R: AsyncBufReadExt + AsyncReadExt + Unpin,
    W: AsyncWriteExt + Unpin,
{
    let request_line = match read_line_bounded(reader, MAX_REQUEST_LINE_BYTES).await {
        Ok(Some(line)) => line,
        Ok(None)
        | Err(LineReadError::UnexpectedEof | LineReadError::Io | LineReadError::Timeout) => {
            return ReadRequestOutcome::Eof;
        }
        Err(LineReadError::TooLong) => {
            return ReadRequestOutcome::BadRequest("request line too large");
        }
        Err(LineReadError::InvalidUtf8) => {
            return ReadRequestOutcome::BadRequest("malformed request line");
        }
    };

    let trimmed = request_line.trim_end_matches(['\r', '\n']);
    let mut parts = trimmed.split_whitespace();
    let (Some(method), Some(raw_target), Some(version)) =
        (parts.next(), parts.next(), parts.next())
    else {
        return ReadRequestOutcome::BadRequest("malformed request line");
    };
    let path = raw_target
        .split_once('?')
        .map_or(raw_target, |(p, _)| p)
        .to_string();

    let mut headers = HashMap::new();
    let mut header_count = 0usize;
    let mut total_header_bytes = request_line.len();
    loop {
        let Some(remaining) = MAX_HEADER_BYTES
            .checked_sub(total_header_bytes)
            .filter(|&r| r > 0)
        else {
            return ReadRequestOutcome::BadRequest("headers too large");
        };
        let line_cap = remaining.min(MAX_HEADER_LINE_BYTES);
        let line = match read_line_bounded(reader, line_cap).await {
            Ok(Some(line)) => line,
            Ok(None)
            | Err(LineReadError::UnexpectedEof | LineReadError::Io | LineReadError::Timeout) => {
                return ReadRequestOutcome::Eof;
            }
            Err(LineReadError::TooLong) => {
                return ReadRequestOutcome::BadRequest("headers too large");
            }
            Err(LineReadError::InvalidUtf8) => {
                return ReadRequestOutcome::BadRequest("malformed header");
            }
        };
        total_header_bytes += line.len();
        let stripped = line.trim_end_matches(['\r', '\n']);
        if stripped.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_HEADER_COUNT {
            return ReadRequestOutcome::BadRequest("too many headers");
        }
        let Some((name, value)) = stripped.split_once(':') else {
            return ReadRequestOutcome::BadRequest("malformed header");
        };
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
    }

    if headers
        .get("expect")
        .is_some_and(|v| v.to_ascii_lowercase().contains("100-continue"))
        && (writer
            .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
            .await
            .is_err()
            || writer.flush().await.is_err())
    {
        return ReadRequestOutcome::Eof;
    }

    let is_chunked = headers
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));

    let body = if is_chunked {
        match read_chunked_body(reader).await {
            Ok(b) => b,
            Err(BodyReadError::TooLarge) => return ReadRequestOutcome::PayloadTooLarge,
            Err(BodyReadError::Malformed) => {
                return ReadRequestOutcome::BadRequest("malformed chunked body");
            }
        }
    } else if let Some(cl) = headers.get("content-length") {
        let Ok(len) = cl.parse::<usize>() else {
            return ReadRequestOutcome::BadRequest("invalid content-length");
        };
        if len > MAX_BODY_BYTES {
            return ReadRequestOutcome::PayloadTooLarge;
        }
        let mut buf = vec![0u8; len];
        if tokio::time::timeout(IDLE_READ_TIMEOUT, reader.read_exact(&mut buf))
            .await
            .ok()
            .and_then(Result::ok)
            .is_none()
        {
            return ReadRequestOutcome::Eof;
        }
        buf
    } else {
        Vec::new()
    };

    let conn_hdr = headers
        .get("connection")
        .map(|v| v.to_ascii_lowercase())
        .unwrap_or_default();
    let close_after = if version == "HTTP/1.0" {
        !conn_hdr.contains("keep-alive")
    } else {
        conn_hdr.contains("close")
    };

    ReadRequestOutcome::Request(HttpRequest {
        method: method.to_string(),
        path,
        headers,
        body,
        close_after,
    })
}

async fn read_chunked_body<R: AsyncBufReadExt + AsyncReadExt + Unpin>(
    reader: &mut R,
) -> Result<Vec<u8>, BodyReadError> {
    let mut out = Vec::new();
    loop {
        let Some(size_line) = read_line_bounded(reader, MAX_CHUNK_LINE_BYTES)
            .await
            .map_err(|_| BodyReadError::Malformed)?
        else {
            return Err(BodyReadError::Malformed);
        };
        let hex = size_line
            .trim()
            .split_once(';')
            .map_or(size_line.trim(), |(h, _)| h.trim());
        let chunk_len = usize::from_str_radix(hex, 16).map_err(|_| BodyReadError::Malformed)?;
        if chunk_len == 0 {
            let mut trailer_count = 0usize;
            let mut trailer_bytes = 0usize;
            loop {
                let Some(remaining) = MAX_CHUNK_TRAILERS_BYTES
                    .checked_sub(trailer_bytes)
                    .filter(|&r| r > 0)
                else {
                    return Err(BodyReadError::Malformed);
                };
                let Some(trailer) = read_line_bounded(reader, remaining.min(MAX_CHUNK_LINE_BYTES))
                    .await
                    .map_err(|_| BodyReadError::Malformed)?
                else {
                    return Err(BodyReadError::Malformed);
                };
                trailer_bytes += trailer.len();
                if trailer.trim_end_matches(['\r', '\n']).is_empty() {
                    break;
                }
                trailer_count += 1;
                if trailer_count > MAX_CHUNK_TRAILER_COUNT {
                    return Err(BodyReadError::Malformed);
                }
            }
            return Ok(out);
        }
        if out.len().saturating_add(chunk_len) > MAX_BODY_BYTES {
            return Err(BodyReadError::TooLarge);
        }
        let start = out.len();
        out.resize(start + chunk_len, 0);
        tokio::time::timeout(IDLE_READ_TIMEOUT, reader.read_exact(&mut out[start..]))
            .await
            .map_err(|_| BodyReadError::Malformed)?
            .map_err(|_| BodyReadError::Malformed)?;
        let mut crlf = [0u8; 2];
        tokio::time::timeout(IDLE_READ_TIMEOUT, reader.read_exact(&mut crlf))
            .await
            .map_err(|_| BodyReadError::Malformed)?
            .map_err(|_| BodyReadError::Malformed)?;
        if &crlf != b"\r\n" {
            return Err(BodyReadError::Malformed);
        }
    }
}

async fn write_http_response<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    status: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
    close: bool,
) -> std::io::Result<()> {
    let mut frame = Vec::with_capacity(128 + body.len());
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: {}\r\n",
        body.len(),
        if close { "close" } else { "keep-alive" }
    );
    frame.extend_from_slice(head.as_bytes());
    for (k, v) in extra_headers {
        frame.extend_from_slice(k.as_bytes());
        frame.extend_from_slice(b": ");
        frame.extend_from_slice(v.as_bytes());
        frame.extend_from_slice(b"\r\n");
    }
    frame.extend_from_slice(b"\r\n");
    frame.extend_from_slice(body);
    writer.write_all(&frame).await?;
    writer.flush().await
}

fn authenticate(
    headers: &HashMap<String, String>,
    sessions: &Arc<StdMutex<HashMap<String, RegisteredAcpSession>>>,
) -> Option<RegisteredAcpSession> {
    let auth = headers.get("authorization")?;
    let token = auth.strip_prefix("Bearer ")?.trim();
    sessions
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(token)
        .cloned()
}

async fn dispatch_http_request<W: AsyncWriteExt + Unpin>(
    req: &HttpRequest,
    sessions: &Arc<StdMutex<HashMap<String, RegisteredAcpSession>>>,
    writer: &mut W,
    close: bool,
) -> std::io::Result<()> {
    if req.path != MCP_PATH {
        return write_http_response(writer, "404 Not Found", &[], b"not found", close).await;
    }

    match req.method.as_str() {
        "GET" => {
            write_http_response(
                writer,
                "405 Method Not Allowed",
                &[("Allow", "POST, DELETE")],
                b"",
                close,
            )
            .await
        }
        "DELETE" => {
            if authenticate(&req.headers, sessions).is_none() {
                return write_http_response(
                    writer,
                    "401 Unauthorized",
                    &[],
                    b"unauthorized",
                    close,
                )
                .await;
            }
            write_http_response(writer, "200 OK", &[], b"", close).await
        }
        "POST" => {
            let Some(session) = authenticate(&req.headers, sessions) else {
                return write_http_response(
                    writer,
                    "401 Unauthorized",
                    &[],
                    b"unauthorized",
                    close,
                )
                .await;
            };

            let Ok(payload) = serde_json::from_slice::<Value>(&req.body) else {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": "Parse error" }
                });
                let bytes = serde_json::to_vec(&err).unwrap_or_default();
                return write_http_response(
                    writer,
                    "400 Bad Request",
                    &[("Content-Type", "application/json")],
                    &bytes,
                    close,
                )
                .await;
            };

            match handle_mcp_message(&session, payload).await {
                None => write_http_response(writer, "202 Accepted", &[], b"", close).await,
                Some(resp) => {
                    let bytes = serde_json::to_vec(&resp).unwrap_or_default();
                    write_http_response(
                        writer,
                        "200 OK",
                        &[
                            ("Content-Type", "application/json"),
                            ("Mcp-Session-Id", session.session_id.as_str()),
                        ],
                        &bytes,
                        close,
                    )
                    .await
                }
            }
        }
        _ => {
            write_http_response(
                writer,
                "405 Method Not Allowed",
                &[("Allow", "POST, DELETE")],
                b"",
                close,
            )
            .await
        }
    }
}
