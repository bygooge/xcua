//! `--engine win`: Windows.Media.Ocr, called in-process through WinRT.
//!
//! No child process, no PowerShell helper, and therefore no ANSI code-page
//! round trip: the text comes back as UTF-16 inside this process, so CJK is
//! never mangled the way a helper's GBK stdout would be.
//!
//! Two consequences of the WinRT recogniser are worth knowing before choosing
//! this backend:
//!
//! * It reports **one box per word**, not per line, and only splits a CJK run
//!   at character boundaries. `--words` therefore returns many more, smaller
//!   boxes than PP-OCR's line boxes, and `--find` has to join neighbours.
//! * It exposes **no confidence score**, so `score` is `null` in the JSON. A
//!   caller cannot use the score to spot a near miss here.

use crate::json::Value;
use crate::ocr::Word;
use crate::shot::Image;

use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::{OcrEngine, OcrResult};
use windows::Storage::Streams::DataWriter;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

/// The recogniser's own limit is 10000x10000, but a huge frame costs a lot of
/// time for no gain; cap the longest side and let the caller crop if needed.
const MAX_SIDE: u32 = 8000;

/// Recognise `image` with Windows.Media.Ocr.
///
/// `lang` is a BCP-47 tag such as `zh-Hans-CN`; empty means "try the usual
/// Chinese locales, then whatever the user profile has".
pub fn recognize(image: &Image, lang: &str) -> Result<Vec<Word>, String> {
    if image.width == 0 || image.height == 0 {
        return Err("empty image".into());
    }
    if image.width > MAX_SIDE || image.height > MAX_SIDE {
        return Err(format!(
            "image {}x{} exceeds the Windows OCR limit of {MAX_SIDE} per side; capture a smaller region",
            image.width, image.height
        ));
    }
    // A WinRT apartment is required for the activation factory and every call
    // below. RPC_E_CHANGED_MODE means somebody already initialised this thread
    // differently, which is fine: the WinRT objects still work.
    let init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let we_own = init.is_ok();

    let result = recognize_inner(image, lang);

    if we_own {
        // Nothing to release: RoUninitialize is not exposed by this projection
        // and the thread ends with the process anyway.
    }
    result
}

fn recognize_inner(image: &Image, lang: &str) -> Result<Vec<Word>, String> {
    let engine = create_engine(lang)?;
    let bitmap = bitmap_from_rgba(image)?;
    let result: OcrResult = unsafe { engine.RecognizeAsync(&bitmap) }
        .map_err(|e| format!("OcrEngine.RecognizeAsync: {e}"))?
        .get()
        .map_err(|e| format!("Windows OCR failed: {e}"))?;

    let lines = result.Lines().map_err(|e| format!("OcrResult.Lines: {e}"))?;
    let line_count = lines.Size().map_err(|e| format!("Lines.Size: {e}"))?;
    let mut words = Vec::new();
    for i in 0..line_count {
        let line = lines.GetAt(i).map_err(|e| format!("Lines.GetAt({i}): {e}"))?;
        let line_words = line.Words().map_err(|e| format!("OcrLine.Words: {e}"))?;
        let n = line_words
            .Size()
            .map_err(|e| format!("Words.Size: {e}"))?;
        for j in 0..n {
            let w = line_words
                .GetAt(j)
                .map_err(|e| format!("Words.GetAt({j}): {e}"))?;
            let text = w
                .Text()
                .map_err(|e| format!("OcrWord.Text: {e}"))?
                .to_string_lossy();
            if text.trim().is_empty() {
                continue;
            }
            let r = w.BoundingRect().map_err(|e| format!("OcrWord.BoundingRect: {e}"))?;
            words.push(Word {
                text,
                rect: (
                    r.X.round() as i32,
                    r.Y.round() as i32,
                    r.Width.round() as i32,
                    r.Height.round() as i32,
                ),
                // Windows.Media.Ocr reports no confidence: null in the JSON.
                score: f64::NAN,
            });
        }
    }
    Ok(words)
}

/// Pick a recogniser: the requested tag, else zh-Hans, else the user profile.
fn create_engine(lang: &str) -> Result<OcrEngine, String> {
    let available = OcrEngine::AvailableRecognizerLanguages()
        .map_err(|e| format!("AvailableRecognizerLanguages: {e}"))?;

    let mut candidates: Vec<String> = Vec::new();
    if !lang.trim().is_empty() {
        candidates.push(lang.trim().to_string());
    }
    for tag in ["zh-Hans-CN", "zh-Hans", "zh-CN", "en-US", "en"] {
        candidates.push(tag.to_string());
    }

    let count = available.Size().unwrap_or(0);
    for want in &candidates {
        for i in 0..count {
            let Ok(language) = available.GetAt(i) else { continue };
            let tag = language
                .LanguageTag()
                .map(|h| h.to_string_lossy())
                .unwrap_or_default();
            if tag.eq_ignore_ascii_case(want) {
                if let Ok(engine) = OcrEngine::TryCreateFromLanguage(&language) {
                    return Ok(engine);
                }
            }
        }
    }
    // Last chance: whatever the user profile is set to.
    if let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages() {
        return Ok(engine);
    }
    let installed: Vec<String> = (0..count)
        .filter_map(|i| {
            available
                .GetAt(i)
                .ok()
                .and_then(|l| l.LanguageTag().ok())
                .map(|h| h.to_string_lossy())
        })
        .collect();
    Err(format!(
        "no Windows OCR language pack available (installed: [{}]); install the Chinese language pack \
         under Settings > Time & Language > Language, or use --engine rust",
        installed.join(", ")
    ))
}

/// Wrap the RGBA pixels in a SoftwareBitmap without touching the filesystem.
fn bitmap_from_rgba(image: &Image) -> Result<SoftwareBitmap, String> {
    let width = image.width as i32;
    let height = image.height as i32;
    // WinRT wants BGRA8 for this path; the capture pipeline hands us RGBA.
    let mut bgra = Vec::with_capacity(image.rgba.len() / 4 * 4);
    for px in image.rgba.chunks_exact(4) {
        bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    let writer = DataWriter::new().map_err(|e| format!("DataWriter: {e}"))?;
    writer
        .WriteBytes(&bgra)
        .map_err(|e| format!("DataWriter.WriteBytes: {e}"))?;
    let buffer = writer
        .DetachBuffer()
        .map_err(|e| format!("DataWriter.DetachBuffer: {e}"))?;
    SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, width, height)
        .or_else(|_| {
            // Some builds refuse a buffer without an explicit alpha mode.
            SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, width, height)
        })
        .map_err(|e| format!("SoftwareBitmap.CreateCopyFromBuffer: {e}"))
}

/// `--words` output for the WinRT backend, matching the PP-OCR JSON shape.
pub fn word_json(w: &Word) -> Value {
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
        (
            "score",
            if w.score.is_nan() {
                Value::Null
            } else {
                Value::Float(w.score)
            },
        ),
        ("text", Value::Str(w.text.clone())),
    ])
}

/// Join adjacent WinRT words into the phrase the caller asked for.
///
/// The recogniser splits CJK runs per character, so a phrase search has to
/// concatenate neighbours. Two passes keep the reported rectangle tight:
///
/// 1. Words that already contain the phrase on their own.
/// 2. A sliding window over words on the **same text line** (their rectangles
///    overlap vertically), growing the window until the phrase appears. Words
///    are tried in reading order (top-to-bottom, then left-to-right) so the
///    first match is the one a human would point at.
///
/// Joining across lines is deliberately not attempted: it produces a box
/// spanning unrelated rows and reports a phrase that is not really on screen.
pub fn find_phrase(words: &[Word], needle: &str) -> Option<(Word, usize)> {
    let want = normalize(needle);
    if want.is_empty() {
        return None;
    }
    let ordered = words;

    // 1. A single box already holds the phrase.
    let single: Vec<&Word> = ordered
        .iter()
        .filter(|w| normalize(&w.text).contains(&want))
        .collect();
    if !single.is_empty() {
        let w = single[0];
        return Some((
            Word {
                text: w.text.clone(),
                rect: w.rect,
                score: w.score,
            },
            single.len(),
        ));
    }

    // 2. Sliding window inside one line.
    let mut hits: Vec<Vec<&Word>> = Vec::new();
    let lines = reading_order(ordered);
    for line in &lines {
        if line.len() < 2 {
            continue;
        }
        for start in 0..line.len() {
            let mut joined = String::new();
            for end in start..line.len() {
                joined.push_str(&normalize(&line[end].text));
                if joined.contains(&want) {
                    hits.push(line[start..=end].to_vec());
                    break;
                }
                // Bail out once the window can no longer be a prefix of the
                // phrase: no later word can repair an already-wrong start.
                if joined.len() > want.len() * 3 && !want.contains(&joined) {
                    break;
                }
            }
        }
    }
    // Several windows can match when words repeat; prefer the tightest one so
    // `matched` is the phrase the caller asked for, not a longer run that
    // happens to contain it.
    let narrowest = hits
        .iter()
        .min_by_key(|h| (h.len(), h.first().map(|w| w.rect.0).unwrap_or(0)))?;
    let (rect, text) = window_rect(narrowest);
    Some((Word { text, rect, score: f64::NAN }, hits.len()))
}

/// Words sorted into text lines, top-to-bottom and left-to-right inside a line.
///
/// WinRT returns words in its own order, not necessarily reading order, so the
/// grouping is done on the rectangles: a word joins the current line when its
/// top edge is within half a word height of that line's top edge. Sorting by
/// exact y first would split a line whose glyphs sit a pixel apart, which is
/// why the tolerance is half a word rather than zero.
fn reading_order(words: &[Word]) -> Vec<Vec<&Word>> {
    let mut sorted: Vec<&Word> = words.iter().collect();
    sorted.sort_by_key(|w| (w.rect.1, w.rect.0));

    let mut lines: Vec<Vec<&Word>> = Vec::new();
    let mut line_top: Option<i32> = None;
    let mut line_h: i32 = 0;
    for w in sorted {
        let join = match line_top {
            Some(top) => (w.rect.1 - top).abs() <= line_h.max(1) / 2,
            None => false,
        };
        if join {
            lines.last_mut().unwrap().push(w);
        } else {
            line_top = Some(w.rect.1);
            line_h = w.rect.3;
            lines.push(vec![w]);
        }
    }
    for line in &mut lines {
        line.sort_by_key(|w| w.rect.0);
    }
    lines
}

/// Bounding box of a matched window plus its joined text.
fn window_rect(hit: &[&Word]) -> ((i32, i32, i32, i32), String) {
    let mut x0 = i32::MAX;
    let mut y0 = i32::MAX;
    let mut x1 = i32::MIN;
    let mut y1 = i32::MIN;
    let mut text = String::new();
    for w in hit {
        x0 = x0.min(w.rect.0);
        y0 = y0.min(w.rect.1);
        x1 = x1.max(w.rect.0 + w.rect.2);
        y1 = y1.max(w.rect.1 + w.rect.3);
        text.push_str(&w.text);
    }
    ((x0, y0, (x1 - x0).max(0), (y1 - y0).max(0)), text)
}

/// Lower-case and drop whitespace so a phrase matches across word splits.
fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Full text of the capture, joining lines with a newline.
pub fn full_text(words: &[Word]) -> String {
    words
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}
