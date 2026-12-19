//! pcc-ocr-rust — PP-OCR v4 (det + rec) through ONNX Runtime, the OCR backend for pcc.
//!
//! Same pipeline as the MoonBit port (removed 2026-12-18), but inference goes
//! through `ort`, the ONNX Runtime bindings — the same C++ engine the Python
//! RapidOCR uses. Measured on this machine: det 320x320 in 20 ms, rec one box in
//! 15 ms, both models load in 379 ms, where Python needs ~3 s just to import
//! onnxruntime and numpy.
//!
//! Usage (identical output format to pcc-ocr.py):
//!   pcc-ocr-rust --png <path> [--find <phrase>] [--index N] [--words]
//!                [--origin-x N] [--origin-y N]
//!                [--norm --screen-w N --screen-h N]
//!
//! --norm also prints the opensky (0–1000 normalised) point, so a caller can
//! hand the coordinates straight to opensky without converting.

use ort::session::Session;
use ort::value::Tensor;

const REC_H: usize = 48;
const REC_W: usize = 320;

/// One recognised text box, in the image's own coordinates.
struct TextBox {
    text: String,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    score: f32,
}

fn arg_value(args: &[String], name: &str) -> String {
    let mut i = 0;
    while i + 1 < args.len() {
        if args[i] == name {
            return args[i + 1].clone();
        }
        i += 1;
    }
    String::new()
}

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    let png_path = arg_value(&args, "--png");
    if png_path.is_empty() {
        println!("FAIL no --png given");
        std::process::exit(3);
    }
    let find = arg_value(&args, "--find");
    let words_only = has_flag(&args, "--words");
    let index: i32 = arg_value(&args, "--index").parse().unwrap_or(0);
    let origin_x: i32 = arg_value(&args, "--origin-x").parse().unwrap_or(0);
    let origin_y: i32 = arg_value(&args, "--origin-y").parse().unwrap_or(0);
    let want_norm = has_flag(&args, "--norm");
    let screen_w: i32 = arg_value(&args, "--screen-w").parse().unwrap_or(0);
    let screen_h: i32 = arg_value(&args, "--screen-h").parse().unwrap_or(0);

    let boxes = match run_ocr(&png_path) {
        Ok(b) => b,
        Err(e) => {
            println!("FAIL {e}");
            std::process::exit(1);
        }
    };

    if !find.is_empty() {
        let hits: Vec<&TextBox> = boxes
            .iter()
            .filter(|b| b.text.to_lowercase().contains(&find.to_lowercase()))
            .collect();
        if hits.is_empty() {
            println!(
                "FAIL no word matching '{}' (rust, {} words)",
                find,
                boxes.len()
            );
            std::process::exit(1);
        }
        if index < 0 || index as usize >= hits.len() {
            println!(
                "FAIL --index {} out of range: {} matched",
                index,
                hits.len()
            );
            std::process::exit(3);
        }
        let h = hits[index as usize];
        let cx = origin_x + h.x + h.w / 2;
        let cy = origin_y + h.y + h.h / 2;
        if want_norm && screen_w > 0 && screen_h > 0 {
            let nx = (cx as f64 * 1000.0 / screen_w as f64).round() as i64;
            let ny = (cy as f64 * 1000.0 / screen_h as f64).round() as i64;
            println!(
                "OK   '{}' at screen ({},{})  opensky ({},{})  window-relative ({},{})  rect=({},{},{},{}) score={:.3}  [{} match(es), rust]",
                h.text, cx, cy, nx, ny, h.x + h.w / 2, h.y + h.h / 2, h.x, h.y, h.w, h.h, h.score, hits.len()
            );
            return;
        }
        println!(
            "OK   '{}' at screen ({},{})  window-relative ({},{})  rect=({},{},{},{}) score={:.3}  [{} match(es), rust]",
            h.text, cx, cy, h.x + h.w / 2, h.y + h.h / 2, h.x, h.y, h.w, h.h, h.score, hits.len()
        );
        return;
    }

    println!("engine: rust   words: {}", boxes.len());
    if words_only {
        // score lets a caller spot a near miss ("微信支付" for "微信") and
        // decide to re-OCR a smaller region instead of giving up.
        for b in &boxes {
            println!("  ({},{},{},{}) {:.3} {}", b.x, b.y, b.w, b.h, b.score, b.text);
        }
    }
    let texts: Vec<&str> = boxes.iter().map(|b| b.text.as_str()).collect();
    println!("{}", texts.join(" "));
}

/// The models live next to the workspace venv's onnxruntime package.
fn model_dir() -> String {
    // Allow an override so the backend is not tied to one machine layout.
    if let Ok(d) = std::env::var("PCC_OCR_MODELS") {
        if !d.is_empty() {
            return d;
        }
    }
    // No hard-coded machine path: look for a models directory next to this
    // executable, then fall back to an explicit override only.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let local = dir.join("ocr-models");
            if local.is_dir() {
                return local.to_string_lossy().to_string();
            }
        }
    }
    String::new()
}

/// The rec model's character table: RapidOCR keeps it in the ONNX metadata,
/// which `ort` does not expose, so pcc writes it once to a sidecar file.
fn rec_chars() -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let path = char_table_path();
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read character table {path}: {e}"))?;
    Ok(text
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

fn char_table_path() -> String {
    if let Ok(p) = std::env::var("PCC_OCR_KEYS") {
        if !p.is_empty() {
            return p;
        }
    }
    // Prefer the copy that sits next to this executable (out/).
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join("ppocr_keys.txt");
            if p.exists() {
                return p.to_string_lossy().to_string();
            }
        }
    }
    // Last resort: a ppocr_keys.txt beside the current directory.
    std::env::current_dir()
        .map(|d| d.join("ppocr_keys.txt").to_string_lossy().to_string())
        .unwrap_or_else(|_| "ppocr_keys.txt".to_string())
}

/// RGBA image decoded from the PNG.
struct Image {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

fn read_png(path: &str) -> Result<Image, Box<dyn std::error::Error>> {
    let file = std::fs::File::open(path)?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf)?;
    let bytes = &buf[..info.buffer_size()];

    // Normalise whatever the PNG stored into RGBA8.
    let mut rgba = Vec::with_capacity(info.width as usize * info.height as usize * 4);
    match info.color_type {
        png::ColorType::Rgba => rgba.extend_from_slice(bytes),
        png::ColorType::Rgb => {
            for px in bytes.chunks_exact(3) {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        png::ColorType::Grayscale => {
            for &g in bytes {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for px in bytes.chunks_exact(2) {
                rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        other => return Err(format!("unsupported PNG colour type {other:?}").into()),
    }

    Ok(Image {
        width: info.width as usize,
        height: info.height as usize,
        rgba,
    })
}

fn run_ocr(png: &str) -> Result<Vec<TextBox>, Box<dyn std::error::Error>> {
    let img = read_png(png)?;
    let dir = model_dir();
    if dir.is_empty() {
        return Err("OCR models not found. Set PCC_OCR_MODELS to the directory holding ch_PP-OCRv4_*.onnx, or place an ocr-models folder next to this executable.".into());
    }
    let env = ort::environment::init().build()?;

    let mut det = {
        let mut b = Session::builder(&env)?;
        b.commit_from_file(format!(r"{dir}\ch_PP-OCRv4_det_infer.onnx"))?
    };
    let mut rec = {
        let mut b = Session::builder(&env)?;
        b.commit_from_file(format!(r"{dir}\ch_PP-OCRv4_rec_infer.onnx"))?
    };

    let boxes = detect(&img, &mut det)?;
    let chars = rec_chars()?;
    let mut out = Vec::new();
    for b in boxes {
        let (text, score) = recognise(&img, &b, &mut rec, &chars)?;
        // RapidOCR drops results under its text_score (0.5).
        if !text.is_empty() && score >= 0.5 {
            out.push(TextBox { text, ..b });
        }
    }
    Ok(out)
}

/// Run the det model: scale the image to a multiple of 32 (limit_side_len 736,
/// limit_type min), normalise the way RapidOCR does, then read the probability
/// map and turn connected components into boxes.
fn detect(img: &Image, det: &mut Session) -> Result<Vec<TextBox>, Box<dyn std::error::Error>> {
    let (rw, rh) = det_dims(img.width, img.height);
    let plane = rw * rh;
    let mut data = vec![0.0f32; 3 * plane];
    let f255: f32 = 255.0;
    for y in 0..rh {
        let sy = y * img.height / rh;
        for x in 0..rw {
            let sx = x * img.width / rw;
            let i = (sy * img.width + sx) * 4;
            data[y * rw + x] = (img.rgba[i] as f32 / f255 - 0.5) / 0.5;
            data[plane + y * rw + x] = (img.rgba[i + 1] as f32 / f255 - 0.5) / 0.5;
            data[2 * plane + y * rw + x] = (img.rgba[i + 2] as f32 / f255 - 0.5) / 0.5;
        }
    }

    let input = Tensor::from_array(([1usize, 3, rh, rw], data))?;
    let out = det.run(ort::inputs!["x" => &input])?;
    // The single output is the probability map [1,1,rh,rw].
    let first = out.values().next().ok_or("model returned no output")?;
    let (shape, view) = first.try_extract_tensor::<f32>()?;
    let _ = shape;
    // The map is [1,1,rh,rw] flattened; keep it as f32 for the component pass.
    let prob: Vec<f32> = view.to_vec();

    Ok(boxes_from_map(
        &prob,
        rw,
        rh,
        img.width as f64 / rw as f64,
        img.height as f64 / rh as f64,
    ))
}

/// det 输入尺寸：limit_side_len 736、limit_type min，取 32 的倍数。
fn det_dims(w: usize, h: usize) -> (usize, usize) {
    let limit = 736.0f64;
    let ratio = if w < h {
        limit / w as f64
    } else {
        limit / h as f64
    };
    let mut rw = (w as f64 * ratio).round() as usize;
    let mut rh = (h as f64 * ratio).round() as usize;
    rw = rw.div_ceil(32) * 32;
    rh = rh.div_ceil(32) * 32;
    (rw.clamp(32, 4096), rh.clamp(32, 4096))
}

/// Connected components over the probability map, then DB unclip.
fn boxes_from_map(prob: &[f32], rw: usize, rh: usize, sx: f64, sy: f64) -> Vec<TextBox> {
    let thresh = 0.3f32;
    let box_thresh = 0.5f32;
    let n = rw * rh;
    let mut seen = vec![false; n];
    let mut out = Vec::new();
    let mut stack: Vec<usize> = Vec::new();

    for start in 0..n {
        if seen[start] || prob[start] < thresh {
            continue;
        }
        seen[start] = true;
        stack.clear();
        stack.push(start);
        let (mut minx, mut maxx) = (rw, 0usize);
        let (mut miny, mut maxy) = (rh, 0usize);
        let mut sum = 0.0f64;
        let mut cnt = 0usize;

        while let Some(cur) = stack.pop() {
            let cx = cur % rw;
            let cy = cur / rw;
            minx = minx.min(cx);
            maxx = maxx.max(cx);
            miny = miny.min(cy);
            maxy = maxy.max(cy);
            sum += prob[cur] as f64;
            cnt += 1;
            let mut push = |nb: usize| {
                if !seen[nb] && prob[nb] >= thresh {
                    seen[nb] = true;
                    stack.push(nb);
                }
            };
            if cx > 0 {
                push(cur - 1);
            }
            if cx + 1 < rw {
                push(cur + 1);
            }
            if cy > 0 {
                push(cur - rw);
            }
            if cy + 1 < rh {
                push(cur + rw);
            }
        }

        let mean = sum / cnt as f64;
        let bw = maxx - minx + 1;
        let bh = maxy - miny + 1;
        if mean < box_thresh as f64 || bw < 3 || bh < 3 {
            continue;
        }
        if bw.max(bh) < 6 {
            continue;
        }

        // Skip glyph-sized specks (both sides small). RapidOCR discards these
        // earlier via its polygon-interior scoring; matching the effective
        // result keeps the output aligned with the Python backend.
        if bw < 18 && bh < 18 {
            continue;
        }

        // DB unclip: distance = area * ratio / perimeter (RapidOCR uses 1.6).
        let ratio = 1.6f64;
        let area = (bw * bh) as f64;
        let perimeter = 2.0 * (bw as f64 + bh as f64);
        let du = (area * ratio / perimeter).max(1.0) as usize;

        let x0 = minx.saturating_sub(du);
        let y0 = miny.saturating_sub(du);
        let x1 = (maxx + du).min(rw - 1);
        let y1 = (maxy + du).min(rh - 1);

        out.push(TextBox {
            text: String::new(),
            x: (x0 as f64 * sx) as i32,
            y: (y0 as f64 * sy) as i32,
            w: ((x1 - x0 + 1) as f64 * sx) as i32,
            h: ((y1 - y0 + 1) as f64 * sy) as i32,
            score: mean as f32,
        });
    }

    out.sort_by(|a, b| a.y.cmp(&b.y).then(a.x.cmp(&b.x)));
    out
}

/// Crop one box, resize it to 48x320 with bilinear interpolation (cv2's
/// INTER_LINEAR), normalise, run the rec model and CTC-greedy decode.
fn recognise(
    img: &Image,
    b: &TextBox,
    rec: &mut Session,
    chars: &[String],
) -> Result<(String, f32), Box<dyn std::error::Error>> {
    let plane = REC_H * REC_W;
    let mut buf = vec![0.0f32; 3 * plane];

    let x0 = b.x.max(0) as usize;
    let y0 = b.y.max(0) as usize;
    let bw = (b.w.max(0) as usize).min(img.width.saturating_sub(x0));
    let bh = (b.h.max(0) as usize).min(img.height.saturating_sub(y0));

    if bw == 0 || bh == 0 {
        let input = Tensor::from_array(([1usize, 3, REC_H, REC_W], buf))?;
        let out = rec.run(ort::inputs!["x" => &input])?;
        return ctc_greedy(&out, chars);
    }

    // RapidOCR: img_width = int(img_height * max_wh_ratio), max_wh_ratio = 320/48.
    let ratio = bw as f64 / bh as f64;
    let rw = ((REC_H as f64) * ratio).ceil().min(REC_W as f64).max(1.0) as usize;

    let fx = bw as f64 / rw as f64;
    let fy = bh as f64 / REC_H as f64;
    let f255 = 255.0f32;

    for y in 0..REC_H {
        let sy = ((y as f64 + 0.5) * fy - 0.5).max(0.0);
        let y1 = sy.floor() as usize;
        let y2 = (y1 + 1).min(bh - 1);
        let wy1 = (sy - y1 as f64) as f32;
        let w_y1 = 1.0 - wy1;

        for x in 0..rw {
            let sx = ((x as f64 + 0.5) * fx - 0.5).max(0.0);
            let x1 = sx.floor() as usize;
            let x2 = (x1 + 1).min(bw - 1);
            let wx1 = (sx - x1 as f64) as f32;
            let w_x1 = 1.0 - wx1;

            for ch in 0..3 {
                let p11 = img.rgba[((y0 + y1) * img.width + x0 + x1) * 4 + ch] as f32;
                let p12 = img.rgba[((y0 + y1) * img.width + x0 + x2) * 4 + ch] as f32;
                let p21 = img.rgba[((y0 + y2) * img.width + x0 + x1) * 4 + ch] as f32;
                let p22 = img.rgba[((y0 + y2) * img.width + x0 + x2) * 4 + ch] as f32;
                let top = p11 * w_x1 + p12 * wx1;
                let bot = p21 * w_x1 + p22 * wx1;
                let v = top * w_y1 + bot * wy1;
                buf[ch * plane + y * REC_W + x] = (v / f255 - 0.5) / 0.5;
            }
        }
    }

    let input = Tensor::from_array(([1usize, 3, REC_H, REC_W], buf))?;
    let out = rec.run(ort::inputs!["x" => &input])?;
    ctc_greedy(&out, chars)
}

/// CTC greedy decode: argmax per step, collapse repeats, drop blank (index 0).
fn ctc_greedy(
    out: &ort::session::SessionOutputs<'_>,
    chars: &[String],
) -> Result<(String, f32), Box<dyn std::error::Error>> {
    let first = out.values().next().ok_or("model returned no output")?;
    let (shape, view) = first.try_extract_tensor::<f32>()?;
    let steps = shape[1] as usize;
    let classes = shape[2] as usize;
    let data: Vec<f32> = view.to_vec();

    let mut text = String::new();
    let mut prev: i32 = -1;
    let mut sum = 0.0f64;
    let mut count = 0usize;
    for i in 0..steps {
        let base = i * classes;
        let mut best = 0usize;
        let mut best_v = data[base];
        for c in 1..classes {
            let v = data[base + c];
            if v > best_v {
                best_v = v;
                best = c;
            }
        }
        if best != 0 && best as i32 != prev {
            if let Some(s) = chars.get(best - 1) {
                text.push_str(s);
            }
            sum += best_v as f64;
            count += 1;
        }
        prev = best as i32;
    }
    let score = if count > 0 { (sum / count as f64) as f32 } else { 0.0 };
    Ok((text, score))
}
