use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

const MAX_MESSAGE_SIZE: usize = 16 * 1024 * 1024;

pub fn read_message<R: BufRead>(reader: &mut R) -> io::Result<Option<Value>> {
    let mut content_length = None;
    let mut read_any_header = false;
    let mut invalid_content_length = None;

    loop {
        let mut line = String::new();
        let bytes = reader.read_line(&mut line)?;
        if bytes == 0 {
            if read_any_header {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "unexpected end of input in LSP headers",
                ));
            }
            return Ok(None);
        }

        let header = line.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            break;
        }
        read_any_header = true;

        let Some((name, value)) = header.split_once(':') else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid LSP header: {header}"),
            ));
        };
        if name.eq_ignore_ascii_case("Content-Length") {
            match value.trim().parse::<usize>() {
                Ok(length) => content_length = Some(length),
                Err(error) => {
                    invalid_content_length
                        .get_or_insert_with(|| format!("invalid Content-Length: {error}"));
                }
            }
        }
    }

    if let Some(message) = invalid_content_length {
        return Err(io::Error::new(io::ErrorKind::InvalidData, message));
    }

    let length = content_length.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "LSP message is missing Content-Length",
        )
    })?;
    if length > MAX_MESSAGE_SIZE {
        // Drain the oversized body so the next frame can be parsed.
        let mut drained = vec![0u8; length.min(1 << 20)];
        let mut remaining = length;
        while remaining > 0 {
            let take = remaining.min(drained.len());
            if reader.read_exact(&mut drained[..take]).is_err() {
                break;
            }
            remaining -= take;
        }
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "LSP message exceeds the maximum supported size",
        ));
    }

    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;
    let value = serde_json::from_slice(&body).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid JSON-RPC payload: {error}"),
        )
    })?;
    Ok(Some(value))
}

pub fn write_message<W: Write>(writer: &mut W, message: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(message)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

pub fn response(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

pub fn error_response(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into()
        }
    })
}

pub fn notification(method: &str, params: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params
    })
}

#[cfg(test)]
mod tests {
    use super::{read_message, write_message};
    use serde_json::json;
    use std::io::Cursor;

    #[test]
    fn reads_and_writes_lsp_frames() {
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize"});
        let mut encoded = Vec::new();
        write_message(&mut encoded, &message).unwrap();
        let mut cursor = Cursor::new(encoded);
        assert_eq!(read_message(&mut cursor).unwrap(), Some(message));
        assert_eq!(read_message(&mut cursor).unwrap(), None);
    }

    #[test]
    fn recovers_after_missing_or_invalid_content_length() {
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize"});
        let mut valid_frame = Vec::new();
        write_message(&mut valid_frame, &message).unwrap();

        for malformed_headers in [
            b"Content-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n".as_slice(),
            b"Content-Length: invalid\r\nContent-Type: application/json\r\n\r\n".as_slice(),
        ] {
            let mut input = malformed_headers.to_vec();
            input.extend_from_slice(&valid_frame);
            let mut cursor = Cursor::new(input);

            assert_eq!(
                read_message(&mut cursor).unwrap_err().kind(),
                std::io::ErrorKind::InvalidData
            );
            assert_eq!(read_message(&mut cursor).unwrap(), Some(message.clone()));
            assert_eq!(read_message(&mut cursor).unwrap(), None);
        }
    }

    #[test]
    fn consumes_the_rest_of_an_invalid_content_length_header() {
        let message = json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"});
        let mut valid_frame = Vec::new();
        write_message(&mut valid_frame, &message).unwrap();
        let mut input = b"Content-Length: invalid\r\nX-Unknown: value\r\n\r\n".to_vec();
        input.extend_from_slice(&valid_frame);

        let mut cursor = Cursor::new(input);
        assert_eq!(
            read_message(&mut cursor).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
        assert_eq!(read_message(&mut cursor).unwrap(), Some(message));
    }
}
