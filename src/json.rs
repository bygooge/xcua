//! Minimal JSON writer. xcua only ever emits, never parses, so this is
//! deliberately one-directional and dependency-free.
//!
//! Values are nested freely; every string is escaped the way RFC 8259 requires.
//! Numbers are written from f64/i64 directly, so no formatting surprises.

use std::fmt::Write as _;

#[derive(Debug, Clone)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

impl Value {
    pub fn obj<K, V>(pairs: Vec<(K, V)>) -> Value
    where
        K: Into<String>,
        V: Into<Value>,
    {
        Value::Object(pairs.into_iter().map(|(k, v)| (k.into(), v.into())).collect())
    }

    pub fn arr<I, V>(items: I) -> Value
    where
        I: IntoIterator<Item = V>,
        V: Into<Value>,
    {
        Value::Array(items.into_iter().map(Into::into).collect())
    }

    /// Escape and quote one string. Control characters below 0x20 must be
    /// escaped; `/` stays literal. Non-ASCII passes through as UTF-8, which is
    /// what a JSON reader expects.
    fn write_string(out: &mut String, text: &str) {
        out.push('"');
        for c in text.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\u{8}' => out.push_str("\\b"),
                '\u{c}' => out.push_str("\\f"),
                c if (c as u32) < 0x20 => {
                    let _ = write!(out, "\\u{:04x}", c as u32);
                }
                c => out.push(c),
            }
        }
        out.push('"');
    }

    pub fn write_to(&self, out: &mut String) {
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Int(i) => {
                let _ = write!(out, "{i}");
            }
            // Whole floats print as integers so `0.0` does not become `"0.0"`.
            Value::Float(f) => {
                if f.is_finite() {
                    let _ = write!(out, "{f}");
                } else {
                    out.push_str("null");
                }
            }
            Value::Str(s) => Self::write_string(out, s),
            Value::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write_to(out);
                }
                out.push(']');
            }
            Value::Object(pairs) => {
                out.push('{');
                for (i, (key, value)) in pairs.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    Self::write_string(out, key);
                    out.push(':');
                    value.write_to(out);
                }
                out.push('}');
            }
        }
    }

    pub fn to_string(&self) -> String {
        let mut out = String::new();
        self.write_to(&mut out);
        out
    }
}

impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::Str(v.to_string())
    }
}
impl From<String> for Value {
    fn from(v: String) -> Self {
        Value::Str(v)
    }
}
impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}
impl From<i64> for Value {
    fn from(v: i64) -> Self {
        Value::Int(v)
    }
}
impl From<i32> for Value {
    fn from(v: i32) -> Self {
        Value::Int(v as i64)
    }
}
impl From<u32> for Value {
    fn from(v: u32) -> Self {
        Value::Int(v as i64)
    }
}
impl From<usize> for Value {
    fn from(v: usize) -> Self {
        Value::Int(v as i64)
    }
}
impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Float(v)
    }
}
impl From<Option<i64>> for Value {
    fn from(v: Option<i64>) -> Self {
        match v {
            Some(i) => Value::Int(i),
            None => Value::Null,
        }
    }
}
impl From<Option<String>> for Value {
    fn from(v: Option<String>) -> Self {
        match v {
            Some(s) => Value::Str(s),
            None => Value::Null,
        }
    }
}
impl<T: Into<Value>> From<Vec<T>> for Value {
    fn from(v: Vec<T>) -> Self {
        Value::Array(v.into_iter().map(Into::into).collect())
    }
}
impl From<()> for Value {
    fn from(_: ()) -> Self {
        Value::Null
    }
}

/// One result envelope. Every command answers with this shape so a caller can
/// branch on `ok` before looking at anything else.
pub struct Envelope {
    pub ok: bool,
    pub command: String,
    pub data: Option<Value>,
    pub error: Option<String>,
}

impl Envelope {
    pub fn ok(command: &str, data: impl Into<Value>) -> Self {
        Envelope {
            ok: true,
            command: command.to_string(),
            data: Some(data.into()),
            error: None,
        }
    }

    pub fn fail(command: &str, error: impl Into<String>) -> Self {
        Envelope {
            ok: false,
            command: command.to_string(),
            data: None,
            error: Some(error.into()),
        }
    }

    /// A failure whose error text means "the thing asked for is not there".
    /// The exit code layer keys off this marker so `ok:false` + not-found still
    /// exits 1 rather than 3.
    pub fn not_found(command: &str, error: impl Into<String>) -> Self {
        let text: String = error.into();
        Envelope::fail(command, format!("not found: {text}"))
    }

    /// A usage error: a missing or malformed argument. Carries a marker so the
    /// exit code layer returns 2 instead of 3.
    pub fn usage(command: &str, error: impl Into<String>) -> Self {
        let text: String = error.into();
        Envelope::fail(command, format!("usage: {text}"))
    }

    pub fn to_string(&self) -> String {
        let mut pairs = vec![
            ("ok".to_string(), Value::Bool(self.ok)),
            ("command".to_string(), Value::Str(self.command.clone())),
        ];
        match &self.data {
            Some(d) => pairs.push(("data".to_string(), d.clone())),
            None => pairs.push(("data".to_string(), Value::Null)),
        }
        match &self.error {
            Some(e) => pairs.push(("error".to_string(), Value::Str(e.clone())),),
            None => pairs.push(("error".to_string(), Value::Null)),
        }
        Value::Object(pairs).to_string()
    }

    /// Exit code contract: 0 success / 1 not found / 2 usage / 3 backend fail.
    pub fn exit_code(&self) -> u32 {
        if self.ok {
            0
        } else {
            match self.error.as_deref() {
                Some(e) if e.contains("not found") => 1,
                Some(e) if e.contains("usage:") => 2,
                _ => 3,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_control_and_quote() {
        let v = Value::Str("a\"b\\c\nd\te".to_string());
        assert_eq!(v.to_string(), r#""a\"b\\c\nd\te""#);
    }

    #[test]
    fn escapes_bare_control_chars() {
        let v = Value::Str("\u{1}\u{1f}".to_string());
        assert_eq!(v.to_string(), r#""\u0001\u001f""#);
    }

    #[test]
    fn keeps_chinese_literal() {
        let v = Value::Str("文件传输助手".to_string());
        assert_eq!(v.to_string(), r#""文件传输助手""#);
    }

    #[test]
    fn nested_object_round_trips_textually() {
        let v = Value::obj(vec![
            ("handle", Value::Int(1)),
            ("pos", Value::obj(vec![("x", Value::Int(2)), ("y", Value::Int(3))])),
            ("tags", Value::arr(vec!["a", "b"])),
        ]);
        assert_eq!(
            v.to_string(),
            r#"{"handle":1,"pos":{"x":2,"y":3},"tags":["a","b"]}"#
        );
    }

    #[test]
    fn envelope_has_stable_key_order() {
        let e = Envelope::ok("test", Value::Int(5));
        assert_eq!(
            e.to_string(),
            r#"{"ok":true,"command":"test","data":5,"error":null}"#
        );
    }

    #[test]
    fn not_found_maps_to_exit_one() {
        assert_eq!(Envelope::ok("x", Value::Null).exit_code(), 0);
        assert_eq!(Envelope::not_found("x", "no window").exit_code(), 1);
        assert_eq!(Envelope::fail("x", "boom").exit_code(), 3);
    }
}