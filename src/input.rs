//! Input commands: mouse, keyboard, drag, scroll, paste, and window state.
//!
//! Two delivery paths exist, and both must work:
//!
//! * **PostMessage** (default) — posts window messages to the focus recipient
//!   without taking focus. Survives input-injection filtering, but the window
//!   must not need real input, and posted messages never repaint (callers use
//!   `redraw` for that) and never synthesize a WinForms/WPF double-click.
//! * **SendInput** (`--input sendinput`) — genuine injected input. Needed for
//!   self-drawn and Chromium windows that ignore posted messages. Requires the
//!   target foreground, so the window is activated first.
//!
//! `sent:true` from the PostMessage path only means the call succeeded; the
//! message may still be dropped by the target. Callers verify with `ocr`/`shot`.

use crate::json::{Envelope, Value};
use crate::native;
use crate::observe::{self, Target};
use std::time::Duration;
use windows::Win32::Foundation::HWND;

/// Default gap after each posted message: posted messages only queue, and the
/// target processes them asynchronously, so a small gap keeps ordering intact.
const DEFAULT_HOLD_MS: u32 = 50;

fn hold_of(args: &[String]) -> u32 {
    observe::opt_i64(args, "hold").map(|v| v.max(0) as u32).unwrap_or(DEFAULT_HOLD_MS)
}

fn use_sendinput(args: &[String]) -> bool {
    observe::opt_str(args, "input")
        .map(|v| v.eq_ignore_ascii_case("sendinput"))
        .unwrap_or(false)
}

fn descend_of(args: &[String]) -> bool {
    !observe::has_flag(args, "no-descend")
}

/// Bring a window forward before injecting real input: SendInput lands wherever
/// the pointer is, so the window must be front first.
fn activate_for_injection(handle: HWND) {
    let _ = native::set_foreground(handle);
    std::thread::sleep(Duration::from_millis(60));
}

/// Convert a screen point to the recipient's client space and reject values
/// that do not fit the 16-bit fields of a mouse message.
///
/// `WM_*BUTTON*` / `WM_MOUSEMOVE` pack x and y as signed shorts, so anything
/// wider is silently truncated and lands on the wrong pixel. Every posting
/// path (click, move, drag, scroll) must call this instead of casting.
fn client_point(recipient: HWND, x: i32, y: i32) -> Result<(i32, i32), &'static str> {
    let (cx, cy) = native::screen_to_client(recipient, x, y).unwrap_or((x, y));
    if !(i16::MIN as i32..=i16::MAX as i32).contains(&cx)
        || !(i16::MIN as i32..=i16::MAX as i32).contains(&cy)
    {
        return Err("point exceeds window message range");
    }
    Ok((cx, cy))
}

fn resolve(target: &Target, command: &str) -> Result<HWND, Envelope> {
    match target.handle() {
        Some(h) => {
            // A caller-supplied --hwnd may name a window that has since closed.
            // Without this check every command happily reports success for a
            // handle that no longer exists.
            if !native::is_window(h) {
                return Err(Envelope::not_found(
                    command,
                    format!("no window with hwnd {}", h.0 as i64),
                ));
            }
            Ok(h)
        }
        None => {
            if let Some(t) = &target.title {
                Err(Envelope::not_found(
                    command,
                    format!("no visible window matching '{t}'"),
                ))
            } else {
                Err(Envelope::usage(command, "need --title or --hwnd"))
            }
        }
    }
}

/// A virtual-key code must fit the 256-entry keyboard-state array: the posted
/// path writes `state[vk]` directly, so anything outside 0..=255 would panic
/// (and with `panic = "abort"` that means a silent exit code 127).
fn parse_vk(text: &str, flag: &str) -> Result<u16, String> {
    let value: i64 = text
        .trim()
        .parse()
        .map_err(|_| format!("bad {flag} '{text}', expected a number"))?;
    if !(0..=255).contains(&value) {
        return Err(format!("{flag} {value} out of range, expected 0-255"));
    }
    Ok(value as u16)
}

/// Post one key down/up pair to the window's focus recipient.
fn post_key(handle: HWND, vk: u16, extended: bool, down: bool, hold_ms: u32) -> bool {
    let thread = native::thread_id(handle);
    let self_thread = unsafe { native::GetCurrentThreadId() };
    if !native::attach_thread_input(self_thread, thread, true) {
        return false;
    }
    let result = (|| {
        let recipient = native::focus_recipient(handle, thread);
        let hkl = native::keyboard_layout(native::thread_id(recipient));
        let scan = native::map_virtual_key_ex(vk as u32, 4, hkl);

        let mut lparam: u32 = 1 | ((scan & 0xFF) << 16);
        if extended || (scan & 0xFF00) == 0xE000 {
            lparam |= 1 << 24;
        }
        if !down {
            lparam |= (1 << 30) | (1 << 31);
        }

        // Posted messages carry no keyboard-state snapshot: set it manually so
        // the target sees modifiers as held.
        if let Some(mut state) = native::get_keyboard_state() {
            state[vk as usize] = if down { 0x80 } else { 0 };
            native::set_keyboard_state(&state);
        }

        let msg = if down { native::WM_KEYDOWN } else { native::WM_KEYUP };
        let ok = native::post(recipient, msg, vk as usize, lparam as i32 as isize);
        std::thread::sleep(Duration::from_millis(hold_ms as u64));
        ok
    })();
    native::attach_thread_input(self_thread, thread, false);
    result
}

pub fn click(target: &Target, args: &[String]) -> Envelope {
        let command = "click";
    let handle = match resolve(target, command) {
        Ok(h) => h,
        Err(e) => return e,
    };
    let (x, y) = match (observe::opt_i64(args, "x"), observe::opt_i64(args, "y")) {
        (Some(x), Some(y)) => (x as i32, y as i32),
        _ => return Envelope::usage(command, "need --x and --y"),
    };
    let button = observe::opt_str(args, "button").unwrap_or_else(|| "left".into());
    if !matches!(button.to_lowercase().as_str(), "left" | "right" | "middle") {
        return Envelope::usage(
            command,
            format!("--button must be left|right|middle, got '{button}'"),
        );
    }
    let count = observe::opt_i64(args, "count").unwrap_or(1).max(1) as u32;

    if use_sendinput(args) {
        activate_for_injection(handle);
        if native::sendinput_click(x, y, &button, count) {
            return Envelope::ok(
                command,
                Value::obj(vec![
                    ("sent", Value::Bool(true)),
                    ("button", Value::Str(button.clone())),
                    ("count", Value::Int(count as i64)),
                    ("x", Value::Int(x as i64)),
                    ("y", Value::Int(y as i64)),
                    ("input", Value::Str("sendinput".into())),
                ]),
            );
        }
        return Envelope::fail(command, "SendInput dropped one or more events (filter?)");
    }

    // PostMessage path: descend to the deepest child under the point by default.
    let recipient = if descend_of(args) {
        native::deepest_child(handle, x, y)
    } else {
        handle
    };
    let (cx, cy) = match client_point(recipient, x, y) {
        Ok(p) => p,
        Err(e) => return Envelope::usage(command, e),
    };
    let lparam = ((cy as u16 as u32) << 16) | (cx as u16 as u32);
    let (down, up, mask) = match button.to_lowercase().as_str() {
        "right" => (native::WM_RBUTTONDOWN, native::WM_RBUTTONUP, native::MK_RBUTTON),
        "middle" => (native::WM_MBUTTONDOWN, native::WM_MBUTTONUP, native::MK_MBUTTON),
        _ => (native::WM_LBUTTONDOWN, native::WM_LBUTTONUP, native::MK_LBUTTON),
    };
    let dbl = match down {
        native::WM_LBUTTONDOWN => native::WM_LBUTTONDBLCLK,
        native::WM_RBUTTONDOWN => native::WM_RBUTTONDBLCLK,
        _ => native::WM_MBUTTONDBLCLK,
    };
    let hold = hold_of(args);

    native::post(recipient, native::WM_MOUSEMOVE, 0, lparam as i32 as isize);
    std::thread::sleep(Duration::from_millis(hold as u64));
    for i in 0..count {
        let press = if i == 1 { dbl } else { down };
        native::post(recipient, press, mask as usize, lparam as i32 as isize);
        std::thread::sleep(Duration::from_millis(hold as u64));
        native::post(recipient, up, 0, lparam as i32 as isize);
        std::thread::sleep(Duration::from_millis(hold as u64));
    }
    Envelope::ok(
        command,
        Value::obj(vec![
            ("sent", Value::Bool(true)),
            ("button", Value::Str(button.clone())),
            ("count", Value::Int(count as i64)),
            ("x", Value::Int(x as i64)),
            ("y", Value::Int(y as i64)),
            ("recipient", Value::Int(recipient.0 as i64)),
            ("input", Value::Str("postmessage".into())),
            ("detail", Value::Str(format!(
                "clicked {button} x{count} at ({x},{y})"
            ))),
        ]),
    )
}

pub fn move_(target: &Target, args: &[String]) -> Envelope {
    let command = "move";
    let handle = match resolve(target, command) {
        Ok(h) => h,
        Err(e) => return e,
    };
    let (x, y) = match (observe::opt_i64(args, "x"), observe::opt_i64(args, "y")) {
        (Some(x), Some(y)) => (x as i32, y as i32),
        _ => return Envelope::usage(command, "need --x and --y"),
    };
    if use_sendinput(args) {
        if native::sendinput_move(x, y) {
            return Envelope::ok(
                command,
                Value::obj(vec![
                    ("sent", Value::Bool(true)),
                    ("x", Value::Int(x as i64)),
                    ("y", Value::Int(y as i64)),
                    ("input", Value::Str("sendinput".into())),
                ]),
            );
        }
        return Envelope::fail(command, "SendInput dropped the move event");
    }
    let recipient = if descend_of(args) {
        native::deepest_child(handle, x, y)
    } else {
        handle
    };
    let (cx, cy) = match client_point(recipient, x, y) {
        Ok(p) => p,
        Err(e) => return Envelope::usage(command, e),
    };
    let lparam = ((cy as u16 as u32) << 16) | (cx as u16 as u32);
    let ok = native::post(recipient, native::WM_MOUSEMOVE, 0, lparam as i32 as isize);
    if ok {
        Envelope::ok(
            command,
            Value::obj(vec![
                ("sent", Value::Bool(true)),
                ("x", Value::Int(x as i64)),
                ("y", Value::Int(y as i64)),
                ("recipient", Value::Int(recipient.0 as i64)),
                ("input", Value::Str("postmessage".into())),
            ]),
        )
    } else {
        Envelope::fail(command, "PostMessage returned false")
    }
}

pub fn type_text(target: &Target, args: &[String]) -> Envelope {
    let command = "type";
    let handle = match resolve(target, command) {
        Ok(h) => h,
        Err(e) => return e,
    };
    let text = match observe::opt_str(args, "text") {
        Some(t) => t,
        None => return Envelope::usage(command, "need --text"),
    };
    if text.contains('\0') {
        return Envelope::usage(command, "text cannot contain NUL");
    }
    if use_sendinput(args) {
        activate_for_injection(handle);
        if native::sendinput_type_text(&text) {
            return Envelope::ok(
                command,
                Value::obj(vec![
                    ("sent", Value::Bool(true)),
                    ("chars", Value::Int(text.chars().count() as i64)),
                    ("input", Value::Str("sendinput".into())),
                ]),
            );
        }
        return Envelope::fail(command, "SendInput dropped one or more events (filter?)");
    }
    // PostMessage: WM_CHAR per UTF-16 code unit to the focus recipient.
    let thread = native::thread_id(handle);
    let self_thread = unsafe { native::GetCurrentThreadId() };
    if !native::attach_thread_input(self_thread, thread, true) {
        return Envelope::fail(command, "AttachThreadInput failed");
    }
    let result = (|| {
        let recipient = native::focus_recipient(handle, thread);
        let interval = observe::opt_i64(args, "interval").unwrap_or(0).max(0) as u64;
        let units: Vec<u16> = text.encode_utf16().collect();
        for (i, ch) in units.iter().enumerate() {
            if !native::post(recipient, native::WM_CHAR, *ch as usize, 1) {
                return Err(format!(
                    "PostMessage(WM_CHAR) returned false at index {i}"
                ));
            }
            if interval > 0 {
                std::thread::sleep(Duration::from_millis(interval * 2));
            }
        }
        Ok(())
    })();
    native::attach_thread_input(self_thread, thread, false);
    match result {
        Ok(()) => Envelope::ok(
            command,
            Value::obj(vec![
                ("sent", Value::Bool(true)),
                ("chars", Value::Int(text.encode_utf16().count() as i64)),
                ("input", Value::Str("postmessage".into())),
                ("detail", Value::Str(format!("typed {} char(s)", text.chars().count()))),
            ]),
        ),
        Err(e) => Envelope::fail(command, e),
    }
}

pub fn key(target: &Target, args: &[String]) -> Envelope {
    let command = "key";
    let handle = match resolve(target, command) {
        Ok(h) => h,
        Err(e) => return e,
    };
    let vk = match observe::opt_str(args, "vk") {
        Some(text) => match parse_vk(&text, "--vk") {
            Ok(v) => v,
            Err(e) => return Envelope::usage(command, e),
        },
        None => return Envelope::usage(command, "need --vk"),
    };
    let up = observe::has_flag(args, "up");
    let extended = observe::has_flag(args, "extended");

    if use_sendinput(args) {
        activate_for_injection(handle);
        // A single key is a chord with no modifiers; injection always sends a
        // balanced down/up pair, so --up is not meaningful here.
        if native::sendinput_chord(vk, &[], extended) {
            return Envelope::ok(
                command,
                Value::obj(vec![
                    ("sent", Value::Bool(true)),
                    ("vk", Value::Int(vk as i64)),
                    ("input", Value::Str("sendinput".into())),
                ]),
            );
        }
        return Envelope::fail(command, "SendInput dropped one or more events (filter?)");
    }
    let ok = post_key(handle, vk, extended, !up, hold_of(args));
    if ok {
        Envelope::ok(
            command,
            Value::obj(vec![
                ("sent", Value::Bool(true)),
                ("vk", Value::Int(vk as i64)),
                ("up", Value::Bool(up)),
                ("input", Value::Str("postmessage".into())),
                ("detail", Value::Str("posted".into())),
            ]),
        )
    } else {
        Envelope::fail(command, "PostMessage returned false")
    }
}

fn parse_mods(text: &str) -> Result<Vec<u16>, String> {
    let mut out = Vec::new();
    for part in text.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        match part.parse::<i64>() {
            Ok(v) if (0..=255).contains(&v) => out.push(v as u16),
            Ok(v) => return Err(format!("modifier {v} out of range, expected 0-255")),
            Err(_) => return Err(format!("bad modifier '{part}', expected a number")),
        }
    }
    Ok(out)
}

/// Chord handling notes.
///
/// `--input sendinput` is the reliable path for chords: real injection carries
/// the modifier state inside each event, so `Ctrl+A`, `Ctrl+C` and friends land
/// exactly as pressed. It needs the target foreground, which this command sets
/// up itself.
///
/// The default PostMessage path has a real, measured limitation: a posted key
/// event carries no modifier snapshot, and the target thread's own keyboard
/// state cannot be written from here (`SetKeyboardState` only affects the
/// calling thread). On Win11 Notepad that makes `Ctrl+A` arrive as a literal
/// "a" and `Ctrl+C` as "c". Posting is still the right choice for plain text,
/// single keys and windows that ignore injection, but a chord that must be
/// interpreted as a shortcut should use `--input sendinput`. `paste` uses
/// injection for exactly this reason.
pub fn chord(target: &Target, args: &[String]) -> Envelope {
    let command = "chord";
    let handle = match resolve(target, command) {
        Ok(h) => h,
        Err(e) => return e,
    };
    let vk = match observe::opt_str(args, "vk") {
        Some(text) => match parse_vk(&text, "--vk") {
            Ok(v) => v,
            Err(e) => return Envelope::usage(command, e),
        },
        None => return Envelope::usage(command, "need --vk"),
    };
    let mods_text = match observe::opt_str(args, "mods") {
        Some(m) => m,
        None => return Envelope::usage(command, "need --mods"),
    };
    let mods = match parse_mods(&mods_text) {
        Ok(m) => m,
        Err(e) => return Envelope::usage(command, e),
    };
    let extended = observe::has_flag(args, "extended");

    if use_sendinput(args) {
        activate_for_injection(handle);
        if native::sendinput_chord(vk, &mods, extended) {
            return Envelope::ok(
                command,
                Value::obj(vec![
                    ("sent", Value::Bool(true)),
                    ("vk", Value::Int(vk as i64)),
                    ("mods", Value::arr(mods.iter().map(|m| Value::Int(*m as i64)))),
                    ("input", Value::Str("sendinput".into())),
                ]),
            );
        }
        return Envelope::fail(command, "SendInput dropped one or more events (filter?)");
    }

    // PostMessage chord: modifiers down, base down/up, modifiers up.
    let thread = native::thread_id(handle);
    let self_thread = unsafe { native::GetCurrentThreadId() };
    if !native::attach_thread_input(self_thread, thread, true) {
        return Envelope::fail(command, "AttachThreadInput failed");
    }
    let hold = hold_of(args);
    let result: Result<(), String> = (|| {
        let recipient = native::focus_recipient(handle, thread);
        let hkl = native::keyboard_layout(native::thread_id(recipient));
        let mut state = native::get_keyboard_state().unwrap_or([0u8; 256]);

        // Alt uses the WM_SYS* family; the other modifiers use WM_KEY*.
        let msg_of = |vk: u16, down: bool| -> u32 {
            if vk == 0x12 || vk == 0xA4 || vk == 0xA5 {
                if down {
                    native::WM_SYSKEYDOWN
                } else {
                    native::WM_SYSKEYUP
                }
            } else if down {
                native::WM_KEYDOWN
            } else {
                native::WM_KEYUP
            }
        };

        // The scan code decides left/right and extended-key bits, so build it
        // from the target thread's layout rather than from this one.
        let param = |vk: u16, down: bool| -> u32 {
            let scan = native::map_virtual_key_ex(vk as u32, 4, hkl);
            let mut lp = 1 | ((scan & 0xFF) << 16);
            if extended || (scan & 0xFF00) == 0xE000 {
                lp |= 1 << 24;
            }
            if !down {
                lp |= (1 << 30) | (1 << 31);
            }
            lp
        };

        // A posted key press carries no modifier snapshot, so the state is set
        // on this thread before every post. It cannot help a target in another
        // thread, which is why `Ctrl+A` can degrade to a literal "a"; see the
        // note above the function.
        for m in &mods {
            state[*m as usize] = 0x80;
            native::set_keyboard_state(&state);
            native::post(recipient, msg_of(*m, true), *m as usize, param(*m, true) as i32 as isize);
            std::thread::sleep(Duration::from_millis(hold as u64));
        }
        state[vk as usize] = 0x80;
        native::set_keyboard_state(&state);
        native::post(recipient, msg_of(vk, true), vk as usize, param(vk, true) as i32 as isize);
        std::thread::sleep(Duration::from_millis(hold as u64));
        state[vk as usize] = 0;
        native::set_keyboard_state(&state);
        native::post(recipient, msg_of(vk, false), vk as usize, param(vk, false) as i32 as isize);
        std::thread::sleep(Duration::from_millis(hold as u64));
        for m in mods.iter().rev() {
            state[*m as usize] = 0;
            native::set_keyboard_state(&state);
            native::post(recipient, msg_of(*m, false), *m as usize, param(*m, false) as i32 as isize);
            std::thread::sleep(Duration::from_millis(hold as u64));
        }
        Ok(())
    })();
    native::attach_thread_input(self_thread, thread, false);
    match result {
        Ok(()) => Envelope::ok(
            command,
            Value::obj(vec![
                ("sent", Value::Bool(true)),
                ("vk", Value::Int(vk as i64)),
                ("mods", Value::arr(mods.iter().map(|m| Value::Int(*m as i64)))),
                ("input", Value::Str("postmessage".into())),
                ("detail", Value::Str("chord sent".into())),
            ]),
        ),
        Err(e) => Envelope::fail(command, e),
    }
}

pub fn scroll(target: &Target, args: &[String]) -> Envelope {
    let command = "scroll";
    let handle = match resolve(target, command) {
        Ok(h) => h,
        Err(e) => return e,
    };
    let delta = match observe::opt_i64(args, "delta") {
        Some(d) => d as i32,
        None => return Envelope::usage(command, "need --delta"),
    };
    if use_sendinput(args) {
        // Real injection: the wheel goes where the pointer is, so this path
        // reads only --delta. Move the pointer first when the target area
        // matters, exactly as the original documented.
        activate_for_injection(handle);
        if native::sendinput_scroll(delta) {
            return Envelope::ok(
                command,
                Value::obj(vec![
                    ("sent", Value::Bool(true)),
                    ("delta", Value::Int(delta as i64)),
                    ("input", Value::Str("sendinput".into())),
                    (
                        "note",
                        Value::Str(
                            "wheel went to the current pointer position; move first if needed".into(),
                        ),
                    ),
                ]),
            );
        }
        return Envelope::fail(command, "SendInput dropped the wheel event");
    }
    let (x, y) = match (observe::opt_i64(args, "x"), observe::opt_i64(args, "y")) {
        (Some(x), Some(y)) => (x as i32, y as i32),
        _ => return Envelope::usage(command, "need --x and --y"),
    };
    let recipient = if descend_of(args) {
        native::deepest_child(handle, x, y)
    } else {
        handle
    };
    // WM_MOUSEWHEEL carries screen coordinates in the low/high words of
    // lParam, so they must fit a signed short too.
    if !(i16::MIN as i32..=i16::MAX as i32).contains(&x)
        || !(i16::MIN as i32..=i16::MAX as i32).contains(&y)
    {
        return Envelope::usage(command, "point exceeds window message range");
    }
    let wparam = ((delta as u32) << 16) as i32 as isize;
    let lparam = (((y as u16 as u32) << 16) | (x as u16 as u32)) as i32 as isize;
    let ok = native::post(recipient, native::WM_MOUSEWHEEL, wparam as usize, lparam);
    if ok {
        Envelope::ok(
            command,
            Value::obj(vec![
                ("sent", Value::Bool(true)),
                ("delta", Value::Int(delta as i64)),
                ("x", Value::Int(x as i64)),
                ("y", Value::Int(y as i64)),
                ("recipient", Value::Int(recipient.0 as i64)),
                ("input", Value::Str("postmessage".into())),
            ]),
        )
    } else {
        Envelope::fail(command, "PostMessage returned false")
    }
}

/// Parse `--path "x1,y1;x2,y2;..."` into points.
fn parse_path(text: &str) -> Result<Vec<(i32, i32)>, String> {
    let mut points = Vec::new();
    for part in text.split(';').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let (a, b) = part
            .split_once(',')
            .ok_or_else(|| format!("bad point '{part}', expected x,y"))?;
        let x: i32 = a
            .trim()
            .parse()
            .map_err(|_| format!("bad x in '{part}'"))?;
        let y: i32 = b
            .trim()
            .parse()
            .map_err(|_| format!("bad y in '{part}'"))?;
        points.push((x, y));
    }
    if points.len() < 2 {
        return Err("drag needs at least a start and an end point".into());
    }
    Ok(points)
}

pub fn drag(target: &Target, args: &[String]) -> Envelope {
    let command = "drag";
    let handle = match resolve(target, command) {
        Ok(h) => h,
        Err(e) => return e,
    };
    let path_text = match observe::opt_str(args, "path") {
        Some(p) => p,
        None => return Envelope::usage(command, "need --path \"x1,y1;x2,y2;...\""),
    };
    let path = match parse_path(&path_text) {
        Ok(p) => p,
        Err(e) => return Envelope::usage(command, e),
    };
    let button = observe::opt_str(args, "button").unwrap_or_else(|| "left".into());
    if !matches!(button.to_lowercase().as_str(), "left" | "right" | "middle") {
        return Envelope::usage(
            command,
            format!("--button must be left|right|middle, got '{button}'"),
        );
    }
    let hold = hold_of(args);

    if use_sendinput(args) {
        activate_for_injection(handle);
        if native::sendinput_drag(&path, &button, hold) {
            return Envelope::ok(
                command,
                Value::obj(vec![
                    ("sent", Value::Bool(true)),
                    ("points", Value::Int(path.len() as i64)),
                    ("button", Value::Str(button)),
                    ("input", Value::Str("sendinput".into())),
                ]),
            );
        }
        return Envelope::fail(command, "SendInput drag failed");
    }

    // PostMessage: move onto the start without the button, press, move through
    // every point with the button mask, release at the end.
    let (sx, sy) = path[0];
    let recipient = if descend_of(args) {
        native::deepest_child(handle, sx, sy)
    } else {
        handle
    };
    let (down, up, mask) = match button.to_lowercase().as_str() {
        "right" => (native::WM_RBUTTONDOWN, native::WM_RBUTTONUP, native::MK_RBUTTON),
        "middle" => (native::WM_MBUTTONDOWN, native::WM_MBUTTONUP, native::MK_MBUTTON),
        _ => (native::WM_LBUTTONDOWN, native::WM_LBUTTONUP, native::MK_LBUTTON),
    };
    let pack = |x: i32, y: i32| -> Result<isize, &'static str> {
        let (cx, cy) = client_point(recipient, x, y)?;
        Ok(((((cy as u16 as u32) << 16) | (cx as u16 as u32)) as i32) as isize)
    };
    // Validate every path point before posting anything: a point outside the
    // 16-bit message range would be truncated onto the wrong pixel.
    let mut packed = Vec::with_capacity(path.len());
    for (px, py) in &path {
        match pack(*px, *py) {
            Ok(v) => packed.push(v),
            Err(e) => return Envelope::usage(command, e),
        }
    }
    native::post(recipient, native::WM_MOUSEMOVE, 0, packed[0]);
    std::thread::sleep(Duration::from_millis(hold as u64));
    native::post(recipient, down, mask as usize, packed[0]);
    std::thread::sleep(Duration::from_millis(hold as u64));
    for p in packed.iter().skip(1) {
        native::post(recipient, native::WM_MOUSEMOVE, mask as usize, *p);
        std::thread::sleep(Duration::from_millis(hold as u64));
    }
    native::post(recipient, up, 0, *packed.last().unwrap());
    std::thread::sleep(Duration::from_millis(hold as u64));
    Envelope::ok(
        command,
        Value::obj(vec![
            ("sent", Value::Bool(true)),
            ("points", Value::Int(path.len() as i64)),
            ("button", Value::Str(button)),
            ("recipient", Value::Int(recipient.0 as i64)),
            ("input", Value::Str("postmessage".into())),
        ]),
    )
}

/// One reliable paste: set the clipboard, optionally click to focus, then send
/// Ctrl+V through real injection. This is the path a self-drawn chat input
/// accepts when posted WM_CHAR does not land.
pub fn paste(target: &Target, args: &[String]) -> Envelope {
    let command = "paste";
    let handle = match resolve(target, command) {
        Ok(h) => h,
        Err(e) => return e,
    };
    let text = match observe::opt_str(args, "text") {
        Some(t) => t,
        None => return Envelope::usage(command, "need --text"),
    };

    if let Err(e) = native::clipboard_set_text(&text) {
        return Envelope::fail(command, format!("set-clipboard: {e}"));
    }

    // Optional click to focus the input. Without --x/--y the caller has already
    // focused it, or the window keeps whatever it had.
    if let (Some(x), Some(y)) = (observe::opt_i64(args, "x"), observe::opt_i64(args, "y")) {
        activate_for_injection(handle);
        if !native::sendinput_click(x as i32, y as i32, "left", 1) {
            return Envelope::fail(command, "focus click: SendInput dropped events");
        }
    }

    // Ctrl+V through real injection. pcc activates the window first.
    activate_for_injection(handle);
    if !native::sendinput_chord(0x56, &[0xA2], false) {
        return Envelope::fail(command, "SendInput Ctrl+V dropped events");
    }
    Envelope::ok(
        command,
        Value::obj(vec![
            ("sent", Value::Bool(true)),
            ("chars", Value::Int(text.chars().count() as i64)),
            ("detail", Value::Str("clipboard set and Ctrl+V injected".into())),
        ]),
    )
}

pub fn activate(target: &Target) -> Envelope {
    let command = "activate";
    let handle = match resolve(target, command) {
        Ok(h) => h,
        Err(e) => return e,
    };
    if !native::is_window(handle) {
        return Envelope::not_found(command, "window is gone");
    }
    let ok = native::set_foreground(handle);
    if !ok {
        native::show_window(handle, 5); // SW_SHOW
    }
    let now = native::foreground() == handle;
    if now {
        Envelope::ok(
            command,
            Value::obj(vec![
                ("ok", Value::Bool(true)),
                ("handle", Value::Int(handle.0 as i64)),
            ]),
        )
    } else {
        Envelope::fail(
            command,
            "could not activate (Windows may refuse SetForegroundWindow)",
        )
    }
}

pub fn minimize(target: &Target) -> Envelope {
    let command = "minimize";
    let handle = match target.handle_allow_minimized() {
        Some(h) => h,
        None => return resolve_fail(target, command),
    };
    if native::show_window(handle, 6) {
        Envelope::ok(
            command,
            Value::obj(vec![
                ("ok", Value::Bool(true)),
                ("handle", Value::Int(handle.0 as i64)),
            ]),
        )
    } else {
        Envelope::fail(command, "ShowWindow returned false")
    }
}

pub fn restore(target: &Target) -> Envelope {
    let command = "restore";
    let handle = match target.handle_allow_minimized() {
        Some(h) => h,
        None => return resolve_fail(target, command),
    };
    if native::show_window(handle, 9) {
        Envelope::ok(
            command,
            Value::obj(vec![
                ("ok", Value::Bool(true)),
                ("handle", Value::Int(handle.0 as i64)),
            ]),
        )
    } else {
        Envelope::fail(command, "ShowWindow returned false")
    }
}

fn resolve_fail(target: &Target, command: &str) -> Envelope {
    if let Some(t) = &target.title {
        Envelope::not_found(command, format!("no window matching '{t}'"))
    } else {
        Envelope::usage(command, "need --title or --hwnd")
    }
}

pub fn redraw(target: &Target, args: &[String]) -> Envelope {
    let command = "redraw";
    let handle = match resolve(target, command) {
        Ok(h) => h,
        Err(e) => return e,
    };
    let frame = observe::has_flag(args, "frame");
    if native::redraw(handle, native::RDW_FLAGS, frame) {
        native::update_window(handle);
        Envelope::ok(
            command,
            Value::obj(vec![
                ("ok", Value::Bool(true)),
                ("handle", Value::Int(handle.0 as i64)),
                ("frame", Value::Bool(frame)),
            ]),
        )
    } else {
        Envelope::fail(command, "RedrawWindow returned false")
    }
}

/// `close` — ask a window to close. Posted `WM_CLOSE`, so the target decides
/// whether to save, prompt or refuse; this never force-terminates a process.
pub fn close(target: &Target) -> Envelope {
    let command = "close";
    let handle = match resolve(target, command) {
        Ok(h) => h,
        Err(e) => return e,
    };
    if native::close_posted(handle) {
        Envelope::ok(
            command,
            Value::obj(vec![
                ("sent", Value::Bool(true)),
                ("handle", Value::Int(handle.0 as i64)),
                (
                    "detail",
                    Value::Str("WM_CLOSE posted; the window decides whether to close".into()),
                ),
            ]),
        )
    } else {
        Envelope::fail(command, "PostMessage(WM_CLOSE) returned false")
    }
}

pub fn maximize(target: &Target) -> Envelope {
    let command = "maximize";
    let handle = match resolve(target, command) {
        Ok(h) => h,
        Err(e) => return e,
    };
    if native::maximize(handle) {
        Envelope::ok(
            command,
            Value::obj(vec![
                ("ok", Value::Bool(true)),
                ("handle", Value::Int(handle.0 as i64)),
                ("state", Value::Str(native::window_state(handle).to_string())),
            ]),
        )
    } else {
        Envelope::fail(command, "ShowWindow(SW_MAXIMIZE) returned false")
    }
}

fn rect_json(r: &windows::Win32::Foundation::RECT) -> Value {
    Value::obj(vec![
        ("x", Value::Int(r.left as i64)),
        ("y", Value::Int(r.top as i64)),
        ("w", Value::Int((r.right - r.left) as i64)),
        ("h", Value::Int((r.bottom - r.top) as i64)),
    ])
}

fn opt_rect_json(r: Option<&windows::Win32::Foundation::RECT>) -> Value {
    match r {
        Some(v) => rect_json(v),
        None => Value::Null,
    }
}

/// `window-info` — style bits, visible border, current state and the title-bar
/// button rectangles, all from live Win32 queries.
pub fn window_info(target: &Target) -> Envelope {
    let command = "window-info";
    let handle = match resolve(target, command) {
        Ok(h) => h,
        Err(e) => return e,
    };
    let style = native::style_of(handle);
    let info = native::window_info(handle);
    let (bounds, client) = match info {
        Some(i) => (rect_json(&i.rcWindow), rect_json(&i.rcClient)),
        None => (Value::Null, Value::Null),
    };
    let extended = native::extended_frame_bounds(handle);
    let (min_btn, max_btn, close_btn) = match native::title_bar_buttons(handle) {
        Some((a, b, c)) => (opt_rect_json(a.as_ref()), opt_rect_json(b.as_ref()), opt_rect_json(c.as_ref())),
        None => (Value::Null, Value::Null, Value::Null),
    };
    let placement = native::placement_show_cmd(handle);
    Envelope::ok(
        command,
        Value::obj(vec![
            ("handle", Value::Int(handle.0 as i64)),
            ("pid", Value::Int(native::process_id(handle) as i64)),
            ("class", Value::Str(native::window_class(handle))),
            ("title", Value::Str(native::window_text(handle))),
            ("state", Value::Str(native::window_state(handle).to_string())),
            ("bounds", bounds),
            ("client", client),
            (
                "extended_frame",
                match extended {
                    Some(r) => rect_json(&r),
                    None => Value::Null,
                },
            ),
            ("style", Value::Int(style as i64)),
            (
                "buttons",
                Value::obj(vec![
                    ("minimize", Value::Bool(native::can_minimize(handle))),
                    ("maximize", Value::Bool(native::can_maximize(handle))),
                    ("close", Value::Bool(native::can_close(handle))),
                ]),
            ),
            ("minimize_rect", min_btn),
            ("maximize_rect", max_btn),
            ("close_rect", close_btn),
            (
                "placement_show_cmd",
                match placement {
                    Some(v) => Value::Int(v as i64),
                    None => Value::Null,
                },
            ),
            ("dpi", Value::Int(native::dpi_of(handle) as i64)),
            ("visible", Value::Bool(native::is_visible(handle))),
            ("enabled", Value::Bool(native::is_enabled(handle))),
        ]),
    )
}

/// `uipi-check` — compare integrity levels before injection, so a target that
/// would silently swallow input is reported instead of appearing to succeed.
pub fn uipi_check(target: &Target) -> Envelope {
    let command = "uipi-check";
    let handle = match resolve(target, command) {
        Ok(h) => h,
        Err(e) => return e,
    };
    match native::uipi_blocked(handle) {
        Some(blocked) => Envelope::ok(
            command,
            Value::obj(vec![
                ("handle", Value::Int(handle.0 as i64)),
                ("blocked_by_uipi", Value::Bool(blocked)),
                ("own_integrity", Value::Int(native::own_integrity() as i64)),
                (
                    "detail",
                    Value::Str(if blocked {
                        "target has higher integrity; injected input would be dropped".into()
                    } else {
                        "integrity levels allow injection".into()
                    }),
                ),
            ]),
        ),
        None => Envelope::fail(
            command,
            "cannot read the target integrity level (process gone or access denied)",
        ),
    }
}

/// `wait-window` — poll until a window matching the title appears or disappears.
///
/// The event-hook variant would need a message loop; polling keeps this a
/// single-shot CLI call, which is what an agent actually wants. `--absent`
/// inverts the wait.
pub fn wait_window(target: &Target, args: &[String], absent: bool) -> Envelope {
    let command = if absent { "wait-window --absent" } else { "wait-window" };
    if target.title.is_none() && target.hwnd.is_none() {
        return Envelope::usage(command, "need --title or --hwnd");
    }
    let timeout = observe::opt_i64(args, "timeout").unwrap_or(10_000).max(100) as u64;
    let poll = (observe::opt_i64(args, "poll").unwrap_or(150) as u64).clamp(10, timeout);
    let started = std::time::Instant::now();
    let mut attempts = 0u32;
    loop {
        attempts += 1;
        let present = target.handle().is_some();
        if present != absent {
            return Envelope::ok(
                command,
                Value::obj(vec![
                    ("found", Value::Bool(present)),
                    ("attempts", Value::Int(attempts as i64)),
                    ("elapsed_ms", Value::Int(started.elapsed().as_millis() as i64)),
                    (
                        "detail",
                        Value::Str(if absent {
                            format!("window gone after {attempts} poll(s)")
                        } else {
                            format!("window appeared after {attempts} poll(s)")
                        }),
                    ),
                ]),
            );
        }
        if started.elapsed().as_millis() as u64 >= timeout {
            return Envelope::fail(
                command,
                format!(
                    "timeout after {timeout}ms ({attempts} polls): waiting for window to {}",
                    if absent { "disappear" } else { "appear" }
                ),
            );
        }
        std::thread::sleep(Duration::from_millis(poll));
    }
}