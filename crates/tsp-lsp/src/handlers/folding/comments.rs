//! Template-aware raw comment scanning for folding ranges.

/// Scans source for multiline block comments, including comments nested inside
/// template interpolations while ignoring comment markers in string/template
/// text.
pub(super) fn multi_line_comments(text: &str) -> Vec<(u32, u32)> {
    #[derive(Clone, Copy)]
    enum Mode {
        Code { interpolation: bool, braces: usize },
        Template,
    }

    let bytes = text.as_bytes();
    let mut modes = vec![Mode::Code {
        interpolation: false,
        braces: 0,
    }];
    let mut comments = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        match modes.last_mut().copied().unwrap_or(Mode::Code {
            interpolation: false,
            braces: 0,
        }) {
            Mode::Template => match bytes[index] {
                b'\\' => {
                    index += 1;
                    index += text[index..]
                        .chars()
                        .next()
                        .map(char::len_utf8)
                        .unwrap_or(0);
                    continue;
                }
                b'`' => {
                    modes.pop();
                    index += 1;
                    continue;
                }
                b'$' if bytes.get(index + 1) == Some(&b'{') => {
                    modes.push(Mode::Code {
                        interpolation: true,
                        braces: 0,
                    });
                    index += 2;
                    continue;
                }
                _ => {}
            },
            Mode::Code { .. } => {
                if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'/') {
                    index += 2;
                    while index < bytes.len() && bytes[index] != b'\n' {
                        index += 1;
                    }
                    continue;
                }
                if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
                    let start = index;
                    index += 2;
                    while index < bytes.len()
                        && !(bytes[index] == b'*' && bytes.get(index + 1) == Some(&b'/'))
                    {
                        index += 1;
                    }
                    let end = (index + 2).min(bytes.len());
                    if text
                        .get(start..end)
                        .is_some_and(|comment| comment.contains('\n'))
                    {
                        comments.push((start as u32, end as u32));
                    }
                    index = end;
                    continue;
                }
                match bytes[index] {
                    b'"' | b'\'' => {
                        let quote = bytes[index];
                        index += 1;
                        while index < bytes.len() {
                            match bytes[index] {
                                b'\\' => {
                                    index += 1;
                                    index += text[index..]
                                        .chars()
                                        .next()
                                        .map(char::len_utf8)
                                        .unwrap_or(0);
                                }
                                byte if byte == quote => {
                                    index += 1;
                                    break;
                                }
                                _ => index += 1,
                            }
                        }
                        continue;
                    }
                    b'`' => {
                        modes.push(Mode::Template);
                        index += 1;
                        continue;
                    }
                    b'{' => {
                        if let Some(Mode::Code {
                            interpolation: true,
                            braces,
                        }) = modes.last_mut()
                        {
                            *braces += 1;
                        }
                    }
                    b'}' => {
                        if let Some(Mode::Code {
                            interpolation: true,
                            braces,
                        }) = modes.last_mut()
                        {
                            if *braces == 0 {
                                modes.pop();
                                index += 1;
                                continue;
                            }
                            *braces -= 1;
                        }
                    }
                    _ => {}
                }
            }
        }
        index += text[index..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(1);
    }
    comments
}

#[cfg(test)]
mod tests {
    use super::multi_line_comments;

    #[test]
    fn finds_multiline_comment_inside_template_interpolation() {
        let source = "const value = `before ${1 + /*\ninside\n*/ 2}`;\n";
        assert_eq!(multi_line_comments(source).len(), 1);
    }

    #[test]
    fn ignores_markers_in_template_text_and_nested_strings() {
        let source = "const value = `/* not a comment */ ${\"/* nope */\" + 1}`;\n";
        assert!(multi_line_comments(source).is_empty());
    }
}
