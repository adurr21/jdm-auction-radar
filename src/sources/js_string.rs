//! Helpers for reading data that a page hides inside JavaScript, the way
//! Next.js and similar frameworks embed their initial state.

/// Decodes the contents of a JavaScript string literal (without the quotes):
/// `\"` becomes `"`, `\\` a backslash, `\n` a newline, `\u0041` an `A`.
///
/// Returns `None` if the text contains an escape this decoder does not know,
/// so a new kind of encoding fails loudly instead of yielding wrong data.
#[must_use]
pub fn decode_js_string(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(&escape) = chars.peek() else {
            return None;
        };
        match escape {
            '\n' => {
                chars.next();
            }
            '\r' => {
                chars.next();
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
            }
            '"' | '\'' | '`' | '/' | '\\' => {
                out.push(escape);
                chars.next();
            }
            'b' => {
                out.push('\u{8}');
                chars.next();
            }
            'f' => {
                out.push('\u{c}');
                chars.next();
            }
            'n' => {
                out.push('\n');
                chars.next();
            }
            'r' => {
                out.push('\r');
                chars.next();
            }
            't' => {
                out.push('\t');
                chars.next();
            }
            'v' => {
                out.push('\u{b}');
                chars.next();
            }
            '0' => {
                out.push('\0');
                chars.next();
            }
            'u' | 'x' => {
                let width = if escape == 'u' { 4 } else { 2 };
                chars.next();
                let mut code = read_hex(&mut chars, width)?;
                // An astral character such as an emoji is written as a UTF-16
                // surrogate pair: two `\u` escapes in a row.
                if (0xD800..=0xDBFF).contains(&code) {
                    if chars.next() != Some('\\') || chars.next() != Some('u') {
                        return None;
                    }
                    let low = read_hex(&mut chars, 4)?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return None;
                    }
                    code = 0x1_0000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                }
                out.push(char::from_u32(code)?);
            }
            _ => return None,
        }
    }
    Some(out)
}

/// Reads exactly `width` hexadecimal digits.
fn read_hex(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, width: usize) -> Option<u32> {
    let mut digits = String::new();
    for _ in 0..width {
        digits.push(chars.next()?);
    }
    u32::from_str_radix(&digits, 16).ok()
}

/// Finds every JSON object in `text` that ends with `"__typename":"<name>"`,
/// and returns each object as its own JSON text. The surrounding text does
/// not have to be valid JSON.
///
/// Large objects are skipped: they would only match because they contain a
/// smaller object, and the records this bot looks for are small.
#[must_use]
pub fn typed_objects(text: &str, type_name: &str) -> Vec<String> {
    const MAX_OBJECT_SIZE: usize = 64 * 1024;
    let marker = format!("\"__typename\":\"{type_name}\"");
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut index = 0;
    let mut in_string = false;

    while index < bytes.len() {
        let ch = bytes[index];
        if in_string {
            match ch {
                b'\\' => index += 1,
                b'"' => in_string = false,
                _ => {}
            }
        } else {
            match ch {
                b'"' => in_string = true,
                b'{' => stack.push(index),
                b'}' => {
                    if let Some(start) = stack.pop() {
                        if index + 1 - start <= MAX_OBJECT_SIZE {
                            let object = &text[start..=index];
                            if object.contains(&marker) {
                                out.push(object.to_string());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        index += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_string_escapes_are_decoded() {
        assert_eq!(
            decode_js_string("a \\\"quoted\\\" word \\\\ \\n \\u00e9 \\u3042 \\x41"),
            Some("a \"quoted\" word \\ \n é あ A".to_string())
        );
        assert_eq!(
            decode_js_string("emoji \\ud83d\\ude00 pair"),
            Some("emoji 😀 pair".to_string())
        );
        assert_eq!(decode_js_string("line\\\ncontinue"), Some("linecontinue".to_string()));
        assert_eq!(decode_js_string("plain"), Some("plain".to_string()));
    }

    #[test]
    fn unknown_escapes_fail_loudly() {
        assert_eq!(decode_js_string("bad \\q escape"), None);
        assert_eq!(decode_js_string("dangling \\"), None);
        assert_eq!(decode_js_string("lone surrogate \\ud83d end"), None);
        assert_eq!(decode_js_string("short \\u12"), None);
    }

    #[test]
    fn typed_objects_are_extracted_from_surrounding_noise() {
        let text = r#"prefix {"id":"1","title":"A \"quote\" {brace}","__typename":"CarSchema"} between {"id":"2","nested":{"x":1},"__typename":"CarSchema"} {"id":"3","__typename":"Other"} end"#;
        let objects = typed_objects(text, "CarSchema");
        assert_eq!(objects.len(), 2);
        assert!(objects[0].starts_with("{\"id\":\"1\""));
        assert!(objects[1].starts_with("{\"id\":\"2\""));
    }

    #[test]
    fn braces_inside_strings_do_not_confuse_the_scan() {
        let text = r#"{"title":"} { not braces ","arr":[{"a":1}],"__typename":"T"}"#;
        assert_eq!(typed_objects(text, "T").len(), 1);
    }
}
