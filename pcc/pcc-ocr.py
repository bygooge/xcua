"""pcc-ocr.py — OCR backend for pcc using RapidOCR (PP-OCR ONNX).

Why this exists: the OS recogniser (Windows.Media.Ocr) reads Chinese one
character at a time on this machine ("此 脑" for 此电脑, and 微信 not at all).
RapidOCR keeps whole CJK words together and is far more accurate:

    Windows OCR        RapidOCR
    此 脑              此电脑       (1.000)
    (no match)         微信         (1.000)
    回站               回收站       (1.000)
    浙政訂             浙政钉       (1.000)

Called by pcc.exe; not meant to be run by hand. pcc does the capture
(PrintWindow, so a covered window still works) and hands over a PNG path.

Usage:
    python pcc-ocr.py --png <path> [--find <phrase>] [--index N] [--words]
                      [--origin-x N --origin-y N] [--engine auto|rapid|win]
"""

import argparse
import json
import os
import subprocess
import sys


def emit_fail(msg):
    print(f"FAIL {msg}")
    sys.exit(1)


def box_of(item):
    """Normalise one RapidOCR result to (text, x, y, w, h, score)."""
    box, text, score = item
    xs = [p[0] for p in box]
    ys = [p[1] for p in box]
    x, y = int(min(xs)), int(min(ys))
    w, h = int(max(xs) - x), int(max(ys) - y)
    return text, x, y, w, h, float(score)


def run_rapid(png):
    try:
        from rapidocr_onnxruntime import RapidOCR
    except Exception as exc:
        raise RuntimeError(f"rapidocr not importable: {exc}")

    engine = RapidOCR()
    result, _elapse = engine(png)
    words = []
    for item in result or []:
        text, x, y, w, h, score = box_of(item)
        if text.strip():
            words.append({"text": text, "x": x, "y": y, "w": w, "h": h, "score": score})
    return words, "rapidocr"


def run_windows(png):
    """Fall back to the OS recogniser through PowerShell 5.1."""
    here = os.path.dirname(os.path.abspath(__file__))
    script = os.path.join(here, "pcc-ocr.ps1")
    if not os.path.exists(script):
        raise RuntimeError("pcc-ocr.ps1 not found next to pcc-ocr.py")
    out = subprocess.run(
        ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
         "-File", script, "-Png", png, "-Words"],
        capture_output=True, text=True, encoding="utf-8", errors="replace",
    )
    words = []
    for line in out.stdout.splitlines():
        line = line.strip()
        # Format written by pcc-ocr.ps1: "  (x,y,w,h) text"
        if not line.startswith("(") or ")" not in line:
            continue
        head, text = line.split(")", 1)
        try:
            x, y, w, h = (int(v) for v in head.strip("( ").split(","))
        except ValueError:
            continue
        words.append({"text": text.strip(), "x": x, "y": y, "w": w, "h": h, "score": 0.0})
    return words, "windows"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--png", required=True)
    ap.add_argument("--find", default="")
    ap.add_argument("--index", type=int, default=0)
    ap.add_argument("--words", action="store_true")
    ap.add_argument("--origin-x", type=int, default=0)
    ap.add_argument("--origin-y", type=int, default=0)
    ap.add_argument("--engine", default="auto", choices=["auto", "rapid", "win"])
    args = ap.parse_args()

    if not os.path.exists(args.png):
        emit_fail(f"no such png: {args.png}")

    engine_used = ""
    words = []
    errors = []

    order = ["rapid", "win"] if args.engine == "auto" else [args.engine]
    for name in order:
        try:
            words, engine_used = (run_rapid if name == "rapid" else run_windows)(args.png)
            if words:
                break
        except Exception as exc:
            errors.append(f"{name}: {exc}")

    if not words:
        emit_fail("; ".join(errors) or "no text recognised")

    # --- report -------------------------------------------------------------
    if args.find:
        needle = args.find
        hits = [w for w in words if needle.lower() in w["text"].lower()]
        if not hits:
            # Same-line joining is unnecessary here: RapidOCR keeps phrases whole.
            # Only try a looser containment over concatenated neighbours.
            for i, w in enumerate(words):
                acc, x, y, right, bottom = w["text"], w["x"], w["y"], w["x"] + w["w"], w["y"] + w["h"]
                for nxt in words[i + 1:i + 4]:
                    acc += nxt["text"]
                    right = max(right, nxt["x"] + nxt["w"])
                    bottom = max(bottom, nxt["y"] + nxt["h"])
                    if needle.lower() in acc.lower():
                        hits = [{"text": acc, "x": x, "y": y, "w": right - x, "h": bottom - y, "score": 0.0}]
                        break
                if hits:
                    break

        if not hits:
            emit_fail(f"no word matching '{needle}' ({engine_used}, {len(words)} words)")

        if args.index < 0 or args.index >= len(hits):
            emit_fail(f"--index {args.index} out of range: {len(hits)} word(s) matched '{needle}'")

        h = hits[args.index]
        cx = args.origin_x + h["x"] + h["w"] // 2
        cy = args.origin_y + h["y"] + h["h"] // 2
        score = f" score={h['score']:.3f}" if h.get("score") else ""
        print(f"OK   '{h['text']}' at screen ({cx},{cy})  "
              f"window-relative ({h['x'] + h['w'] // 2},{h['y'] + h['h'] // 2})  "
              f"rect=({h['x']},{h['y']},{h['w']},{h['h']}){score}  "
              f"[{len(hits)} match(es), {engine_used}]")
        return

    print(f"engine: {engine_used}   words: {len(words)}")
    if args.words:
        for w in words:
            print(f"  ({w['x']},{w['y']},{w['w']},{w['h']}) {w['text']}")
    print(" ".join(w["text"] for w in words))


if __name__ == "__main__":
    main()
