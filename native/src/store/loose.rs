//! What the server makes of a value that is not what it expected, so that both keep the same thing.

use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// An expression known from the start, made once.
macro_rules! pattern {
    ($text:expr) => {{
        static PATTERN: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| $crate::store::loose::expression($text));
        &*PATTERN
    }};
}
pub(crate) use pattern;

/// An expression as JavaScript reads it: its words and its figures are those of plain English.
pub fn expression(text: &str) -> Regex {
    let text = text.replace(r"\b", r"(?-u:\b)").replace(r"\d", "[0-9]");
    Regex::new(&text).expect("a known expression")
}

/// What is in a list, or nothing.
pub fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// Each of these once, cleaned, less the empty ones: the first `most`.
pub fn once(values: impl IntoIterator<Item = Value>, most: usize, long: usize) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for value in values {
        let text = clean(&value, long);
        if !text.is_empty() && !kept.contains(&text) {
            kept.push(text);
        }
    }
    kept.truncate(most);
    kept
}

/// The name of a thing made of what it holds: the beginning of its hash.
pub fn named(kind: &str, whole: &Value) -> String {
    format!("{kind}:{}", &hashed(&whole.to_string())[..24])
}

/// The hash of a text, as it is written in the names.
pub fn hashed(text: &str) -> String {
    Sha256::digest(text).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `String(value || "")`.
pub fn text(value: &Value) -> String {
    match value {
        Value::Null | Value::Bool(false) => String::new(),
        Value::Bool(true) => "true".into(),
        Value::Number(number) if number.as_f64() == Some(0.0) => String::new(),
        Value::Number(number) => super::number(number.as_f64().unwrap_or_default()).to_string(),
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(text).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// What JavaScript takes for a space.
pub fn space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// One line without needless spaces, of `most` characters as JavaScript counts them.
pub fn clean(value: &Value, most: usize) -> String {
    let text = text(value);
    let line = text.split(space).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
    cut(&line, most).into()
}

/// The same, or that when there is nothing left.
pub fn label(value: &Value, otherwise: &str) -> String {
    let label = clean(value, LABEL);
    if label.is_empty() { otherwise.into() } else { label }
}

/// How long a name may be.
const LABEL: usize = 180;

/// Its length as JavaScript counts it.
pub fn length(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// `text.trim()`.
pub fn trim(text: &str) -> &str {
    text.trim_matches(space)
}

/// Whether JavaScript takes it for a yes.
pub fn truthy(value: &Value) -> bool {
    matches!(value, Value::Array(_) | Value::Object(_)) || !text(value).is_empty()
}

/// `value || null`.
pub fn held(value: &Value) -> Value {
    if truthy(value) { value.clone() } else { Value::Null }
}

/// The first of these fields that says something, or null.
pub fn either(object: &Value, fields: &[&str]) -> Value {
    fields.iter().map(|field| &object[*field]).find(|value| truthy(value)).cloned().unwrap_or_default()
}

/// The number in this field. Null counts for zero, but not a field that is not there.
pub fn figure(object: &Value, field: &str) -> Option<f64> {
    object.get(field).and_then(amount)
}

/// Its first `most` characters as JavaScript counts them.
pub fn cut(text: &str, most: usize) -> &str {
    let mut count = 0;
    let end = text.char_indices().find(|(_, c)| {
        count += c.len_utf16();
        count > most
    });
    &text[..end.map_or(text.len(), |(at, _)| at)]
}

/// `Number(value)`, or nothing when that is no number.
pub fn amount(value: &Value) -> Option<f64> {
    let amount = match value {
        Value::Null | Value::Bool(false) => 0.0,
        Value::Bool(true) => 1.0,
        Value::Number(number) => number.as_f64()?,
        Value::String(text) if text.trim().is_empty() => 0.0,
        Value::String(text) => text.trim().parse().ok()?,
        Value::Array(_) | Value::Object(_) => return None,
    };
    Some(amount).filter(|amount| amount.is_finite())
}

/// `Math.round(value)`.
pub fn round(value: f64) -> f64 {
    (value + 0.5).floor()
}

/// `Number(value.toFixed(digits))`: what is right in the middle goes up.
pub fn fixed(value: f64, digits: usize) -> f64 {
    let whole = format!("{value:.60}");
    let rest = whole.split_once('.').map_or("", |(_, rest)| &rest[digits..]);
    let middle = rest.strip_prefix('5').is_some_and(|rest| rest.bytes().all(|byte| byte == b'0'));
    let value = if middle { value + value.signum() * f64::EPSILON } else { value };
    format!("{value:.digits$}").parse().unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_line_is_cleaned_as_the_server_does() {
        assert_eq!(clean(&json!("  Léa \n\u{a0} M. "), 60), "Léa M.");
        assert_eq!(clean(&json!("abc def"), 4), "abc ");
        // Half of a character is not kept.
        assert_eq!(clean(&json!("ab😀"), 3), "ab");
        assert_eq!([clean(&json!(0), 9), clean(&json!(12.0), 9), clean(&json!(null), 9)], ["", "12", ""]);
    }

    #[test]
    fn amounts_are_read_from_what_was_typed() {
        assert_eq!(
            [amount(&json!(" 14.5 ")), amount(&json!("")), amount(&json!("x"))],
            [Some(14.5), Some(0.0), None]
        );
        assert_eq!([round(2.5), round(-2.5), round(2.4)], [3.0, -2.0, 2.0]);
        assert_eq!([fixed(0.03125, 4), fixed(0.2, 4), fixed(1.45, 1)], [0.0313, 0.2, 1.4]);
    }
}
