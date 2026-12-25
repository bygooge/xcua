//! Observe commands: list windows, read bounds/cursor/foreground, resolve the
//! focus recipient, describe the child-window chain under a point.
//!
//! These are the six commands stage 1 has to deliver, and they are the ones the
//! original README's verification table starts with.

use crate::json::{Envelope, Value};
use crate::native;
use windows::Win32::Foundation::HWND;

/// `--title X` / `--hwnd N` target pair.
#[derive(Default, Clone)]
pub struct Target {
    pub title: Option<String>,
    pub hwnd: Option<i64>,
}

impl Target {
    pub fn apply(&self, args: &mut Vec<String>) {
        if let Some(t) = &self.title {
            args.push("--title".into());
            args.push(t.clone());
        }
        if let Some(h) = self.hwnd {
            args.push("--hwnd".into());
            args.push(h.to_string());
        }
    }

    pub fn is_empty(&self) -> bool {
        self.title.is_none() && self.hwnd.is_none()
    }

    pub fn handle(&self) -> Option<HWND> {
        if let Some(h) = self.hwnd {
            return Some(HWND(h as *mut core::ffi::c_void));
        }
        self.title
            .as_deref()
            .and_then(|t| find_by_title(t, false).map(|w| w.handle))
    }

    /// Like `handle` but still reaches a minimized window: `restore --title X`
    /// must name a window it just hid, and the normal listing skips `IsIconic`.
    pub fn handle_allow_minimized(&self) -> Option<HWND> {
        if let Some(h) = self.hwnd {
            return Some(HWND(h as *mut core::ffi::c_void));
        }
        self.title
            .as_deref()
            .and_then(|t| find_by_title(t, true).map(|w| w.handle))
    }
}

/// One visible top-level window.
pub struct WindowInfo {
    pub handle: HWND,
    pub pid: u32,
    pub title: String,
    pub class: String,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl WindowInfo {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn to_json(&self) -> Value {
        Value::obj(vec![
            ("handle", Value::Int(self.handle.0 as i64)),
            ("pid", Value::Int(self.pid as i64)),
            ("class", Value::Str(self.class.clone())),
            ("title", Value::Str(self.title.clone())),
            (
                "pos",
                Value::obj(vec![
                    ("x", Value::Int(self.left as i64)),
                    ("y", Value::Int(self.top as i64)),
                ]),
            ),
            (
                "size",
                Value::obj(vec![
                    ("width", Value::Int(self.width() as i64)),
                    ("height", Value::Int(self.height() as i64)),
                ]),
            ),
        ])
    }
}

/// Visible, non-minimized top-level windows that have a title — the same filter
/// the C# `ListWindows` used, so `windows` output stays comparable.
pub fn list_windows() -> Vec<WindowInfo> {
    let mut list = Vec::new();
    native::enum_top_level(|h| {
        if !native::is_visible(h) || native::is_minimized(h) {
            return true;
        }
        let title = native::window_text(h);
        if title.is_empty() {
            return true;
        }
        let rect = match native::window_rect(h) {
            Some(r) => r,
            None => return true,
        };
        list.push(WindowInfo {
            handle: h,
            pid: native::process_id(h),
            title,
            class: native::window_class(h),
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        });
        true
    });
    list
}

/// Find a window whose title contains `fragment`, case-insensitively.
///
/// `include_minimized` exists because `restore --title X` must still reach a
/// window it just hid: the normal listing skips `IsIconic`.
pub fn find_by_title(fragment: &str, include_minimized: bool) -> Option<WindowInfo> {
    let needle = fragment.to_lowercase();
    let mut partial: Option<WindowInfo> = None;
    let mut exact: Option<WindowInfo> = None;
    native::enum_top_level(|h| {
        if !native::is_visible(h) {
            return true;
        }
        if !include_minimized && native::is_minimized(h) {
            return true;
        }
        let title = native::window_text(h);
        if title.is_empty() {
            return true;
        }
        let lowered = title.to_lowercase();
        if !lowered.contains(&needle) {
            return true;
        }
        let rect = native::window_rect(h).unwrap_or_default();
        let info = WindowInfo {
            handle: h,
            pid: native::process_id(h),
            title: title.clone(),
            class: native::window_class(h),
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        };
        if lowered == needle {
            exact = Some(info);
            return false;
        }
        if partial.is_none() {
            partial = Some(info);
        }
        true
    });
    exact.or(partial)
}

pub fn windows() -> Envelope {
    let wins = list_windows();
    let count = wins.len() as i64;
    let rows: Vec<Value> = wins.iter().map(|w| w.to_json()).collect();
    Envelope::ok(
        "windows",
        Value::obj(vec![
            ("windows", Value::Array(rows)),
            ("count", Value::Int(count)),
        ]),
    )
}

pub fn bounds() -> Envelope {
    let (w, h) = native::screen_size();
    if w <= 0 || h <= 0 {
        return Envelope::fail("bounds", "no primary display");
    }
    Envelope::ok(
        "bounds",
        Value::obj(vec![
            ("x", Value::Int(0)),
            ("y", Value::Int(0)),
            ("width", Value::Int(w as i64)),
            ("height", Value::Int(h as i64)),
        ]),
    )
}

pub fn cursor() -> Envelope {
    match native::cursor_pos() {
        Some((x, y)) => Envelope::ok(
            "cursor",
            Value::obj(vec![("x", Value::Int(x as i64)), ("y", Value::Int(y as i64))]),
        ),
        None => Envelope::fail("cursor", "cannot read cursor"),
    }
}

pub fn foreground() -> Envelope {
    let h = native::foreground();
    if h.0.is_null() {
        return Envelope::not_found("foreground", "no foreground window");
    }
    Envelope::ok(
        "foreground",
        Value::obj(vec![
            ("handle", Value::Int(h.0 as i64)),
            ("pid", Value::Int(native::process_id(h) as i64)),
            ("class", Value::Str(native::window_class(h))),
            ("title", Value::Str(native::window_text(h))),
        ]),
    )
}

/// Resolve the window that actually receives posted keyboard input: attach to
/// the target's input thread, ask it for `hwndFocus`, then detach.
pub fn resolve_recipient(handle: HWND) -> Result<HWND, String> {
    let thread = native::thread_id(handle);
    if thread == 0 {
        return Err("WINDOW_CHANGED: window is gone; re-read state".into());
    }
    let self_thread = unsafe { native::GetCurrentThreadId() };
    if !native::attach_thread_input(self_thread, thread, true) {
        return Err(format!(
            "UNSUPPORTED: AttachThreadInput failed (error {}). UWP restrictions, a different \
             desktop, or a missing input queue can cause this.",
            std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
        ));
    }
    let recipient = native::focus_recipient(handle, thread);
    native::attach_thread_input(self_thread, thread, false);
    Ok(recipient)
}

pub fn recipient(target: &Target) -> Envelope {
    let handle = match target.handle() {
        Some(h) => h,
        None => {
            return if let Some(t) = &target.title {
                Envelope::not_found("recipient", format!("no visible window matching '{t}'"))
            } else {
                Envelope::usage("recipient", "need --title or --hwnd")
            }
        }
    };
    match resolve_recipient(handle) {
        Ok(r) => Envelope::ok(
            "recipient",
            Value::obj(vec![
                ("window", Value::Int(handle.0 as i64)),
                ("recipient", Value::Int(r.0 as i64)),
                ("class", Value::Str(native::window_class(r))),
            ]),
        ),
        Err(e) => Envelope::fail("recipient", e),
    }
}

/// One entry in the child-window chain `probe` reports.
pub struct ProbeNode {
    pub depth: i64,
    pub hwnd: HWND,
    pub class: String,
    pub text: String,
    pub client: (i32, i32),
}

pub fn probe(target: &Target, x: i32, y: i32) -> Envelope {
    let handle = match target.handle() {
        Some(h) => {
            if !native::is_window(h) {
                return Envelope::not_found("probe", format!("no window with hwnd {}", h.0 as i64));
            }
            h
        }
        None => {
            return if let Some(t) = &target.title {
                Envelope::not_found("probe", format!("no visible window matching '{t}'"))
            } else {
                Envelope::fail("probe", "need --title or --hwnd")
            }
        }
    };
    let mut chain = Vec::new();
    let mut recipient = handle;
    let mut pt = match native::screen_to_client(recipient, x, y) {
        Some(p) => p,
        None => (x, y),
    };
    chain.push(ProbeNode {
        depth: 0,
        hwnd: recipient,
        class: native::window_class(recipient),
        text: native::window_text(recipient),
        client: pt,
    });
    for _ in 0..64 {
        let child = native::child_window_from_point(recipient, pt.0, pt.1, 0);
        if child.0.is_null() || child == recipient {
            break;
        }
        recipient = child;
        pt = native::screen_to_client(recipient, x, y).unwrap_or(pt);
        chain.push(ProbeNode {
            depth: 1,
            hwnd: recipient,
            class: native::window_class(recipient),
            text: native::window_text(recipient),
            client: pt,
        });
    }
    let has_children = chain.len() > 1;
    let nodes: Vec<Value> = chain
        .iter()
        .map(|n| {
            Value::obj(vec![
                ("depth", Value::Int(n.depth)),
                ("hwnd", Value::Int(n.hwnd.0 as i64)),
                ("class", Value::Str(n.class.clone())),
                ("text", Value::Str(n.text.clone())),
                (
                    "client",
                    Value::obj(vec![
                        ("x", Value::Int(n.client.0 as i64)),
                        ("y", Value::Int(n.client.1 as i64)),
                    ]),
                ),
            ])
        })
        .collect();
    Envelope::ok(
        "probe",
        Value::obj(vec![
            ("top_hwnd", Value::Int(handle.0 as i64)),
            ("has_children", Value::Bool(has_children)),
            ("chain", Value::Array(nodes)),
        ]),
    )
}

/// Read a `--key value` from an argument slice.
pub fn opt_str(args: &[String], key: &str) -> Option<String> {
    let needle = format!("--{key}");
    args.iter().position(|a| a == &needle).and_then(|i| {
        args.get(i + 1)
            .filter(|v| !v.starts_with("--"))
            .cloned()
    })
}

pub fn opt_i64(args: &[String], key: &str) -> Option<i64> {
    opt_str(args, key)?.parse().ok()
}

pub fn has_flag(args: &[String], key: &str) -> bool {
    args.iter().any(|a| a == &format!("--{key}"))
}

/// Read the `--title` / `--hwnd` pair out of an argument slice.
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