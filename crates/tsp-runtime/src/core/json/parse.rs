//! Strict RFC 8259 parser producing the flat token stream.

use super::super::wtf8;
use super::{
    JsonError, TOKEN_ARRAY_END, TOKEN_ARRAY_START, TOKEN_FALSE, TOKEN_NULL, TOKEN_NUMBER,
    TOKEN_OBJECT_END, TOKEN_OBJECT_START, TOKEN_STRING, TOKEN_TRUE,
};

const MAX_DEPTH: usize = 1024;

fn push_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn push_string(output: &mut Vec<u8>, bytes: &[u8]) {
    output.push(TOKEN_STRING);
    push_u32(output, bytes.len() as u32);
    output.extend_from_slice(bytes);
}

/// Parses one complete JSON document into the flat token stream.
pub fn parse(input: &[u8]) -> Result<Vec<u8>, JsonError> {
    let mut parser = Parser {
        data: input,
        position: 0,
        depth: 0,
    };
    let mut tokens = Vec::new();
    parser.skip_whitespace();
    if parser.position >= parser.data.len() {
        return Err(parser.error("unexpected end of input"));
    }
    parser.value(&mut tokens)?;
    parser.skip_whitespace();
    if parser.position != parser.data.len() {
        return Err(parser.error("unexpected trailing characters"));
    }
    Ok(tokens)
}

struct Parser<'a> {
    data: &'a [u8],
    position: usize,
    depth: usize,
}

impl Parser<'_> {
    fn error(&self, message: &'static str) -> JsonError {
        JsonError {
            message,
            position: self.position,
        }
    }

    fn skip_whitespace(&mut self) {
        while let Some(&byte) = self.data.get(self.position) {
            if byte == b' ' || byte == b'\t' || byte == b'\n' || byte == b'\r' {
                self.position += 1;
            } else {
                break;
            }
        }
    }

    fn consume_literal(&mut self, literal: &[u8]) -> Result<(), JsonError> {
        if self.data.get(self.position..self.position + literal.len()) == Some(literal) {
            self.position += literal.len();
            Ok(())
        } else {
            Err(self.error("invalid literal"))
        }
    }

    fn value(&mut self, output: &mut Vec<u8>) -> Result<(), JsonError> {
        self.skip_whitespace();
        let Some(&ch) = self.data.get(self.position) else {
            return Err(self.error("unexpected end of input"));
        };
        match ch {
            b'n' => {
                self.consume_literal(b"null")?;
                output.push(TOKEN_NULL);
            }
            b't' => {
                self.consume_literal(b"true")?;
                output.push(TOKEN_TRUE);
            }
            b'f' => {
                self.consume_literal(b"false")?;
                output.push(TOKEN_FALSE);
            }
            b'"' => {
                let text = self.string()?;
                push_string(output, &text);
            }
            b'[' => self.array(output)?,
            b'{' => self.object(output)?,
            _ => {
                let number = self.number()?;
                output.push(TOKEN_NUMBER);
                output.extend_from_slice(&number.to_le_bytes());
            }
        }
        Ok(())
    }

    fn array(&mut self, output: &mut Vec<u8>) -> Result<(), JsonError> {
        self.position += 1;
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.error("maximum nesting depth exceeded"));
        }
        let slot = output.len();
        output.push(TOKEN_ARRAY_START);
        push_u32(output, 0);
        self.skip_whitespace();
        if self.data.get(self.position) == Some(&b']') {
            self.position += 1;
            self.depth -= 1;
            output.push(TOKEN_ARRAY_END);
            return Ok(());
        }
        let mut count: u32 = 0;
        loop {
            self.value(output)?;
            count = count
                .checked_add(1)
                .ok_or_else(|| self.error("too many array elements"))?;
            self.skip_whitespace();
            match self.data.get(self.position) {
                None => return Err(self.error("unterminated array")),
                Some(&b',') => self.position += 1,
                Some(&b']') => {
                    self.position += 1;
                    self.depth -= 1;
                    break;
                }
                Some(_) => return Err(self.error("expected ',' or ']' in array")),
            }
        }
        output[slot + 1..slot + 5].copy_from_slice(&count.to_le_bytes());
        output.push(TOKEN_ARRAY_END);
        Ok(())
    }

    fn object(&mut self, output: &mut Vec<u8>) -> Result<(), JsonError> {
        self.position += 1;
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.error("maximum nesting depth exceeded"));
        }
        let slot = output.len();
        output.push(TOKEN_OBJECT_START);
        push_u32(output, 0);
        self.skip_whitespace();
        if self.data.get(self.position) == Some(&b'}') {
            self.position += 1;
            self.depth -= 1;
            output.push(TOKEN_OBJECT_END);
            return Ok(());
        }
        let mut count: u32 = 0;
        loop {
            self.skip_whitespace();
            if self.data.get(self.position) != Some(&b'"') {
                return Err(self.error("expected string property name"));
            }
            let key = self.string()?;
            push_string(output, &key);
            self.skip_whitespace();
            if self.data.get(self.position) != Some(&b':') {
                return Err(self.error("expected ':' after property name"));
            }
            self.position += 1;
            self.value(output)?;
            count = count
                .checked_add(1)
                .ok_or_else(|| self.error("too many object entries"))?;
            self.skip_whitespace();
            match self.data.get(self.position) {
                None => return Err(self.error("unterminated object")),
                Some(&b',') => self.position += 1,
                Some(&b'}') => {
                    self.position += 1;
                    self.depth -= 1;
                    break;
                }
                Some(_) => return Err(self.error("expected ',' or '}' in object")),
            }
        }
        output[slot + 1..slot + 5].copy_from_slice(&count.to_le_bytes());
        output.push(TOKEN_OBJECT_END);
        Ok(())
    }

    fn hex_unit(&mut self) -> Result<u16, JsonError> {
        let digits = self
            .data
            .get(self.position..self.position + 4)
            .ok_or_else(|| self.error("incomplete unicode escape"))?;
        let mut value: u32 = 0;
        for &byte in digits {
            let digit = match byte {
                b'0'..=b'9' => u32::from(byte - b'0'),
                b'a'..=b'f' => u32::from(byte - b'a' + 10),
                b'A'..=b'F' => u32::from(byte - b'A' + 10),
                _ => return Err(self.error("invalid unicode escape")),
            };
            value = (value << 4) | digit;
        }
        self.position += 4;
        Ok(value as u16)
    }

    fn string(&mut self) -> Result<Vec<u8>, JsonError> {
        self.position += 1;
        let mut units: Vec<u16> = Vec::new();
        loop {
            let start = self.position;
            while let Some(&byte) = self.data.get(self.position) {
                if byte == b'"' || byte == b'\\' || byte < 0x20 {
                    break;
                }
                self.position += 1;
            }
            if self.position > start {
                let chunk = &self.data[start..self.position];
                units.extend(wtf8::to_utf16(&wtf8::decode(chunk)));
            }
            let Some(&byte) = self.data.get(self.position) else {
                return Err(self.error("unterminated string"));
            };
            if byte == b'"' {
                self.position += 1;
                break;
            }
            if byte < 0x20 {
                return Err(self.error("unescaped control character in string"));
            }
            self.position += 1;
            let Some(&escape) = self.data.get(self.position) else {
                return Err(self.error("unterminated escape sequence"));
            };
            self.position += 1;
            match escape {
                b'"' => units.push(0x22),
                b'\\' => units.push(0x5C),
                b'/' => units.push(0x2F),
                b'b' => units.push(0x08),
                b'f' => units.push(0x0C),
                b'n' => units.push(0x0A),
                b'r' => units.push(0x0D),
                b't' => units.push(0x09),
                b'u' => {
                    let unit = self.hex_unit()?;
                    units.push(unit);
                }
                _ => return Err(self.error("invalid escape sequence")),
            }
        }
        Ok(wtf8::encode(&wtf8::from_utf16(&units)))
    }

    fn number(&mut self) -> Result<f64, JsonError> {
        let data = self.data;
        let start = self.position;
        let mut position = start;
        if data.get(position) == Some(&b'-') {
            position += 1;
        }
        match data.get(position) {
            Some(b'0') => position += 1,
            Some(b'1'..=b'9') => {
                position += 1;
                while data.get(position).is_some_and(u8::is_ascii_digit) {
                    position += 1;
                }
            }
            _ => return Err(self.error("invalid number")),
        }
        if data.get(position) == Some(&b'.') {
            position += 1;
            if !data.get(position).is_some_and(u8::is_ascii_digit) {
                return Err(self.error("invalid number fraction"));
            }
            while data.get(position).is_some_and(u8::is_ascii_digit) {
                position += 1;
            }
        }
        if matches!(data.get(position), Some(b'e' | b'E')) {
            position += 1;
            if matches!(data.get(position), Some(b'+' | b'-')) {
                position += 1;
            }
            if !data.get(position).is_some_and(u8::is_ascii_digit) {
                return Err(self.error("invalid number exponent"));
            }
            while data.get(position).is_some_and(u8::is_ascii_digit) {
                position += 1;
            }
        }
        let text = std::str::from_utf8(&data[start..position])
            .ok()
            .and_then(|text| text.parse::<f64>().ok());
        let Some(number) = text else {
            return Err(self.error("invalid number"));
        };
        self.position = position;
        Ok(number)
    }
}
