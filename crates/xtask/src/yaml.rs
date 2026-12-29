use serde_json::{Map, Value};
use std::collections::HashSet;

#[derive(Debug, Clone)]
struct Line {
    indent: usize,
    text: String,
    number: usize,
}

pub fn parse(text: &str) -> Result<Value, String> {
    let mut lines = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        if raw.trim().is_empty() || raw.trim_start().starts_with('#') {
            continue;
        }
        let indent = raw.bytes().take_while(|b| *b == b' ').count();
        if raw[..indent].contains('\t') {
            return Err(format!("line {}: tabs are not indentation", i + 1));
        }
        lines.push(Line {
            indent,
            text: strip_comment(raw[indent..].trim_end()).trim().to_string(),
            number: i + 1,
        });
    }
    if lines.is_empty() {
        return Ok(Value::Null);
    }
    let (value, next) = parse_node(&lines, 0, lines[0].indent)?;
    if next != lines.len() {
        return Err(format!("line {}: unexpected content", lines[next].number));
    }
    Ok(value)
}

fn strip_comment(s: &str) -> &str {
    let mut quote = None;
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '\'' | '"') => quote = Some(c),
            (Some(q), x) if x == q => quote = None,
            (None, '[' | '{') => depth += 1,
            (None, ']' | '}') => depth -= 1,
            (None, '#') if depth == 0 && (i == 0 || s.as_bytes()[i - 1].is_ascii_whitespace()) => {
                return &s[..i]
            }
            _ => {}
        }
    }
    s
}

fn parse_node(lines: &[Line], start: usize, indent: usize) -> Result<(Value, usize), String> {
    if start >= lines.len() || lines[start].indent < indent {
        return Ok((Value::Null, start));
    }
    if lines[start].indent != indent {
        return Err(format!("line {}: invalid indentation", lines[start].number));
    }
    if lines[start].text == "-" || lines[start].text.starts_with("- ") {
        parse_sequence(lines, start, indent)
    } else {
        parse_mapping(lines, start, indent)
    }
}

fn parse_mapping(lines: &[Line], mut i: usize, indent: usize) -> Result<(Value, usize), String> {
    let mut map = Map::new();
    let mut seen = HashSet::new();
    while i < lines.len() && lines[i].indent == indent && !lines[i].text.starts_with('-') {
        let line = &lines[i];
        let Some(pos) = find_colon(&line.text) else {
            return Err(format!("line {}: expected mapping key", line.number));
        };
        let key = unquote(line.text[..pos].trim());
        if !seen.insert(key.clone()) {
            return Err(format!(
                "{}.{} is duplicated at line {}",
                key, key, line.number
            ));
        }
        let rest = line.text[pos + 1..].trim();
        i += 1;
        let value = if rest == "|"
            || rest == ">"
            || rest.starts_with("|-")
            || rest.starts_with(">-")
            || rest.starts_with("|+")
            || rest.starts_with(">+")
        {
            let folded = rest.starts_with('>');
            let chomp = rest.ends_with('-');
            let (v, next) = block_scalar(lines, i, indent, folded, chomp);
            i = next;
            Value::String(v)
        } else if rest.is_empty() {
            if i < lines.len() && lines[i].indent > indent {
                let (v, next) = parse_node(lines, i, lines[i].indent)?;
                i = next;
                v
            } else {
                Value::Null
            }
        } else {
            scalar(rest)?
        };
        map.insert(key, value);
    }
    Ok((Value::Object(map), i))
}

fn parse_sequence(lines: &[Line], mut i: usize, indent: usize) -> Result<(Value, usize), String> {
    let mut out = Vec::new();
    while i < lines.len() && lines[i].indent == indent && lines[i].text.starts_with('-') {
        let line = &lines[i];
        let rest = line.text[1..].trim();
        i += 1;
        if rest.is_empty() {
            let (v, next) = if i < lines.len() && lines[i].indent > indent {
                parse_node(lines, i, lines[i].indent)?
            } else {
                (Value::Null, i)
            };
            i = next;
            out.push(v);
            continue;
        }
        if find_colon(rest).is_some() {
            let synthetic = Line {
                indent: indent + 2,
                text: rest.to_string(),
                number: line.number,
            };
            let mut chunk = vec![synthetic.clone()];
            while i < lines.len() && lines[i].indent > indent {
                chunk.push(Line {
                    indent: lines[i].indent,
                    text: lines[i].text.clone(),
                    number: lines[i].number,
                });
                i += 1;
            }
            let (v, used) = parse_mapping(&chunk, 0, indent + 2)?;
            if used != chunk.len() {
                return Err(format!("line {}: invalid sequence mapping", line.number));
            }
            out.push(v);
        } else {
            out.push(scalar(rest)?);
        }
    }
    Ok((Value::Array(out), i))
}

fn block_scalar(
    lines: &[Line],
    mut i: usize,
    parent: usize,
    folded: bool,
    chomp: bool,
) -> (String, usize) {
    let mut values = Vec::new();
    let mut base = None;
    while i < lines.len() && lines[i].indent > parent {
        base.get_or_insert(lines[i].indent);
        values.push(lines[i].text.clone());
        i += 1;
    }
    let mut s = if folded {
        values.join(" ")
    } else {
        values.join("\n")
    };
    if !chomp {
        s.push('\n');
    }
    (s, i)
}

fn find_colon(s: &str) -> Option<usize> {
    let mut quote = None;
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '\'' | '"') => quote = Some(c),
            (Some(q), x) if x == q => quote = None,
            (None, '[' | '{') => depth += 1,
            (None, ']' | '}') => depth -= 1,
            (None, ':')
                if depth == 0
                    && (s[i + 1..].is_empty() || s.as_bytes()[i + 1].is_ascii_whitespace()) =>
            {
                return Some(i)
            }
            _ => {}
        }
    }
    None
}
fn unquote(s: &str) -> String {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}
fn scalar(s: &str) -> Result<Value, String> {
    let s = s.trim();
    if s.starts_with('[') || s.starts_with('{') {
        return parse_flow(s);
    }
    if (s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')) {
        return Ok(Value::String(unquote(s)));
    }
    match s {
        "null" | "Null" | "NULL" | "~" => Ok(Value::Null),
        "true" | "True" | "TRUE" => Ok(Value::Bool(true)),
        "false" | "False" | "FALSE" => Ok(Value::Bool(false)),
        _ => {
            if let Ok(n) = s.parse::<i64>() {
                Ok(Value::Number(n.into()))
            } else if let Ok(n) = s.parse::<f64>() {
                Ok(serde_json::Number::from_f64(n)
                    .map(Value::Number)
                    .unwrap_or(Value::String(s.to_string())))
            } else {
                Ok(Value::String(unquote(s)))
            }
        }
    }
}
fn parse_flow(s: &str) -> Result<Value, String> {
    let inner = &s[1..s.len() - 1];
    let is_map = s.starts_with('{');
    let parts = split_flow(inner);
    if is_map {
        let mut m = Map::new();
        for p in parts {
            let Some(i) = find_colon(&p) else {
                return Err("invalid flow mapping".into());
            };
            m.insert(unquote(p[..i].trim()), scalar(p[i + 1..].trim())?);
        }
        Ok(Value::Object(m))
    } else {
        Ok(Value::Array(
            parts
                .into_iter()
                .map(|p| scalar(p.trim()))
                .collect::<Result<_, _>>()?,
        ))
    }
}
fn split_flow(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut d = 0;
    let mut q = None;
    for (i, c) in s.char_indices() {
        match (q, c) {
            (None, '"' | '\'') => q = Some(c),
            (Some(x), y) if x == y => q = None,
            (None, '[' | '{') => d += 1,
            (None, ']' | '}') => d -= 1,
            (None, ',') if d == 0 => {
                out.push(s[start..i].to_string());
                start = i + 1
            }
            _ => {}
        }
    }
    if start < s.len() {
        out.push(s[start..].to_string())
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flow_and_nested() {
        let v = parse("a:\n  - x: 1\n    y: true\nb: [one, two]\n").unwrap();
        assert_eq!(v["a"][0]["x"], 1);
        assert_eq!(v["b"][1], "two");
    }
}
