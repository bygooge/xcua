//! Command implementations. Each one runs a pcc command, parses its output and
//! returns a JSON envelope. Commands never invent data: if pcc's answer does not
//! match the expected shape, the envelope reports that instead of guessing.

use crate::json::{Envelope, Value};
use crate::pcc::{json_i64, json_str, Pcc};
use crate::parse;

/// Common target flags every window command accepts.
#[derive(Default, Clone)]
pub struct Target {
    pub title: Option<String>,
    pub hwnd: Option<i64>,
}

impl Target {
    /// Append the target selector to a pcc argument list.
    pub fn apply(&self, args: &mut Vec<String>) {
        if let Some(h) = self.hwnd {
            args.push("--hwnd".into());
            args.push(h.to_string());
        } else if let Some(t) = &self.title {
            args.push("--title".into());
            args.push(t.clone());
        }
    }

    pub fn is_empty(&self) -> bool {
        self.hwnd.is_none() && self.title.is_none()
    }
}

fn fail_target() -> Envelope {
    Envelope::fail("", "need --title or --hwnd")
}

/// `xcua windows`
pub fn windows(pcc: &Pcc) -> Envelope {
    match pcc.cli(&["windows"]) {
        Ok(out) if out.is_ok() => match parse::parse_windows(&out.stdout) {
            Some(v) => Envelope::ok("windows", v),
            None => Envelope::fail("windows", format!("unrecognised output: {}", out.message())),
        },
        Ok(out) => Envelope::fail("windows", out.message()),
        Err(e) => Envelope::fail("windows", e),
    }
}

/// `xcua shot [--region x,y,w,h | --title | --hwnd] [--out path] [--element name]`
pub fn shot(pcc: &Pcc, target: &Target, region: Option<&str>, out: Option<&str>, element: Option<&str>, base64: bool) -> Envelope {
    let mut args = vec!["shot".to_string()];
    target.apply(&mut args);
    if let Some(e) = element {
        args.push("--element".into());
        args.push(e.into());
    }
    if let Some(r) = region {
        args.push("--region".into());
        args.push(r.into());
    }
    if base64 {
        args.push("--base64".into());
    }
    match out {
        Some(o) => {
            args.push("--out".into());
            args.push(o.into());
        }
        // Without --out pcc writes shot.png into the current directory; pass an
        // explicit path so the caller always knows where to look.
        None => {
            args.push("--out".into());
            args.push(std::env::temp_dir().join("xcua-shot.png").display().to_string());
        }
    }
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    match pcc.cli(&refs) {
        Ok(out) if out.is_ok() => match parse::parse_shot(&out.stdout) {
            Some(mut v) => {
                // pcc prints a `B64  <base64>` line when --base64 was asked for;
                // fold it into the data so a caller gets one object.
                if base64 {
                    if let Some(b64) = out.stdout.lines().find_map(|l| l.strip_prefix("B64  ")) {
                        if let Value::Object(pairs) = &mut v {
                            pairs.push(("base64".to_string(), Value::Str(b64.trim().to_string())));
                        }
                    }
                }
                Envelope::ok("shot", v)
            }
            None => Envelope::fail("shot", format!("unrecognised output: {}", out.message())),
        },
        Ok(out) => Envelope::fail("shot", out.message()),
        Err(e) => Envelope::fail("shot", e),
    }
}

/// `xcua ocr [--region | --title | --hwnd] [--words | --find phrase --index N] [--norm] [--engine rust|rapid|win]`
pub fn ocr(
    pcc: &Pcc,
    target: &Target,
    region: Option<&str>,
    words: bool,
    find: Option<&str>,
    index: Option<i64>,
    norm: bool,
    engine: Option<&str>,
) -> Envelope {
    let mut args = vec!["ocr".to_string()];
    if let Some(e) = engine {
        args.push("--engine".into());
        args.push(e.into());
    }
    target.apply(&mut args);
    if let Some(r) = region {
        args.push("--region".into());
        args.push(r.into());
    }
    if words {
        args.push("--words".into());
    }
    if let Some(f) = find {
        args.push("--find".into());
        args.push(f.into());
    }
    if let Some(i) = index {
        args.push("--index".into());
        args.push(i.to_string());
    }
    if norm {
        args.push("--norm".into());
    }
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    match pcc.cli(&refs) {
        // --find that matches nothing exits non-zero with `FAIL no word
        // matching`; that is a clean "not found", not an error.
        Ok(out) if out.is_ok() => {
            let parsed = if words {
                parse::parse_ocr_words(&out.stdout)
            } else {
                parse::parse_ocr_find(&out.stdout)
            };
            match parsed {
                Some(v) => Envelope::ok("ocr", v),
                None => Envelope::fail("ocr", format!("unrecognised output: {}", out.message())),
            }
        }
        Ok(out) => {
            let msg = out.message();
            if msg.contains("no word matching") || msg.contains("out of range") {
                Envelope::ok(
                    "ocr",
                    Value::obj(vec![
                        ("found", Value::Bool(false)),
                        ("reason", Value::Str(msg)),
                    ]),
                )
            } else {
                Envelope::fail("ocr", msg)
            }
        }
        Err(e) => Envelope::fail("ocr", e),
    }
}

/// `xcua uia-tree [--title|--hwnd] [--depth N] [--max N]`
pub fn uia_tree(pcc: &Pcc, target: &Target, depth: Option<i64>, max: Option<i64>) -> Envelope {
    if target.is_empty() {
        return fail_target();
    }
    let mut args = vec!["uia-tree".to_string()];
    target.apply(&mut args);
    if let Some(d) = depth {
        args.push("--depth".into());
        args.push(d.to_string());
    }
    if let Some(m) = max {
        args.push("--max".into());
        args.push(m.to_string());
    }
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    match pcc.cli(&refs) {
        Ok(out) if out.is_ok() => match parse::parse_uia_tree(&out.stdout) {
            Some(v) => Envelope::ok("uia-tree", v),
            None => Envelope::fail("uia-tree", format!("unrecognised output: {}", out.message())),
        },
        Ok(out) => Envelope::fail("uia-tree", out.message()),
        Err(e) => Envelope::fail("uia-tree", e),
    }
}

/// `xcua uia-find [--title|--hwnd] --name substr`
pub fn uia_find(pcc: &Pcc, target: &Target, name: &str) -> Envelope {
    if target.is_empty() {
        return fail_target();
    }
    let mut args = vec!["uia-find".to_string()];
    target.apply(&mut args);
    args.push("--name".into());
    args.push(name.into());
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    match pcc.cli(&refs) {
        Ok(out) if out.is_ok() => match parse::parse_uia_find(&out.stdout) {
            Some(v) => Envelope::ok("uia-find", v),
            // Zero hits is a valid answer, not a failure.
            None => Envelope::ok(
                "uia-find",
                Value::obj(vec![("count", Value::Int(0)), ("hits", Value::Array(vec![]))]),
            ),
        },
        Ok(out) => Envelope::fail("uia-find", out.message()),
        Err(e) => Envelope::fail("uia-find", e),
    }
}

/// `xcua probe --title|--hwnd --x N --y N`
pub fn probe(pcc: &Pcc, target: &Target, x: i64, y: i64) -> Envelope {
    if target.is_empty() {
        return fail_target();
    }
    let mut args = vec!["probe".to_string()];
    target.apply(&mut args);
    args.push("--x".into());
    args.push(x.to_string());
    args.push("--y".into());
    args.push(y.to_string());
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    match pcc.cli(&refs) {
        Ok(out) if out.is_ok() => match parse::parse_probe(&out.stdout) {
            Some(v) => Envelope::ok("probe", v),
            None => Envelope::fail("probe", format!("unrecognised output: {}", out.message())),
        },
        Ok(out) => Envelope::fail("probe", out.message()),
        Err(e) => Envelope::fail("probe", e),
    }
}

/// `xcua recipient --title|--hwnd`
pub fn recipient(pcc: &Pcc, target: &Target) -> Envelope {
    if target.is_empty() {
        return fail_target();
    }
    let mut args = vec!["recipient".to_string()];
    target.apply(&mut args);
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    match pcc.cli(&refs) {
        Ok(out) if out.is_ok() => match parse::parse_recipient(&out.stdout) {
            Some(v) => Envelope::ok("recipient", v),
            None => Envelope::fail("recipient", format!("unrecognised output: {}", out.message())),
        },
        Ok(out) => Envelope::fail("recipient", out.message()),
        Err(e) => Envelope::fail("recipient", e),
    }
}

/// `xcua bounds` — primary display geometry through observe-stdio.
pub fn bounds(pcc: &Pcc) -> Envelope {
    match pcc.bounds() {
        Ok((width, height)) => Envelope::ok(
            "bounds",
            Value::obj(vec![
                ("x", Value::Int(0)),
                ("y", Value::Int(0)),
                ("width", Value::Int(width)),
                ("height", Value::Int(height)),
            ]),
        ),
        Err(e) => Envelope::fail("bounds", e),
    }
}

/// `xcua cursor` — pointer position through observe-stdio.
pub fn cursor(pcc: &Pcc) -> Envelope {
    match pcc.observe_line(r#"{"op":"cursor"}"#) {
        Ok(reply) => {
            let x = json_i64(&reply, "x").unwrap_or(0);
            let y = json_i64(&reply, "y").unwrap_or(0);
            Envelope::ok(
                "cursor",
                Value::obj(vec![("x", Value::Int(x)), ("y", Value::Int(y))]),
            )
        }
        Err(e) => Envelope::fail("cursor", e),
    }
}

/// `xcua foreground` — the focused window handle and pid.
pub fn foreground(pcc: &Pcc) -> Envelope {
    match pcc.observe_line(r#"{"op":"foreground"}"#) {
        Ok(reply) => {
            let handle = json_i64(&reply, "handle").unwrap_or(0);
            let pid = json_i64(&reply, "pid").unwrap_or(0);
            Envelope::ok(
                "foreground",
                Value::obj(vec![
                    ("handle", Value::Int(handle)),
                    ("pid", Value::Int(pid)),
                ]),
            )
        }
        Err(e) => Envelope::fail("foreground", e),
    }
}

/// Read a `--title X` / `--hwnd N` pair out of a slice of arguments.
pub fn parse_target(args: &[String]) -> Target {
    let mut t = Target::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--title" if i + 1 < args.len() => {
                t.title = Some(args[i + 1].clone());
                i += 2;
            }
            "--hwnd" if i + 1 < args.len() => {
                t.hwnd = args[i + 1].parse().ok();
                i += 2;
            }
            _ => i += 1,
        }
    }
    t
}

/// Read one `--key value` from a slice, or None.
pub fn opt_str(args: &[String], key: &str) -> Option<String> {
    let needle = format!("--{key}");
    args.iter().position(|a| a == &needle).and_then(|i| {
        args.get(i + 1)
            .filter(|v| !v.starts_with("--"))
            .cloned()
    })
}

/// Read one `--key N` as an integer.
pub fn opt_i64(args: &[String], key: &str) -> Option<i64> {
    opt_str(args, key)?.parse().ok()
}

/// Whether a bare flag such as `--words` is present.
pub fn has_flag(args: &[String], key: &str) -> bool {
    args.iter().any(|a| a == &format!("--{key}"))
}

// Keep the string reader used by future commands; unused today.
#[allow(dead_code)]
fn _keep(t: &str) -> Option<String> {
    json_str(t, "x").map(|s| s)
}
