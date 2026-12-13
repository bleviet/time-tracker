//! Differences between an expected and an actual result, written for a person to read.

use serde_json::{Number, Value};
use similar::TextDiff;

const MAX_LINES: usize = 40;

/// One line per difference, each starting with the JSON pointer of the value.
///
/// Numbers match when both are integers and equal, or within a relative tolerance of 1e-9.
pub fn json_diff(expected: &Value, actual: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    walk(&mut String::new(), expected, actual, &mut lines);
    cap(lines)
}

fn walk(path: &mut String, expected: &Value, actual: &Value, out: &mut Vec<String>) {
    match (expected, actual) {
        (Value::Object(e), Value::Object(a)) => {
            for key in e.keys().chain(a.keys().filter(|k| !e.contains_key(*k))) {
                child(path, key, e.get(key), a.get(key), out);
            }
        }
        (Value::Array(e), Value::Array(a)) => {
            if e.len() != a.len() {
                out.push(format!(
                    "{}: expected {} items, got {}",
                    shown(path),
                    e.len(),
                    a.len()
                ));
            }
            for i in 0..e.len().max(a.len()) {
                child(path, &i.to_string(), e.get(i), a.get(i), out);
            }
        }
        (Value::Number(e), Value::Number(a)) if numbers_match(e, a) => {}
        (e, a) if e == a => {}
        (e, a) => out.push(format!(
            "{}: expected {}, got {}",
            shown(path),
            short(e),
            short(a)
        )),
    }
}

fn child(
    path: &mut String,
    key: &str,
    expected: Option<&Value>,
    actual: Option<&Value>,
    out: &mut Vec<String>,
) {
    let len = path.len();
    path.push('/');
    path.push_str(&key.replace('~', "~0").replace('/', "~1"));
    match (expected, actual) {
        (Some(e), Some(a)) => walk(path, e, a, out),
        (Some(e), None) => out.push(format!("{path}: missing, expected {}", short(e))),
        (None, Some(a)) => out.push(format!("{path}: unexpected {}", short(a))),
        (None, None) => {}
    }
    path.truncate(len);
}

fn shown(path: &str) -> &str {
    if path.is_empty() { "(root)" } else { path }
}

fn numbers_match(expected: &Number, actual: &Number) -> bool {
    if !expected.is_f64() && !actual.is_f64() {
        return expected == actual;
    }
    let (e, a) = (
        expected.as_f64().unwrap_or(f64::NAN),
        actual.as_f64().unwrap_or(f64::NAN),
    );
    (e - a).abs() <= 1e-9 * e.abs().max(a.abs())
}

fn short(value: &Value) -> String {
    let text = value.to_string();
    match text.char_indices().nth(120) {
        Some((cut, _)) => format!("{}...", &text[..cut]),
        None => text,
    }
}

/// A unified diff of two texts, or a note when they differ only in line endings.
pub fn text_diff(expected: &str, actual: &str) -> Vec<String> {
    if expected.replace("\r\n", "\n") == actual.replace("\r\n", "\n") {
        return vec!["texts differ only in line endings (CRLF against LF)".to_owned()];
    }
    let diff = TextDiff::from_lines(expected, actual)
        .unified_diff()
        .context_radius(2)
        .header("expected", "actual")
        .to_string();
    cap(diff.lines().map(str::to_owned).collect())
}

/// Bytes that are not both UTF-8: the offset of the first difference.
pub fn bytes_diff(expected: &[u8], actual: &[u8]) -> Vec<String> {
    match (std::str::from_utf8(expected), std::str::from_utf8(actual)) {
        (Ok(e), Ok(a)) => text_diff(e, a),
        _ => {
            let at = expected
                .iter()
                .zip(actual)
                .take_while(|(e, a)| e == a)
                .count();
            vec![format!(
                "binary content differs at byte {at} (expected {} bytes, got {})",
                expected.len(),
                actual.len()
            )]
        }
    }
}

fn cap(mut lines: Vec<String>) -> Vec<String> {
    if lines.len() > MAX_LINES {
        let more = lines.len() - MAX_LINES;
        lines.truncate(MAX_LINES);
        lines.push(format!("... and {more} more lines"));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn equal_json_has_no_diff() {
        let doc = json!({"a": [1, "x", null, {"b": true}]});
        assert!(json_diff(&doc, &doc.clone()).is_empty());
    }

    #[test]
    fn floats_match_within_relative_tolerance() {
        assert!(json_diff(&json!(0.1 + 0.2), &json!(0.3)).is_empty());
        assert!(json_diff(&json!(7.5), &json!(7.5 * (1.0 + 5e-10))).is_empty());
        assert!(json_diff(&json!(8), &json!(8.0)).is_empty());
        assert_eq!(
            json_diff(&json!({"h": 7.5}), &json!({"h": 7.5001})),
            ["/h: expected 7.5, got 7.5001"]
        );
    }

    #[test]
    fn integers_compare_exactly() {
        assert_eq!(
            json_diff(
                &json!(9_007_199_254_740_993_u64),
                &json!(9_007_199_254_740_992_u64)
            ),
            ["(root): expected 9007199254740993, got 9007199254740992"]
        );
    }

    #[test]
    fn reports_each_difference_with_its_path() {
        let expected =
            json!({"cells": {"A1": {"value": "Task"}, "B2": {"bold": true}}, "rows": [1, 2]});
        let actual = json!({"cells": {"A1": {"value": "Aufgabe"}, "C3": {}}, "rows": [1, 2, 3]});
        assert_eq!(
            json_diff(&expected, &actual),
            [
                "/cells/A1/value: expected \"Task\", got \"Aufgabe\"",
                "/cells/B2: missing, expected {\"bold\":true}",
                "/cells/C3: unexpected {}",
                "/rows: expected 2 items, got 3",
                "/rows/2: unexpected 3",
            ]
        );
    }

    #[test]
    fn pointer_escapes_slash_in_keys() {
        assert_eq!(
            json_diff(&json!({"a/b": 1}), &json!({"a/b": 2})),
            ["/a~1b: expected 1, got 2"]
        );
    }

    #[test]
    fn text_diff_is_unified() {
        let lines = text_diff("a;b\n1;2\n3;4\n", "a;b\n1;9\n3;4\n");
        assert_eq!(
            lines,
            [
                "--- expected",
                "+++ actual",
                "@@ -1,3 +1,3 @@",
                " a;b",
                "-1;2",
                "+1;9",
                " 3;4"
            ]
        );
    }

    #[test]
    fn text_diff_names_line_ending_changes() {
        assert_eq!(
            text_diff("a\nb\n", "a\r\nb\r\n"),
            ["texts differ only in line endings (CRLF against LF)"]
        );
    }

    #[test]
    fn long_diffs_are_capped() {
        let expected: Vec<Value> = (0..100).map(Value::from).collect();
        let lines = json_diff(&Value::from(expected), &json!([]));
        assert_eq!(lines.len(), MAX_LINES + 1);
        assert_eq!(lines.last().unwrap(), "... and 61 more lines");
    }

    #[test]
    fn binary_diff_names_the_offset() {
        assert_eq!(
            bytes_diff(&[0xff, 1, 2], &[0xff, 1, 3, 4]),
            ["binary content differs at byte 2 (expected 3 bytes, got 4)"]
        );
    }
}
