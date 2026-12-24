//! Makes text from the other side safe to display.
//!
//! Text from the friend's PC ends up in the helper's terminal and in Claude's
//! context, and the helper's messages end up in the friend's window. Neither
//! side gets to send escape sequences, hidden characters or reordered text.

/// Removes control characters, terminal escapes, and invisible or
/// direction-changing Unicode. Keeps newlines and tabs.
pub fn text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\n' | '\t' => out.push(c),
            '\r' => {
                // CRLF becomes LF; a lone CR would let output overwrite a line.
                if chars.peek() != Some(&'\n') {
                    out.push('\n');
                }
            }
            '\u{1b}' => skip_escape(&mut chars),
            c if c.is_control() || is_hidden(c) => {}
            c => out.push(c),
        }
    }
    out
}

/// Shows characters that would be hidden instead of removing them, for text
/// that somebody is about to approve: `echo a[U+200B]`.
pub fn reveal(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.replace("\r\n", "\n").chars() {
        // The one that only asks for a coloured emoji is harmless and common.
        if c == '\u{fe0f}' {
            continue;
        }
        if c != '\n' && c != '\t' && (c.is_control() || is_hidden(c)) {
            out.push_str(&format!("[U+{:04X}]", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// Like [`text`], but on one line and at most `max` characters.
pub fn line(input: &str, max: usize) -> String {
    let flat = text(input).split_whitespace().collect::<Vec<_>>().join(" ");
    truncate(&flat, max)
}

/// Cuts to at most `max` characters, ending in an ellipsis when shortened.
pub fn truncate(input: &str, max: usize) -> String {
    if input.chars().count() <= max {
        return input.to_owned();
    }
    let mut short: String = input.chars().take(max.saturating_sub(1)).collect();
    short.push('…');
    short
}

fn skip_escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    match chars.peek() {
        // CSI: parameters, then one final byte in @..~
        Some('[') => {
            chars.next();
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
        // OSC, DCS, SOS, PM, APC: run until BEL or ST (ESC \). Stopping at a
        // line break keeps an unfinished sequence from hiding what follows.
        Some(']' | 'P' | 'X' | '^' | '_') => {
            chars.next();
            while let Some(c) = chars.next() {
                if c == '\u{7}' || c == '\n' {
                    break;
                }
                if c == '\u{1b}' {
                    if chars.peek() == Some(&'\\') {
                        chars.next();
                    }
                    break;
                }
            }
        }
        Some(_) => {
            chars.next();
        }
        None => {}
    }
}

/// Cleans every string inside a JSON value, including object keys.
pub fn json(value: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Value::String(s) => Value::String(text(&s)),
        Value::Array(items) => Value::Array(items.into_iter().map(json).collect()),
        Value::Object(map) => Value::Object(map.into_iter().map(|(k, v)| (text(&k), json(v))).collect()),
        other => other,
    }
}

/// Characters that are invisible or change how nearby text reads.
fn is_hidden(c: char) -> bool {
    matches!(c,
        '\u{00ad}'                      // soft hyphen
        | '\u{034f}'
        | '\u{061c}'
        | '\u{115f}'..='\u{1160}'
        | '\u{17b4}'..='\u{17b5}'
        | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}'       // zero width, direction marks
        | '\u{2028}'..='\u{2029}'       // line and paragraph separators
        | '\u{202a}'..='\u{202e}'       // bidi embedding and override
        | '\u{2060}'..='\u{206f}'       // word joiner, bidi isolates
        | '\u{2800}'                    // blank braille
        | '\u{3164}'
        | '\u{fe00}'..='\u{fe0f}'       // variation selectors
        | '\u{feff}'
        | '\u{ffa0}'
        | '\u{fff0}'..='\u{fffb}'
        | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0000}'..='\u{e0fff}'     // tag characters (hidden ASCII)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_terminal_escapes() {
        assert_eq!(text("\u{1b}[31mred\u{1b}[0m ok"), "red ok");
        assert_eq!(text("a\u{1b}]0;evil title\u{7}b"), "ab");
        assert_eq!(text("a\u{1b}]52;c;ZXZpbA==\u{1b}\\b"), "ab");
        assert_eq!(text("a\u{9b}31mb"), "a31mb");
        assert_eq!(text("tail\u{1b}"), "tail");
    }

    #[test]
    fn strips_hidden_and_reordering_characters() {
        assert_eq!(text("safe\u{202e}gpj.exe"), "safegpj.exe");
        assert_eq!(text("a\u{200b}b\u{e0041}c"), "abc");
    }

    #[test]
    fn text_for_approval_shows_what_would_be_hidden() {
        assert_eq!(reveal("a;'\u{1b}]';calc;'\u{7}'"), "a;'[U+001B]]';calc;'[U+0007]'");
        assert_eq!(reveal("x\u{202e}y\rz"), "x[U+202E]y[U+000D]z");
        assert_eq!(reveal("a\r\n\tb ❤\u{fe0f}"), "a\n\tb ❤");
    }

    #[test]
    fn an_unfinished_escape_cannot_hide_the_next_line() {
        assert_eq!(text("a\u{1b}]0;never closed\nimportant"), "aimportant");
    }

    #[test]
    fn json_is_cleaned_all_the_way_down() {
        let dirty = serde_json::json!({"a\u{200b}": ["\u{1b}[31mx", 1, {"b": "y\u{202e}"}]});
        assert_eq!(json(dirty), serde_json::json!({"a": ["x", 1, {"b": "y"}]}));
    }

    #[test]
    fn keeps_ordinary_text() {
        assert_eq!(text("naïve café 日本 🎮\tok\nnext"), "naïve café 日本 🎮\tok\nnext");
    }

    #[test]
    fn a_lone_carriage_return_cannot_overwrite_a_line() {
        assert_eq!(
            text("delete everything\rjust looking"),
            "delete everything\njust looking"
        );
        assert_eq!(text("a\r\nb"), "a\nb");
    }

    #[test]
    fn one_line_and_truncated() {
        assert_eq!(line("  a\n b  ", 10), "a b");
        assert_eq!(line("abcdefgh", 5), "abcd…");
    }
}
