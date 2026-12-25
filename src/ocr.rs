//! OCR through the bundled PP-OCR engine.
//!
//! The engine (`pcc-ocr-rust.exe`), its three ONNX models and the character
//! table are embedded in this binary, so a single `xcua.exe` is enough to run
//! OCR. On first use they are extracted to a per-user cache directory
//! (`%LOCALAPPDATA%\xcua-rs\v0.2.0`); later runs reuse the extracted files
//! when the size already matches.
//!
//! `--engine win` is a second, fully in-process backend through WinRT
//! `Windows.Media.Ocr`. It needs no child process and no embedded assets, but
//! returns one box per word with no confidence score, so it is opt-in only.
//!
//! Everything the caller needs is normalised here into JSON, so `ocr` and
//! `observe` never parse the engine's text output themselves.

use crate::json::{Envelope, Value};
use crate::observe::{self, Target};
use crate::shot;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

/// Assets embedded at build time. `concat!(env!("CARGO_MANIFEST_DIR"))` keeps
/// the paths independent of the working directory cargo was invoked from.
const OCR_EXE: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/pcc-ocr-rust.exe"));
const OCR_KEYS: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/ppocr_keys.txt"));
const DET_MODEL: &[u8] =
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/ocr-models/ch_PP-OCRv4_det_infer.onnx"));
const REC_MODEL: &[u8] =
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/ocr-models/ch_PP-OCRv4_rec_infer.onnx"));
const CLS_MODEL: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/ocr-models/ch_ppocr_mobile_v2.0_cls_infer.onnx"
));

static ASSET_DIR: OnceLock<PathBuf> = OnceLock::new();

/// One recognised word: text, rectangle in image coordinates, confidence.
pub struct Word {
    pub text: String,
    pub rect: (i32, i32, i32, i32),
    pub score: f64,
}

/// Where the embedded OCR engine and models are extracted to.
fn asset_dir() -> Result<PathBuf, String> {
    if let Some(path) = ASSET_DIR.get() {
        return Ok(path.clone());
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let path = base.join("xcua-rs").join("v0.2.0");
    std::fs::create_dir_all(path.join("ocr-models"))
        .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    write_asset(&path.join("pcc-ocr-rust.exe"), OCR_EXE)?;
    write_asset(&path.join("ppocr_keys.txt"), OCR_KEYS)?;
    write_asset(&path.join("ocr-models").join("ch_PP-OCRv4_det_infer.onnx"), DET_MODEL)?;
    write_asset(&path.join("ocr-models").join("ch_PP-OCRv4_rec_infer.onnx"), REC_MODEL)?;
    write_asset(
        &path.join("ocr-models").join("ch_ppocr_mobile_v2.0_cls_infer.onnx"),
        CLS_MODEL,
    )?;
    let _ = ASSET_DIR.set(path.clone());
    Ok(path)
}

/// Write an embedded asset only when the size on disk differs, so a second run
/// pays nothing and a partially written file from a killed process is repaired.
fn write_asset(path: &PathBuf, bytes: &[u8]) -> Result<(), String> {
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() == bytes.len() as u64 {
            return Ok(());
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("cannot move into {}: {e}", path.display()))?;
    Ok(())
}

/// Locate the OCR engine: an explicit `XCUA_OCR` override, else the copy
/// extracted from this binary.
fn engine_path() -> Result<PathBuf, String> {
    if let Ok(explicit) = std::env::var("XCUA_OCR") {
        if !explicit.is_empty() {
            let p = PathBuf::from(explicit);
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    let dir = asset_dir()?;
    let exe = dir.join("pcc-ocr-rust.exe");
    if exe.is_file() {
        return Ok(exe);
    }
    Err(format!(
        "bundled OCR engine could not be extracted to {}",
        exe.display()
    ))
}

/// Run the engine and return its stdout.
///
/// The extracted copy lives beside its `ocr-models` folder and
/// `ppocr_keys.txt`, which is exactly the layout the engine looks for, so only
/// `XCUA_OCR` (pointing at a foreign build) needs the model paths spelled out.
fn run_engine(args: &[String]) -> Result<String, String> {
    let exe = engine_path()?;
    let out = Command::new(&exe)
        .args(args)
        .output()
        .map_err(|e| format!("failed to start {}: {e}", exe.display()))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if !out.status.success() && stdout.is_empty() {
        return Err(format!("OCR engine failed ({}): {stderr}", out.status));
    }
    if stdout.starts_with("FAIL ") {
        return Err(stdout.trim_start_matches("FAIL ").to_string());
    }
    Ok(stdout)
}

/// Parse `engine: rust   words: N` followed by `  (x,y,w,h) score text` lines.
fn parse_words(stdout: &str) -> Vec<Word> {
    let mut words = Vec::new();
    for line in stdout.lines() {
        let t = line.trim();
        if !t.starts_with('(') {
            continue;
        }
        let Some(end) = t.find(')') else { continue };
        let nums: Vec<i32> = t[1..end]
            .split(',')
            .filter_map(|p| p.trim().parse().ok())
            .collect();
        if nums.len() != 4 {
            continue;
        }
        let rest = t[end + 1..].trim();
        let mut parts = rest.splitn(2, ' ');
        let score: f64 = parts.next().unwrap_or("0").parse().unwrap_or(0.0);
        let text = parts.next().unwrap_or("").to_string();
        if text.is_empty() {
            continue;
        }
        words.push(Word {
            text,
            rect: (nums[0], nums[1], nums[2], nums[3]),
            score,
        });
    }
    words
}

/// A capture handed to OCR, with the origin its coordinates are relative to.
pub struct Capture {
    pub image: shot::Image,
    pub method: &'static str,
    /// Screen position of the image's top-left corner.
    pub origin: (i32, i32),
}

/// Capture the requested target for OCR, walking the black-image fallback chain.
fn capture_for_ocr(
    target: &Target,
    region: Option<&str>,
    capture_mode: &str,
) -> Result<Capture, String> {
    if let Some(r) = region {
        let parts: Vec<i32> = r
            .split(',')
            .map(|p| p.trim().parse().unwrap_or(0))
            .collect();
        if parts.len() != 4 {
            return Err("--region needs x,y,w,h".into());
        }
        let c = shot::capture_region(parts[0], parts[1], parts[2], parts[3])?;
        return Ok(Capture {
            image: c.image,
            method: c.method,
            origin: (parts[0], parts[1]),
        });
    }
    if !target.is_empty() {
        let hwnd = target
            .handle()
            .ok_or_else(|| format!("no visible window matching '{}'", target.title.clone().unwrap_or_default()))?;
        let c = shot::capture_auto(hwnd, capture_mode)?;
        let rect = crate::native::window_rect(hwnd).unwrap_or_default();
        return Ok(Capture {
            image: c.image,
            method: c.method,
            origin: (rect.left, rect.top),
        });
    }
    let (w, h) = crate::native::screen_size();
    let c = shot::capture_region(0, 0, w, h)?;
    Ok(Capture {
        image: c.image,
        method: c.method,
        origin: (0, 0),
    })
}

/// Write the capture to a temp PNG and return its path.
fn write_temp_png(image: &shot::Image) -> Result<PathBuf, String> {
    let path = std::env::temp_dir().join(format!(
        "xcua-ocr-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0)
    ));
    let png = image.to_png()?;
    std::fs::write(&path, png).map_err(|e| format!("cannot write temp PNG: {e}"))?;
    Ok(path)
}

fn word_json(w: &Word) -> Value {
    Value::obj(vec![
        (
            "rect",
            Value::obj(vec![
                ("x", Value::Int(w.rect.0 as i64)),
                ("y", Value::Int(w.rect.1 as i64)),
                ("w", Value::Int(w.rect.2 as i64)),
                ("h", Value::Int(w.rect.3 as i64)),
            ]),
        ),
        ("score", Value::Float(w.score)),
        ("text", Value::Str(w.text.clone())),
    ])
}

/// `ocr` — every word, a phrase lookup, or a normalised point.
pub fn ocr(
    target: &Target,
    region: Option<&str>,
    words: bool,
    find: Option<&str>,
    index: i64,
    norm: bool,
    engine: &str,
    capture_mode: &str,
) -> Envelope {
    let command = "ocr";
    if !crate::shot::is_valid_capture_mode(capture_mode) {
        return Envelope::usage(
            command,
            format!("--capture must be auto|printwindow|wgc|screen, got '{capture_mode}'"),
        );
    }
    if engine != "rust" && engine != "auto" && engine != "win" {
        return Envelope::fail(
            command,
            format!(
                "--engine {engine} is not implemented: this build ships the bundled rust \
                 (PP-OCR) engine and the in-process Windows.Media.Ocr backend (`--engine win`). \
                 The Python RapidOCR backend is listed as unimplemented in the delivery report."
            ),
        );
    }
    let cap = match capture_for_ocr(target, region, capture_mode) {
        Ok(c) => c,
        Err(e) => return Envelope::fail(command, e),
    };
    // Black-image guard: the fallback chain should have handled this, but a
    // forced `--capture printwindow` can still produce one, and handing a black
    // frame to the engine wastes a full inference pass.
    if cap.image.is_black() {
        return Envelope::fail(
            command,
            "captured frame is black (capture_method=printwindow returned black); \
             retry with --capture auto or --capture screen",
        );
    }
    // `--engine win` stays inside this process: no temp PNG, no child process.
    if engine == "win" {
        return ocr_with_win(&cap, words, find, index, norm);
    }
    let png = match write_temp_png(&cap.image) {
        Ok(p) => p,
        Err(e) => return Envelope::fail(command, e),
    };

    let mut args = vec![
        "--png".to_string(),
        png.display().to_string(),
        "--origin-x".to_string(),
        cap.origin.0.to_string(),
        "--origin-y".to_string(),
        cap.origin.1.to_string(),
    ];
    if words {
        args.push("--words".to_string());
    }
    if let Some(f) = find {
        args.push("--find".to_string());
        args.push(f.to_string());
    }
    if find.is_some() {
        args.push("--index".to_string());
        args.push(index.to_string());
    }
    if norm {
        let (sw, sh) = crate::native::screen_size();
        args.push("--norm".to_string());
        args.push("--screen-w".to_string());
        args.push(sw.to_string());
        args.push("--screen-h".to_string());
        args.push(sh.to_string());
    }

    let stdout = match run_engine(&args) {
        Ok(s) => s,
        Err(e) => {
            let _ = std::fs::remove_file(&png);
            // A phrase that is not on screen is a clean answer, not a failure.
            if e.contains("no word matching") {
                return Envelope::ok(
                    command,
                    Value::obj(vec![
                        ("found", Value::Bool(false)),
                        ("reason", Value::Str(e)),
                        ("capture_method", Value::Str(cap.method.to_string())),
                    ]),
                );
            }
            return Envelope::fail(command, e);
        }
    };
    let _ = std::fs::remove_file(&png);

    if let Some(f) = find {
        // "OK 'text' at screen (x,y) opensky (x,y) ... rect=(x,y,w,h) score=0.9"
        let parsed = parse_find_line(&stdout, f);
        return match parsed {
            Some(v) => Envelope::ok(
                command,
                Value::obj(vec![
                    ("found", Value::Bool(true)),
                    ("capture_method", Value::Str(cap.method.to_string())),
                    ("match", v),
                ]),
            ),
            None => Envelope::fail(command, format!("unrecognised OCR output: {stdout}")),
        };
    }

    let found = parse_words(&stdout);
    if !words {
        // Without `--words` the engine prints the header and then one line of
        // space-joined text — no per-word boxes. Take that line verbatim rather
        // than trying to rebuild it from boxes that were never printed.
        let text = stdout
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty() && !l.starts_with('(') && !l.starts_with("engine:"))
            .last()
            .unwrap_or("")
            .to_string();
        let count = stdout
            .lines()
            .next()
            .and_then(|h| h.split("words:").nth(1))
            .and_then(|n| n.trim().parse::<i64>().ok())
            .unwrap_or(found.len() as i64);
        return Envelope::ok(
            command,
            Value::obj(vec![
                ("text", Value::Str(text)),
                ("count", Value::Int(count)),
                ("capture_method", Value::Str(cap.method.to_string())),
            ]),
        );
    }
    let json: Vec<Value> = found.iter().map(word_json).collect();
    Envelope::ok(
        command,
        Value::obj(vec![
            ("engine", Value::Str("rust".into())),
            ("count", Value::Int(found.len() as i64)),
            ("words", Value::Array(json)),
            ("capture_method", Value::Str(cap.method.to_string())),
        ]),
    )
}

/// The `--engine win` path: Windows.Media.Ocr, in-process.
///
/// The JSON shape matches the PP-OCR path so a caller can switch backends
/// without changing its parser; the differences are real and documented in
/// `ocr_win`: boxes are per word, and `score` is `null` because WinRT reports
/// no confidence.
fn ocr_with_win(
    cap: &Capture,
    words: bool,
    find: Option<&str>,
    index: i64,
    norm: bool,
) -> Envelope {
    let command = "ocr";
    let recognized = match crate::ocr_win::recognize(&cap.image, "") {
        Ok(w) => w,
        Err(e) => return Envelope::fail(command, e),
    };

    if let Some(needle) = find {
        return match crate::ocr_win::find_phrase(&recognized, needle) {
            Some((hit, matches)) => {
                let cx = cap.origin.0 + hit.rect.0 + hit.rect.2 / 2;
                let cy = cap.origin.1 + hit.rect.1 + hit.rect.3 / 2;
                let pairs = vec![
                    ("found", Value::Bool(true)),
                    ("capture_method", Value::Str(cap.method.to_string())),
                    (
                        "match",
                        Value::obj(vec![
                            ("matched", Value::Str(hit.text.clone())),
                            (
                                "screen",
                                Value::obj(vec![
                                    ("x", Value::Int(cx as i64)),
                                    ("y", Value::Int(cy as i64)),
                                ]),
                            ),
                            (
                                "window_relative",
                                Value::obj(vec![
                                    ("x", Value::Int((hit.rect.0 + hit.rect.2 / 2) as i64)),
                                    ("y", Value::Int((hit.rect.1 + hit.rect.3 / 2) as i64)),
                                ]),
                            ),
                            (
                                "rect",
                                Value::obj(vec![
                                    ("x", Value::Int(hit.rect.0 as i64)),
                                    ("y", Value::Int(hit.rect.1 as i64)),
                                    ("w", Value::Int(hit.rect.2 as i64)),
                                    ("h", Value::Int(hit.rect.3 as i64)),
                                ]),
                            ),
                            ("score", Value::Null),
                            ("matches", Value::Int(matches as i64)),
                            (
                                "opensky",
                                if norm {
                                    let (sw, sh) = crate::native::screen_size();
                                    if sw > 0 && sh > 0 {
                                        Value::obj(vec![
                                            (
                                                "x",
                                                Value::Int(
                                                    (cx as f64 * 1000.0 / sw as f64).round() as i64,
                                                ),
                                            ),
                                            (
                                                "y",
                                                Value::Int(
                                                    (cy as f64 * 1000.0 / sh as f64).round() as i64,
                                                ),
                                            ),
                                        ])
                                    } else {
                                        Value::Null
                                    }
                                } else {
                                    Value::Null
                                },
                            ),
                        ]),
                    ),
                ];
                let _ = index;
                Envelope::ok(command, Value::obj(pairs))
            }
            None => Envelope::ok(
                command,
                Value::obj(vec![
                    ("found", Value::Bool(false)),
                    (
                        "reason",
                        Value::Str(format!(
                            "no word matching '{needle}' (win, {} words)",
                            recognized.len()
                        )),
                    ),
                    ("capture_method", Value::Str(cap.method.to_string())),
                ]),
            ),
        };
    }

    if !words {
        return Envelope::ok(
            command,
            Value::obj(vec![
                ("text", Value::Str(crate::ocr_win::full_text(&recognized))),
                ("count", Value::Int(recognized.len() as i64)),
                ("capture_method", Value::Str(cap.method.to_string())),
            ]),
        );
    }
    let json: Vec<Value> = recognized.iter().map(crate::ocr_win::word_json).collect();
    Envelope::ok(
        command,
        Value::obj(vec![
            ("engine", Value::Str("win".into())),
            ("count", Value::Int(recognized.len() as i64)),
            ("words", Value::Array(json)),
            ("capture_method", Value::Str(cap.method.to_string())),
        ]),
    )
}

/// Pull the fields out of the engine's `--find` result line.
fn parse_find_line(line: &str, asked: &str) -> Option<Value> {
    let ok = line.lines().find(|l| l.trim_start().starts_with("OK"))?;
    let matched = ok.split('\'').nth(1).unwrap_or(asked).to_string();
    let screen = paren_pair(ok, "screen")?;
    let opensky = paren_pair(ok, "opensky");
    let relative = paren_pair(ok, "window-relative");
    let rect = rect_field(ok);
    let score = score_field(ok);
    let matches = ok
        .split('[')
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(1);
    Some(Value::obj(vec![
        ("matched", Value::Str(matched)),
        (
            "screen",
            Value::obj(vec![
                ("x", Value::Int(screen.0 as i64)),
                ("y", Value::Int(screen.1 as i64)),
            ]),
        ),
        (
            "opensky",
            match opensky {
                Some((x, y)) => Value::obj(vec![
                    ("x", Value::Int(x as i64)),
                    ("y", Value::Int(y as i64)),
                ]),
                None => Value::Null,
            },
        ),
        (
            "window_relative",
            match relative {
                Some((x, y)) => Value::obj(vec![
                    ("x", Value::Int(x as i64)),
                    ("y", Value::Int(y as i64)),
                ]),
                None => Value::Null,
            },
        ),
        (
            "rect",
            match rect {
                Some((x, y, w, h)) => Value::obj(vec![
                    ("x", Value::Int(x as i64)),
                    ("y", Value::Int(y as i64)),
                    ("w", Value::Int(w as i64)),
                    ("h", Value::Int(h as i64)),
                ]),
                None => Value::Null,
            },
        ),
        ("score", Value::Float(score.unwrap_or(0.0))),
        ("matches", Value::Int(matches)),
    ]))
}

fn paren_pair(text: &str, key: &str) -> Option<(i32, i32)> {
    let needle = format!("{key} (");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let end = rest.find(')')?;
    let (a, b) = rest[..end].split_once(',')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

fn rect_field(text: &str) -> Option<(i32, i32, i32, i32)> {
    let start = text.find("rect=(")? + "rect=(".len();
    let rest = &text[start..];
    let end = rest.find(')')?;
    let nums: Vec<i32> = rest[..end]
        .split(',')
        .filter_map(|p| p.trim().parse().ok())
        .collect();
    if nums.len() != 4 {
        return None;
    }
    Some((nums[0], nums[1], nums[2], nums[3]))
}

fn score_field(text: &str) -> Option<f64> {
    let start = text.find("score=")? + "score=".len();
    let rest = &text[start..];
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// `observe` — one call that returns bounds, UIA tree, OCR words and an image.
///
/// This is the command an agent uses to get the whole picture of a window
/// without five round trips. Every part is best-effort: a window whose UIA tree
/// is unavailable still returns its bounds and OCR words.
pub fn observe(target: &Target, args: &[String]) -> Envelope {
    let command = "observe";
    if target.is_empty() {
        return Envelope::usage(command, "need --title or --hwnd");
    }
    let hwnd = match target.handle() {
        Some(h) => {
            if !crate::native::is_window(h) {
                return Envelope::not_found(command, format!("no window with hwnd {}", h.0 as i64));
            }
            h
        }
        None => {
            return Envelope::not_found(
                command,
                format!("no visible window matching '{}'", target.title.clone().unwrap_or_default()),
            )
        }
    };
    let capture_mode = observe::opt_str(args, "capture")
        .unwrap_or_else(|| "auto".to_string());
    if !crate::shot::is_valid_capture_mode(&capture_mode) {
        return Envelope::usage(
            command,
            format!("--capture must be auto|printwindow|wgc|screen, got '{capture_mode}'"),
        );
    }
    let want_image = !observe::has_flag(args, "no-image");

    let mut data: Vec<(String, Value)> = Vec::new();
    data.push(("handle".into(), Value::Int(hwnd.0 as i64)));
    data.push(("class".into(), Value::Str(crate::native::window_class(hwnd))));
    data.push(("title".into(), Value::Str(crate::native::window_text(hwnd))));
    data.push(("state".into(), Value::Str(crate::native::window_state(hwnd).to_string())));

    // Bounds
    if let Some(r) = crate::native::window_rect(hwnd) {
        data.push((
            "bounds".into(),
            Value::obj(vec![
                ("x", Value::Int(r.left as i64)),
                ("y", Value::Int(r.top as i64)),
                ("w", Value::Int((r.right - r.left) as i64)),
                ("h", Value::Int((r.bottom - r.top) as i64)),
            ]),
        ));
    }

    // UIA tree, best-effort.
    let tree = crate::uia::with_uia(|client| {
        let top = crate::uia::element_from_hwnd(client, hwnd)?;
        Some(crate::uia::walk(&top, client, 12, 200))
    })
    .flatten();
    match tree {
        Some(nodes) => {
            let json: Vec<Value> = nodes.iter().map(|n| n.to_json()).collect();
            data.push(("uia_count".into(), Value::Int(nodes.len() as i64)));
            data.push(("uia_tree".into(), Value::Array(json)));
        }
        None => {
            data.push(("uia_count".into(), Value::Int(0)));
            data.push((
                "uia_error".into(),
                Value::Str("UIA tree unavailable for this window".into()),
            ));
        }
    }

    // OCR words through the same capture path the `ocr` command uses.
    let cap = match capture_for_ocr(target, None, &capture_mode) {
        Ok(c) => c,
        Err(e) => {
            data.push(("capture_error".into(), Value::Str(e)));
            return Envelope::ok(command, Value::Object(data));
        }
    };
    data.push(("capture_method".into(), Value::Str(cap.method.to_string())));
    if cap.image.is_black() {
        data.push((
            "ocr_error".into(),
            Value::Str("captured frame is black".into()),
        ));
    } else if let Ok(png) = write_temp_png(&cap.image) {
        let engine_args = vec![
            "--png".to_string(),
            png.display().to_string(),
            "--origin-x".to_string(),
            cap.origin.0.to_string(),
            "--origin-y".to_string(),
            cap.origin.1.to_string(),
            "--words".to_string(),
        ];
        match run_engine(&engine_args) {
            Ok(stdout) => {
                let words = parse_words(&stdout);
                let json: Vec<Value> = words.iter().map(word_json).collect();
                data.push(("ocr_count".into(), Value::Int(words.len() as i64)));
                data.push(("ocr_words".into(), Value::Array(json)));
            }
            Err(e) => {
                data.push(("ocr_error".into(), Value::Str(e)));
            }
        }
        let _ = std::fs::remove_file(&png);
    }

    // Image, optional.
    if want_image {
        match cap.image.to_png() {
            Ok(png) => {
                data.push(("image_bytes".into(), Value::Int(png.len() as i64)));
                data.push(("image_base64".into(), Value::Str(base64_encode(&png))));
            }
            Err(e) => {
                data.push(("image_error".into(), Value::Str(e)));
            }
        }
    }

    Envelope::ok(command, Value::Object(data))
}

/// Minimal base64, shared with `shot`.
pub fn base64_encode(data: &[u8]) -> String {
    crate::shot::base64_public(data)
}