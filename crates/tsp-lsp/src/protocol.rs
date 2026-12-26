//! Content-Length framed JSON-RPC 2.0 transport.
//!
//! The reader and writer are generic over `BufRead` and `Write` so the server
//! can run over stdio or an in-memory pipe in tests.

use std::io::{self, BufRead, Read, Write};

use serde_json::Value;

pub enum Frame {
    Message(Value),
    ParseError(String),
}

/// Reads one `Content-Length` framed JSON message.
///
/// Returns `Ok(None)` when the stream reaches a clean end of file before a
/// header block starts.
pub fn read_message<R: BufRead>(reader: &mut R) -> io::Result<Option<Value>> {
    match read_frame(reader)? {
        None => Ok(None),
        Some(Frame::Message(message)) => Ok(Some(message)),
        Some(Frame::ParseError(error)) => Err(io::Error::new(io::ErrorKind::InvalidData, error)),
    }
}

/// Reads one frame while keeping a complete body with invalid JSON recoverable.
pub fn read_frame<R: BufRead>(reader: &mut R) -> io::Result<Option<Frame>> {
    const MAX_CONTENT_LENGTH: usize = 64 * 1024 * 1024;
    const MAX_HEADERS: usize = 64;
    const MAX_HEADER_LINE: usize = 8 * 1024;

    let mut content_length: Option<usize> = None;
    let mut saw_header = false;
    let mut header_count = 0usize;
    loop {
        let mut raw = Vec::new();
        reader
            .by_ref()
            .take(MAX_HEADER_LINE as u64 + 1)
            .read_until(b'\n', &mut raw)?;
        if raw.is_empty() {
            if saw_header {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "unexpected end of input inside LSP headers",
                ));
            }
            return Ok(None);
        }
        if raw.len() > MAX_HEADER_LINE || !raw.ends_with(b"\n") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "LSP header line exceeds 8 KiB",
            ));
        }
        let line = std::str::from_utf8(&raw)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_HEADERS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "too many LSP headers",
            ));
        }
        saw_header = true;
        let Some((name, value)) = trimmed.split_once(':') else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "malformed LSP header",
            ));
        };
        if name.eq_ignore_ascii_case("Content-Length") {
            let length = value.trim().parse::<usize>().map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "invalid Content-Length")
            })?;
            if length > MAX_CONTENT_LENGTH {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Content-Length exceeds 64 MiB",
                ));
            }
            if content_length.is_some_and(|existing| existing != length) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "conflicting Content-Length headers",
                ));
            }
            content_length = Some(length);
        }
    }

    let length = content_length.ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length header")
    })?;
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;
    match serde_json::from_slice(&body) {
        Ok(message) => Ok(Some(Frame::Message(message))),
        Err(error) => Ok(Some(Frame::ParseError(error.to_string()))),
    }
}

/// Writes one JSON message with a `Content-Length` header.
pub fn write_message<W: Write>(writer: &mut W, message: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(message)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, ErrorKind};

    use super::read_message;

    #[test]
    fn rejects_content_length_above_64_mib_before_allocation() {
        let mut input = Cursor::new(b"Content-Length: 67108865\r\n\r\n".to_vec());
        assert_eq!(
            read_message(&mut input).expect_err("oversized body").kind(),
            ErrorKind::InvalidData
        );
    }

    #[test]
    fn rejects_more_than_64_headers() {
        let mut input = Vec::new();
        for index in 0..65 {
            input.extend_from_slice(format!("X-{index}: value\r\n").as_bytes());
        }
        input.extend_from_slice(b"\r\n");
        assert_eq!(
            read_message(&mut Cursor::new(input))
                .expect_err("excessive headers")
                .kind(),
            ErrorKind::InvalidData
        );
    }

    #[test]
    fn rejects_header_lines_above_8_kib() {
        let input = vec![b'x'; 8 * 1024 + 1];
        assert_eq!(
            read_message(&mut Cursor::new(input))
                .expect_err("oversized header line")
                .kind(),
            ErrorKind::InvalidData
        );
    }
}
