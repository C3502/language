//! JSON writer for the flat token stream.

use super::super::float_fmt;
use super::super::wtf8::{self, CodeUnit};
use super::{
    JsonError, TOKEN_ARRAY_END, TOKEN_ARRAY_START, TOKEN_FALSE, TOKEN_NULL, TOKEN_NUMBER,
    TOKEN_OBJECT_END, TOKEN_OBJECT_START, TOKEN_STRING, TOKEN_TRUE,
};

pub fn stringify(tokens: &[u8], indent: usize) -> Result<Vec<u8>, JsonError> {
    let mut writer = Writer {
        tokens,
        position: 0,
        indent: indent.min(10),
        output: Vec::new(),
    };
    writer.value(0)?;
    if writer.position != writer.tokens.len() {
        return Err(writer.error("unexpected trailing tokens"));
    }
    Ok(writer.output)
}

struct Writer<'a> {
    tokens: &'a [u8],
    position: usize,
    indent: usize,
    output: Vec<u8>,
}

impl<'a> Writer<'a> {
    fn error(&self, message: &'static str) -> JsonError {
        JsonError {
            message,
            position: self.position,
        }
    }

    fn byte(&mut self) -> Result<u8, JsonError> {
        let byte = *self
            .tokens
            .get(self.position)
            .ok_or_else(|| self.error("unexpected end of token stream"))?;
        self.position += 1;
        Ok(byte)
    }

    fn expect(&mut self, token: u8) -> Result<(), JsonError> {
        if self.byte()? == token {
            Ok(())
        } else {
            Err(self.error("unexpected token"))
        }
    }

    fn u32(&mut self) -> Result<u32, JsonError> {
        let slice = self
            .tokens
            .get(self.position..self.position + 4)
            .ok_or_else(|| self.error("truncated token"))?;
        self.position += 4;
        Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    fn f64(&mut self) -> Result<f64, JsonError> {
        let slice = self
            .tokens
            .get(self.position..self.position + 8)
            .ok_or_else(|| self.error("truncated token"))?;
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(slice);
        self.position += 8;
        Ok(f64::from_le_bytes(bytes))
    }

    fn string(&mut self) -> Result<&'a [u8], JsonError> {
        let length = self.u32()? as usize;
        let end = self
            .position
            .checked_add(length)
            .ok_or_else(|| self.error("truncated token"))?;
        let bytes = self
            .tokens
            .get(self.position..end)
            .ok_or_else(|| self.error("truncated token"))?;
        self.position = end;
        Ok(bytes)
    }

    fn newline_indent(&mut self, depth: usize) {
        self.output.push(b'\n');
        let spaces = self.indent.saturating_mul(depth);
        self.output.resize(self.output.len() + spaces, b' ');
    }

    fn write_hex_escape(output: &mut Vec<u8>, unit: u16) {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        output.extend_from_slice(b"\\u");
        for shift in [12, 8, 4, 0] {
            output.push(HEX[usize::from((unit >> shift) & 0xF)]);
        }
    }

    fn write_string(&mut self, bytes: &[u8]) {
        self.output.push(b'"');
        for unit in wtf8::decode(bytes) {
            match unit {
                CodeUnit::Scalar('"') => self.output.extend_from_slice(b"\\\""),
                CodeUnit::Scalar('\\') => self.output.extend_from_slice(b"\\\\"),
                CodeUnit::Scalar('\u{0008}') => self.output.extend_from_slice(b"\\b"),
                CodeUnit::Scalar('\u{000C}') => self.output.extend_from_slice(b"\\f"),
                CodeUnit::Scalar('\n') => self.output.extend_from_slice(b"\\n"),
                CodeUnit::Scalar('\r') => self.output.extend_from_slice(b"\\r"),
                CodeUnit::Scalar('\t') => self.output.extend_from_slice(b"\\t"),
                CodeUnit::Scalar(character) if (character as u32) < 0x20 => {
                    Self::write_hex_escape(&mut self.output, character as u16);
                }
                CodeUnit::Scalar(character) => {
                    let mut buffer = [0u8; 4];
                    self.output
                        .extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
                }
                CodeUnit::Surrogate(unit) => Self::write_hex_escape(&mut self.output, unit),
            }
        }
        self.output.push(b'"');
    }

    fn value(&mut self, depth: usize) -> Result<(), JsonError> {
        match self.byte()? {
            TOKEN_NULL => self.output.extend_from_slice(b"null"),
            TOKEN_FALSE => self.output.extend_from_slice(b"false"),
            TOKEN_TRUE => self.output.extend_from_slice(b"true"),
            TOKEN_NUMBER => {
                let number = self.f64()?;
                if !number.is_finite() {
                    return Err(self.error("non-finite number"));
                }
                self.output
                    .extend_from_slice(float_fmt::to_string(number).as_bytes());
            }
            TOKEN_STRING => {
                let text = self.string()?;
                self.write_string(text);
            }
            TOKEN_ARRAY_START => {
                let count = self.u32()?;
                if count == 0 {
                    self.expect(TOKEN_ARRAY_END)?;
                    self.output.extend_from_slice(b"[]");
                } else {
                    self.output.push(b'[');
                    for index in 0..count {
                        if index > 0 {
                            self.output.push(b',');
                        }
                        if self.indent > 0 {
                            self.newline_indent(depth + 1);
                        }
                        self.value(depth + 1)?;
                    }
                    self.expect(TOKEN_ARRAY_END)?;
                    if self.indent > 0 {
                        self.newline_indent(depth);
                    }
                    self.output.push(b']');
                }
            }
            TOKEN_OBJECT_START => {
                let count = self.u32()?;
                if count == 0 {
                    self.expect(TOKEN_OBJECT_END)?;
                    self.output.extend_from_slice(b"{}");
                } else {
                    self.output.push(b'{');
                    for index in 0..count {
                        if index > 0 {
                            self.output.push(b',');
                        }
                        if self.indent > 0 {
                            self.newline_indent(depth + 1);
                        }
                        if self.byte()? != TOKEN_STRING {
                            return Err(self.error("object key must be a string"));
                        }
                        let key = self.string()?;
                        self.write_string(key);
                        self.output.push(b':');
                        if self.indent > 0 {
                            self.output.push(b' ');
                        }
                        self.value(depth + 1)?;
                    }
                    self.expect(TOKEN_OBJECT_END)?;
                    if self.indent > 0 {
                        self.newline_indent(depth);
                    }
                    self.output.push(b'}');
                }
            }
            _ => return Err(self.error("unexpected token")),
        }
        Ok(())
    }
}
