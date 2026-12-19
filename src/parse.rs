//! Turns pcc's human-readable output into JSON.
//!
//! Each pcc command has its own layout; these parsers are deliberately narrow
//! and return `None` when the shape does not match, so a caller can report
//! "unexpected output" instead of guessing.

use crate::json::Value;

/// One line of `pcc windows`.
///
/// `handle     pid      pos            size         class                      title`
/// `459964     8292     150,1          1619x1036    Chrome_WidgetWin_1         询问模型身份`
///
/// Columns are space padded, but the title may itself contain spaces, so the
/// first five fields are split positionally and the remainder is the title.
pub fn parse_windows(text: &str) -> Option<Value> {
    let mut rows = Vec::new();
    let mut count = None;
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with("handle ") {
            continue;
        }
        // The trailing `(N windows)` summary is not a row.
        if let Some(rest) = line.strip_prefix('(') {
            if let Some(n) = rest.trim_end_matches(')').trim().split_whitespace().next() {
                count = n.parse::<i64>().ok();
            }
            continue;
        }
        // Columns are padded with runs of spaces, so each field is skipped
        // past whitespace rather than split on single spaces. The title is
        // whatever follows the class column, spaces included.
        let (handle_s, pid_s, pos, size, class, title) = match split_columns(line) {
            Some(v) => v,
            None => continue,
        };
        let handle: i64 = handle_s.parse().ok()?;
        let pid: i64 = pid_s.parse().ok()?;

        let (x, y) = split_pair(pos)?;
        let (width, height) = split_size(size)?;
        rows.push(Value::obj(vec![
            ("handle", Value::Int(handle)),
            ("pid", Value::Int(pid)),
            ("class", Value::Str(class)),
            ("title", Value::Str(title)),
            (
                "pos",
                Value::obj(vec![("x", Value::Int(x)), ("y", Value::Int(y))]),
            ),
            (
                "size",
                Value::obj(vec![
                    ("width", Value::Int(width)),
                    ("height", Value::Int(height)),
                ]),
            ),
        ]));
    }
    if rows.is_empty() {
        return None;
    }
    let len = rows.len() as i64;
    Some(Value::obj(vec![
        ("windows", Value::Array(rows)),
        ("count", Value::Int(count.unwrap_or(len))),
    ]))
}

/// Split one `pcc windows` row into handle, pid, pos, size, class and title.
///
/// The first four columns are numbers or numbers-with-separators and never
/// contain spaces, so they are read by skipping whitespace runs. Everything
/// after the class column is the title, which may itself contain spaces.
fn split_columns(line: &str) -> Option<(&str, &str, &str, &str, String, String)> {
    let mut fields: Vec<&str> = Vec::with_capacity(5);
    let mut rest = line;
    for _ in 0..4 {
        let trimmed = rest.trim_start();
        let (value, tail) = trimmed.split_once(char::is_whitespace)?;
        fields.push(value);
        rest = tail;
    }
    // class, then the remainder is the title (may be empty).
    let (class, title) = match rest.trim().split_once(char::is_whitespace) {
        Some((c, t)) => (c.trim().to_string(), t.trim().to_string()),
        None => (rest.trim().to_string(), String::new()),
    };
    Some((
        fields[0], fields[1], fields[2], fields[3], class, title,
    ))
}

/// `150,1` -> (150, 1). Negative origins are legal on Windows.
fn split_pair(text: &str) -> Option<(i64, i64)> {
    let (a, b) = text.split_once(',')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// `1619x1036` -> (1619, 1036).
fn split_size(text: &str) -> Option<(i64, i64)> {
    let (a, b) = text.split_once('x')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// `pcc shot` output:
/// `OK   saved C:\...\x.png (1920x1080) via copyfromscreen`
pub fn parse_shot(text: &str) -> Option<Value> {
    let line = text.lines().find(|l| l.contains("saved"))?;
    let after = line.splitn(2, "saved ").nth(1)?.to_string();
    let (path, rest) = after.split_once(" (")?;
    let (dims, how) = match rest.split_once(") via ") {
        Some((d, h)) => (d, h),
        None => (rest.trim_end_matches(')'), ""),
    };
    let (width, height) = split_size(dims)?;
    Some(Value::obj(vec![
        ("path", Value::Str(path.trim().to_string())),
        (
            "size",
            Value::obj(vec![
                ("width", Value::Int(width)),
                ("height", Value::Int(height)),
            ]),
        ),
        ("via", Value::Str(how.trim().to_string())),
    ]))
}

/// `pcc probe`:
/// `top hwnd=459964 class=Chrome_WidgetWin_1 client=(341,499)`
/// `  child hwnd=3081220 class=Chrome_RenderWidgetHostHWND text='Chrome Legacy Window' client=(341,499)`
pub fn parse_probe(text: &str) -> Option<Value> {
    let mut chain = Vec::new();
    let mut top_hwnd = None;
    let mut has_children = false;
    for line in text.lines() {
        let is_child = line.starts_with(' ') || line.starts_with('\t');
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let hwnd = parse_kv_u32(trimmed, "hwnd")? as i64;
        let class = parse_kv_bare(trimmed, "class")?.to_string();
        let client = parse_kv_paren(trimmed, "client").unwrap_or((0, 0));
        let text_attr = parse_kv_quoted(trimmed, "text");
        if !is_child && top_hwnd.is_none() {
            top_hwnd = Some(hwnd);
        }
        if is_child {
            has_children = true;
        }
        chain.push(Value::obj(vec![
            ("depth", Value::Int(if is_child { 1 } else { 0 })),
            ("hwnd", Value::Int(hwnd)),
            ("class", Value::Str(class)),
            ("text", match text_attr {
                Some(t) => Value::Str(t),
                None => Value::Null,
            }),
            (
                "client",
                Value::obj(vec![
                    ("x", Value::Int(client.0)),
                    ("y", Value::Int(client.1)),
                ]),
            ),
        ]));
    }
    if chain.is_empty() {
        return None;
    }
    Some(Value::obj(vec![
        ("top_hwnd", top_hwnd.unwrap_or(0).into()),
        ("has_children", Value::Bool(has_children)),
        ("chain", Value::Array(chain)),
    ]))
}

/// `pcc recipient`:
/// `window 459964 -> focus recipient 459964 (class Chrome_WidgetWin_1)`
pub fn parse_recipient(text: &str) -> Option<Value> {
    let line = text.lines().next()?;
    let window: i64 = line
        .split_whitespace()
        .nth(1)?
        .trim_end_matches(|c: char| !c.is_ascii_digit())
        .parse()
        .ok()?;
    let after = line.split("focus recipient ").nth(1)?;
    let recipient = after
        .split_whitespace()
        .next()?
        .parse::<i64>()
        .ok()?;
    let class = after
        .split("(class ")
        .nth(1)?
        .trim_end_matches(')')
        .to_string();
    Some(Value::obj(vec![
        ("window", Value::Int(window)),
        ("recipient", Value::Int(recipient)),
        ("class", Value::Str(class)),
    ]))
}

/// `pcc ocr --words`:
/// `engine: rust   words: 12`
/// `  (0,16,71,24) 0.994 完成分析`
pub fn parse_ocr_words(text: &str) -> Option<Value> {
    let header = text.lines().next()?;
    let engine = header
        .split("engine: ")
        .nth(1)?
        .split_whitespace()
        .next()?
        .to_string();
    let declared = header
        .split("words: ")
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse::<i64>()
        .ok();

    let mut boxes = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('(') {
            continue;
        }
        let end = trimmed.find(')')?;
        let inner = &trimmed[1..end];
        let parts: Vec<&str> = inner.split(',').collect();
        if parts.len() != 4 {
            continue;
        }
        let nums: Vec<i64> = parts.iter().filter_map(|p| p.trim().parse().ok()).collect();
        if nums.len() != 4 {
            continue;
        }
        let after = trimmed[end + 1..].trim();
        let (score, text) = match after.split_once(' ') {
            Some((s, t)) => (s.trim().parse::<f64>().ok(), t.trim().to_string()),
            None => (None, after.to_string()),
        };
        boxes.push(Value::obj(vec![
            (
                "rect",
                Value::obj(vec![
                    ("x", Value::Int(nums[0])),
                    ("y", Value::Int(nums[1])),
                    ("w", Value::Int(nums[2])),
                    ("h", Value::Int(nums[3])),
                ]),
            ),
            ("score", match score {
                Some(s) => Value::Float(s),
                None => Value::Null,
            }),
            ("text", Value::Str(text)),
        ]));
    }
    if boxes.is_empty() {
        return None;
    }
    Some(Value::obj(vec![
        ("engine", Value::Str(engine)),
        ("count", Value::Int(declared.unwrap_or(boxes.len() as i64))),
        ("boxes", Value::Array(boxes)),
    ]))
}

/// `pcc ocr --find`:
/// `OK   '微信' at screen (48,329)  opensky (25,305)  window-relative (48,329)  rect=(31,318,36,22) score=0.985  [2 match(es), rust]`
pub fn parse_ocr_find(text: &str) -> Option<Value> {
    let line = text.lines().find(|l| l.trim_start().starts_with("OK"))?;
    let matched = line
        .split('\'')
        .nth(1)?
        .to_string();
    let screen = parse_paren_pair(line, "screen")?;
    let opensky = parse_paren_pair(line, "opensky");
    let relative = parse_paren_pair(line, "window-relative");
    let rect = parse_rect(line);
    let score = parse_score(line);
    let matches = line
        .split('[')
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse::<i64>()
        .ok();

    Some(Value::obj(vec![
        ("matched", Value::Str(matched)),
        (
            "screen",
            Value::obj(vec![
                ("x", Value::Int(screen.0)),
                ("y", Value::Int(screen.1)),
            ]),
        ),
        (
            "opensky",
            match opensky {
                Some((x, y)) => Value::obj(vec![
                    ("x", Value::Int(x)),
                    ("y", Value::Int(y)),
                ]),
                None => Value::Null,
            },
        ),
        (
            "window_relative",
            match relative {
                Some((x, y)) => Value::obj(vec![
                    ("x", Value::Int(x)),
                    ("y", Value::Int(y)),
                ]),
                None => Value::Null,
            },
        ),
        (
            "rect",
            match rect {
                Some(r) => Value::obj(vec![
                    ("x", Value::Int(r.0)),
                    ("y", Value::Int(r.1)),
                    ("w", Value::Int(r.2)),
                    ("h", Value::Int(r.3)),
                ]),
                None => Value::Null,
            },
        ),
        ("score", match score {
            Some(s) => Value::Float(s),
            None => Value::Null,
        }),
        ("matches", match matches {
            Some(m) => Value::Int(m),
            None => Value::Int(1),
        }),
    ]))
}

fn parse_paren_pair(text: &str, key: &str) -> Option<(i64, i64)> {
    let needle = format!("{key} (");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let end = rest.find(')')?;
    let (a, b) = rest[..end].split_once(',')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

fn parse_rect(text: &str) -> Option<(i64, i64, i64, i64)> {
    let start = text.find("rect=(")? + "rect=(".len();
    let rest = &text[start..];
    let end = rest.find(')')?;
    let parts: Vec<&str> = rest[..end].split(',').collect();
    if parts.len() != 4 {
        return None;
    }
    let nums: Vec<i64> = parts.iter().filter_map(|p| p.trim().parse().ok()).collect();
    if nums.len() != 4 {
        return None;
    }
    Some((nums[0], nums[1], nums[2], nums[3]))
}

fn parse_score(text: &str) -> Option<f64> {
    let start = text.find("score=")? + "score=".len();
    let rest = &text[start..];
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// `pcc uia-tree` lines:
/// `  Button       name='最小化' class='' value='' [Invoke]`
/// Roles are padded, and `value` may contain spaces, so fields are read by key.
pub fn parse_uia_tree(text: &str) -> Option<Value> {
    let mut nodes = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        // The trailing `(N nodes)` summary is not a node.
        if line.trim_start().starts_with('(') {
            continue;
        }
        // Indent counts leading spaces; pcc nests UIA nodes two spaces per level.
        let indent = ((line.len() - line.trim_start().len()) / 2) as i64;
        let trimmed = line.trim();
        let mut rest = trimmed.splitn(2, char::is_whitespace);
        let role = rest.next()?.to_string();
        let body = rest.next().unwrap_or("");
        nodes.push(Value::obj(vec![
            ("depth", Value::Int(indent)),
            ("role", Value::Str(role)),
            (
                "runtime_id",
                match parse_kv_bare(body, "id").and_then(|s| s.parse::<i64>().ok()) {
                    Some(n) => Value::Int(n),
                    None => Value::Null,
                },
            ),
            ("name", parse_kv_quoted(body, "name").unwrap_or_default().into()),
            (
                "class",
                parse_kv_bare(body, "class").unwrap_or("").to_string().into(),
            ),
            ("value", parse_kv_quoted(body, "value").unwrap_or_default().into()),
            ("patterns", parse_bracket_list(body)),
            (
                "disabled",
                Value::Bool(trimmed.contains("disabled") || body.contains("disabled")),
            ),
        ]));
    }
    if nodes.is_empty() {
        return None;
    }
    Some(Value::obj(vec![
        ("count", Value::Int(nodes.len() as i64)),
        ("nodes", Value::Array(nodes)),
    ]))
}

/// `pcc uia-find` lines:
/// `[0] Button       name='最小化' class='Button' value='' rect=(174,145,43,33) [Invoke]`
pub fn parse_uia_find(text: &str) -> Option<Value> {
    let mut hits = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('[') {
            continue;
        }
        let close = trimmed.find(']')?;
        let index: i64 = trimmed[1..close].trim().parse().ok()?;
        let body = &trimmed[close + 1..];
        let mut rest = body.splitn(2, char::is_whitespace);
        let role = rest.next()?.trim().to_string();
        let tail = rest.next().unwrap_or("");
        hits.push(Value::obj(vec![
            ("index", Value::Int(index)),
            ("role", Value::Str(role)),
            (
                "runtime_id",
                match parse_kv_bare(tail, "id").and_then(|s| s.parse::<i64>().ok()) {
                    Some(n) => Value::Int(n),
                    None => Value::Null,
                },
            ),
            ("name", parse_kv_quoted(tail, "name").unwrap_or_default().into()),
            (
                "class",
                parse_kv_bare(tail, "class").unwrap_or("").to_string().into(),
            ),
            (
                "rect",
                match parse_rect(tail) {
                    Some(r) => Value::obj(vec![
                        ("x", Value::Int(r.0)),
                        ("y", Value::Int(r.1)),
                        ("w", Value::Int(r.2)),
                        ("h", Value::Int(r.3)),
                    ]),
                    None => Value::Null,
                },
            ),
            ("patterns", parse_bracket_list(tail)),
        ]));
    }
    if hits.is_empty() {
        return None;
    }
    Some(Value::obj(vec![
        ("count", Value::Int(hits.len() as i64)),
        ("hits", Value::Array(hits)),
    ]))
}

/// Parse `patterns=[Invoke,Value]` into a list.
fn parse_bracket_list(text: &str) -> Value {
    // `find` already returns an absolute index, so the closing bracket is
    // located from that position directly; adding the offset twice put `end`
    // before `start` and panicked on empty `[]`.
    match text.find('[') {
        Some(start) => match text[start..].find(']') {
            Some(offset) => {
                let end = start + offset;
                let inner = &text[start + 1..end];
                let items: Vec<Value> = inner
                    .split(',')
                    .map(|s| Value::Str(s.trim().to_string()))
                    .filter(|v| match v {
                        Value::Str(s) => !s.is_empty(),
                        _ => false,
                    })
                    .collect();
                Value::Array(items)
            }
            None => Value::Array(Vec::new()),
        },
        None => Value::Array(Vec::new()),
    }
}

/// Read `key='value'` (single or double quoted). UIA names may contain spaces.
fn parse_kv_quoted(text: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let quote = rest.chars().next()?;
    if quote != '\'' && quote != '"' {
        return None;
    }
    let mut out = String::new();
    let mut body = rest[quote.len_utf8()..].chars();
    while let Some(c) = body.next() {
        if c == quote {
            return Some(out);
        }
        out.push(c);
    }
    None
}

/// Read `key=value` where the value ends at whitespace or `'`.
fn parse_kv_bare<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key}=");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '\'')
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

/// Read `key=(x,y)`.
fn parse_kv_paren(text: &str, key: &str) -> Option<(i64, i64)> {
    let needle = format!("{key}=(");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let end = rest.find(')')?;
    let (a, b) = rest[..end].split_once(',')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// Read `key=12345` as u32 (window handles are printed unsigned).
fn parse_kv_u32(text: &str, key: &str) -> Option<u32> {
    parse_kv_bare(text, key)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_with_spaced_title() {
        let text = "handle     pid      pos            size         class                      title\n\
                    459964     8292     150,1          1619x1036    Chrome_WidgetWin_1         询问模型身份 — DeepSeek Harness\n\
                    (1 windows)";
        let v = parse_windows(text).expect("parse");
        let s = v.to_string();
        assert!(s.contains("\"handle\":459964"));
        assert!(s.contains("\"pid\":8292"));
        assert!(s.contains("\"title\":\"询问模型身份 — DeepSeek Harness\""));
        assert!(s.contains("\"count\":1"));
    }

    #[test]
    fn handles_negative_window_origin() {
        let text = "handle pid pos size class title\n\
                    65812 8516 -9,-9 1938x1048 ApplicationFrameWindow 设置";
        let v = parse_windows(text).expect("parse");
        assert!(v.to_string().contains("\"x\":-9"));
    }

    #[test]
    fn parses_shot_line() {
        let v = parse_shot("OK   saved C:\\t\\x.png (1920x1080) via copyfromscreen").expect("p");
        assert!(v.to_string().contains("\"width\":1920"));
        assert!(v.to_string().contains("copyfromscreen"));
    }

    #[test]
    fn parses_ocr_find_with_opensky() {
        let line = "OK   '微信' at screen (48,329)  opensky (25,305)  window-relative (48,329)  rect=(31,318,36,22) score=0.985  [2 match(es), rust]";
        let v = parse_ocr_find(line).expect("parse");
        let s = v.to_string();
        assert!(s.contains("\"matched\":\"微信\""));
        assert!(s.contains("\"opensky\":{\"x\":25,\"y\":305}"));
        assert!(s.contains("\"score\":0.985"));
        assert!(s.contains("\"matches\":2"));
    }

    #[test]
    fn parses_ocr_words_boxes() {
        let text = "engine: rust   words: 2\n  (0,16,71,24) 0.994 完成分析\n  (3,66,322,19) 0.988 的文件";
        let v = parse_ocr_words(text).expect("parse");
        let s = v.to_string();
        assert!(s.contains("\"engine\":\"rust\""));
        assert!(s.contains("完成分析"));
        assert!(s.contains("\"score\":0.994"));
    }

    #[test]
    fn parses_probe_children() {
        // The child line really is indented in pcc output; a `\`+newline
        // continuation would eat that indent, so build it explicitly.
        let text = concat!(
            "top hwnd=459964 class=Chrome_WidgetWin_1 client=(341,499)\n",
            "  child hwnd=3081220 class=Chrome_RenderWidgetHostHWND ",
            "text='Chrome Legacy Window' client=(341,499)",
        );
        let v = parse_probe(text).expect("parse");
        let s = v.to_string();
        assert!(s.contains("\"top_hwnd\":459964"));
        assert!(s.contains("\"has_children\":true"));
        assert!(s.contains("Chrome_RenderWidgetHostHWND"));
    }

    #[test]
    fn parses_recipient() {
        let v = parse_recipient("window 459964 -> focus recipient 459964 (class Chrome_WidgetWin_1)")
            .expect("parse");
        let s = v.to_string();
        assert!(s.contains("\"recipient\":459964"));
        assert!(s.contains("Chrome_WidgetWin_1"));
    }

    #[test]
    fn parses_uia_tree_roles_and_patterns() {
        let text = "  Button       name='最小化' class='' value='' [Invoke]\n\
                     5111844    Document     name='文本编辑器' class='Edit' value='' [Scroll,Text]";
        let v = parse_uia_tree(text).expect("parse");
        let s = v.to_string();
        assert!(s.contains("最小化"));
        assert!(s.contains("\"count\":2"));
    }

    #[test]
    fn parses_uia_find_index_and_rect() {
        let text = "[0] Button       name='内存清除' class='Button' value='' rect=(174,145,43,33) [Invoke]\n\
                    (1 hits)";
        let v = parse_uia_find(text).expect("parse");
        let s = v.to_string();
        assert!(s.contains("\"index\":0"));
        assert!(s.contains("内存清除"));
        assert!(s.contains("\"w\":43"));
    }

    #[test]
    fn returns_none_on_unrecognised_shape() {
        assert!(parse_windows("garbage").is_none());
        assert!(parse_ocr_find("FAIL no word matching").is_none());
    }
}
