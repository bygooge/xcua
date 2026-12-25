//! Win32 through the official `windows` crate.
//!
//! Every P/Invoke the old C# `PccNative.cs` declared lives here, plus the structs
//! and constants that go with them. Semantics are kept identical to the C#
//! side, including the 16-bit signed client-coordinate limit, because callers
//! already depend on it.
//!
//! Module placement matters in windows-rs and differs from the C# file layout:
//! keyboard/mouse state lives in `UI::Input::KeyboardAndMouse`, monitor info and
//! redraw flags in `Graphics::Gdi`, window messages in `UI::WindowsAndMessaging`.

#![allow(dead_code)]

use std::ffi::c_void;

use windows::core::HRESULT;
use windows::Win32::Foundation::{BOOL, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetDC, ReleaseDC, CreateCompatibleDC, CreateCompatibleBitmap, SelectObject, DeleteObject,
    DeleteDC, BitBlt, SRCCOPY, CAPTUREBLT, GetDIBits, CreateDIBSection, RGBQUAD, DIB_RGB_COLORS,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, GetPixel, SetBkMode, TRANSPARENT, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MonitorFromWindow, GetMonitorInfoW,
    REDRAW_WINDOW_FLAGS, RDW_ALLCHILDREN, RDW_ERASE, RDW_ERASENOW, RDW_FRAME, RDW_INVALIDATE,
    RDW_UPDATENOW, HDC, HGDIOBJ, HBITMAP,
    ScreenToClient, ClientToScreen, UpdateWindow, RedrawWindow,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GLOBAL_ALLOC_FLAGS};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, AttachThreadInput,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardState, SetKeyboardState, GetKeyboardLayout, GetKeyState, GetAsyncKeyState,
    MapVirtualKeyExW, MAP_VIRTUAL_KEY_TYPE, HKL, SetFocus, GetFocus, GetCapture,
    GetDoubleClickTime, IsWindowEnabled, GetActiveWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, GetClassNameW, IsIconic, IsWindow, IsWindowVisible, GetWindowThreadProcessId,
    EnumWindows, EnumChildWindows, IsChild, GetWindow, SetForegroundWindow, ShowWindow,
    ChildWindowFromPointEx, PostMessageW, SendMessageW, SetCursorPos, GetGUIThreadInfo,
    GetWindowInfo, WINDOWINFO, CWP_FLAGS, CWP_SKIPINVISIBLE, CWP_SKIPDISABLED,
    CWP_SKIPTRANSPARENT, SM_CXSCREEN, SM_CYSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SW_MAXIMIZE,
    WM_CLOSE, GET_WINDOW_CMD, GW_HWNDNEXT, GW_CHILD, GA_ROOT, SC_MAXIMIZE,
    SM_CXSIZE, SM_CYSIZE, SM_CYCAPTION, GetWindowPlacement, WINDOWPLACEMENT, IsZoomed,
    SHOW_WINDOW_CMD, GetShellWindow, GetDesktopWindow,
};

// ---------------------------------------------------------------- constants

pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_SYSKEYUP: u32 = 0x0105;
pub const WM_SYSCHAR: u32 = 0x0106;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_RBUTTONDBLCLK: u32 = 0x0206;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_MBUTTONDBLCLK: u32 = 0x0209;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_CLOSE_MSG: u32 = WM_CLOSE;

pub const MK_SHIFT: u32 = 0x0004;
pub const MK_CONTROL: u32 = 0x0008;
pub const MK_LBUTTON: u32 = 0x0001;
pub const MK_RBUTTON: u32 = 0x0002;
pub const MK_MBUTTON: u32 = 0x0010;

pub const CWP_SKIP_FLAGS: u32 =
    CWP_SKIPINVISIBLE.0 | CWP_SKIPDISABLED.0 | CWP_SKIPTRANSPARENT.0;

pub const RDW_FLAGS: u32 = RDW_INVALIDATE.0
    | RDW_ERASE.0
    | RDW_ALLCHILDREN.0
    | RDW_UPDATENOW.0
    | RDW_ERASENOW.0;
pub const RDW_FRAME_BIT: u32 = RDW_FRAME.0;

// SendInput
pub const INPUT_MOUSE: u32 = 0;
pub const INPUT_KEYBOARD: u32 = 1;
pub const MOUSEEVENTF_ABSOLUTE: u32 = 0x8000;
pub const MOUSEEVENTF_MOVE: u32 = 0x0001;
pub const MOUSEEVENTF_LEFTDOWN: u32 = 0x0002;
pub const MOUSEEVENTF_LEFTUP: u32 = 0x0004;
pub const MOUSEEVENTF_RIGHTDOWN: u32 = 0x0008;
pub const MOUSEEVENTF_RIGHTUP: u32 = 0x0010;
pub const MOUSEEVENTF_MIDDLEDOWN: u32 = 0x0020;
pub const MOUSEEVENTF_MIDDLEUP: u32 = 0x0040;
pub const MOUSEEVENTF_WHEEL: u32 = 0x0800;
pub const KEYEVENTF_KEYUP: u32 = 0x0002;
pub const KEYEVENTF_UNICODE: u32 = 0x0004;
pub const KEYEVENTF_EXTENDEDKEY: u32 = 0x0001;

// UIPI / integrity
pub const SECURITY_MANDATORY_UNTRUSTED_RID: u32 = 0;
pub const SECURITY_MANDATORY_LOW_RID: u32 = 0x1000;
pub const SECURITY_MANDATORY_MEDIUM_RID: u32 = 0x2000;
pub const SECURITY_MANDATORY_HIGH_RID: u32 = 0x3000;
pub const SECURITY_MANDATORY_SYSTEM_RID: u32 = 0x4000;

// ---------------------------------------------------------------- structs

/// `GUITHREADINFO` is defined by the crate; re-exported so callers use one path.
pub use windows::Win32::UI::WindowsAndMessaging::GUITHREADINFO;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MOUSEINPUT {
    pub dx: i32,
    pub dy: i32,
    pub mouseData: u32,
    pub flags: u32,
    pub time: u32,
    pub dwExtraInfo: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct KEYBDINPUT {
    pub wVk: u16,
    pub wScan: u16,
    pub flags: u32,
    pub time: u32,
    pub dwExtraInfo: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct HARDWAREINPUT {
    pub uMsg: u32,
    pub wParamL: u16,
    pub wParamH: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union InputUnion {
    pub mi: MOUSEINPUT,
    pub ki: KEYBDINPUT,
    pub hi: HARDWAREINPUT,
}

impl Default for InputUnion {
    fn default() -> Self {
        Self { mi: MOUSEINPUT::default() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct INPUT {
    pub r#type: u32,
    pub u: InputUnion,
}

impl INPUT {
    pub fn mouse(mi: MOUSEINPUT) -> Self {
        Self { r#type: INPUT_MOUSE, u: InputUnion { mi } }
    }
    pub fn keyboard(ki: KEYBDINPUT) -> Self {
        Self { r#type: INPUT_KEYBOARD, u: InputUnion { ki } }
    }
}

#[repr(C)]
pub struct WINDOWINFO_X {
    pub cbSize: u32,
    pub rcWindow: RECT,
    pub rcClient: RECT,
    pub dwStyle: u32,
    pub dwExStyle: u32,
    pub dwWindowStatus: u32,
    pub cxWindowBorders: u32,
    pub cyWindowBorders: u32,
    pub atomWindowType: u16,
    pub wCreatorVersion: u16,
}

impl Default for WINDOWINFO_X {
    fn default() -> Self {
        Self {
            cbSize: std::mem::size_of::<WINDOWINFO_X>() as u32,
            rcWindow: RECT::default(),
            rcClient: RECT::default(),
            dwStyle: 0,
            dwExStyle: 0,
            dwWindowStatus: 0,
            cxWindowBorders: 0,
            cyWindowBorders: 0,
            atomWindowType: 0,
            wCreatorVersion: 0,
        }
    }
}

impl From<&WINDOWINFO> for WINDOWINFO_X {
    fn from(w: &WINDOWINFO) -> Self {
        Self {
            cbSize: w.cbSize,
            rcWindow: w.rcWindow,
            rcClient: w.rcClient,
            dwStyle: w.dwStyle.0,
            dwExStyle: w.dwExStyle.0,
            dwWindowStatus: w.dwWindowStatus,
            cxWindowBorders: w.cxWindowBorders,
            cyWindowBorders: w.cyWindowBorders,
            atomWindowType: w.atomWindowType,
            wCreatorVersion: w.wCreatorVersion,
        }
    }
}

// ---------------------------------------------------------------- externs

extern "system" {
    pub fn SendInput(cInputs: u32, pInputs: *const INPUT, cbSize: i32) -> u32;
    pub fn ClipCursor(lpRect: *const RECT) -> BOOL;
    pub fn GetClipCursor(lpRect: *mut RECT) -> BOOL;
    // ---- clipboard (for a reliable paste: set text, then post Ctrl+V) ----
    pub fn OpenClipboard(hWndNewOwner: HWND) -> BOOL;
    pub fn CloseClipboard() -> BOOL;
    pub fn EmptyClipboard() -> BOOL;
    pub fn SetClipboardData(uFormat: u32, hMem: HANDLE) -> HANDLE;
    pub fn GetWindowLongPtrW(hWnd: HWND, nIndex: i32) -> isize;
    pub fn SetWindowLongPtrW(hWnd: HWND, nIndex: i32, dwNewLong: isize) -> isize;
    pub fn PrintWindow(hWnd: HWND, hdcBlt: HDC, nFlags: u32) -> BOOL;
    pub fn DwmGetWindowAttribute(
        hwnd: HWND,
        dwAttribute: u32,
        pvAttribute: *mut c_void,
        cbAttribute: u32,
    ) -> HRESULT;
    pub fn SetProcessDpiAwarenessContext(value: HANDLE) -> BOOL;
    pub fn GetDpiForWindow(hwnd: HWND) -> u32;
    pub fn SetThreadDpiAwarenessContext(value: HANDLE) -> HANDLE;
    pub fn GetThreadDpiAwarenessContext() -> HANDLE;
    pub fn OpenProcessToken(
        ProcessHandle: HANDLE,
        DesiredAccess: u32,
        TokenHandle: *mut HANDLE,
    ) -> BOOL;
    pub fn GetTokenInformation(
        TokenHandle: HANDLE,
        TokenInformationClass: u32,
        TokenInformation: *mut c_void,
        TokenInformationLength: u32,
        ReturnLength: *mut u32,
    ) -> BOOL;
    pub fn CloseHandle(hObject: HANDLE) -> BOOL;
    pub fn SetWinEventHook(
        eventMin: u32,
        eventMax: u32,
        hmodWinEventProc: HANDLE,
        pfnWinEventProc: Option<unsafe extern "system" fn(u32, HWND, u32, u32, u32, u32)>,
        idProcess: u32,
        idThread: u32,
        dwFlags: u32,
    ) -> HANDLE;
    pub fn UnhookWinEvent(hWinEventHook: HANDLE) -> BOOL;
    pub fn WaitForSingleObject(hHandle: HANDLE, dwMilliseconds: u32) -> u32;
    pub fn CreateEventW(
        lpEventAttributes: *const c_void,
        bManualReset: BOOL,
        bInitialState: BOOL,
        lpName: *const u16,
    ) -> HANDLE;
    pub fn SetEvent(hEvent: HANDLE) -> BOOL;
    pub fn GetCurrentThreadId() -> u32;
    pub fn GetCurrentProcessId() -> u32;
    pub fn GetWindowDisplayAffinity(hwnd: HWND, pdwAffinity: *mut u32) -> BOOL;
    pub fn SetWindowDisplayAffinity(hwnd: HWND, dwAffinity: u32) -> BOOL;
    pub fn GetSystemMetricsForDpi(nIndex: i32, dpi: u32) -> i32;
    pub fn GetDpiForSystem() -> u32;
}

pub const TOKEN_QUERY: u32 = 0x0008;
pub const TokenIntegrityLevel: u32 = 25;
pub const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;

pub const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: HANDLE =
    unsafe { std::mem::transmute::<isize, HANDLE>(-4) };
pub const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE: HANDLE =
    unsafe { std::mem::transmute::<isize, HANDLE>(-3) };

pub const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
pub const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;
pub const WINEVENT_SKIPOWNTHREAD: u32 = 0x0001;
pub const EVENT_OBJECT_CREATE: u32 = 0x8000;
pub const EVENT_OBJECT_DESTROY: u32 = 0x8001;
pub const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;

pub const GWL_STYLE: i32 = -16;
pub const GWL_EXSTYLE: i32 = -20;

// ---------------------------------------------------------------- helpers

/// UTF-16 for a Rust string, NUL terminated.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Read a window's title.
pub fn window_text(h: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(h) };
    if len == 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 1];
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    buf.truncate(n.max(0) as usize);
    String::from_utf16_lossy(&buf)
}

/// Read a window's class name.
pub fn window_class(h: HWND) -> String {
    let mut buf = vec![0u16; 512];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    buf.truncate(n.max(0) as usize);
    String::from_utf16_lossy(&buf)
}

/// Screen rectangle in physical pixels.
pub fn window_rect(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r) }.ok().map(|_| r)
}

/// Physical pixels of the primary monitor.
pub fn screen_size() -> (i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_CXSCREEN),
            GetSystemMetrics(SM_CYSCREEN),
        )
    }
}

/// Physical extent of the whole virtual desktop: (x, y, w, h).
pub fn virtual_screen() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

pub fn is_window(h: HWND) -> bool {
    unsafe { IsWindow(h).as_bool() }
}

pub fn is_visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() }
}

pub fn is_minimized(h: HWND) -> bool {
    unsafe { IsIconic(h).as_bool() }
}

/// True when DWM is not composing the window (a suspended UWP surface, a
/// window on another virtual desktop). Such windows have no capturable
/// content: Windows Graphics Capture rejects them with a thrown exception
/// rather than an HRESULT, so the check has to happen up front.
pub fn is_cloaked(h: HWND) -> bool {
    const DWMWA_CLOAKED: u32 = 14;
    let mut value: u32 = 0;
    let hr = unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_CLOAKED,
            &mut value as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr.is_ok() && value != 0
}

/// The shell window (Progman) and the desktop window are not composition
/// surfaces: Windows Graphics Capture throws rather than returning an HRESULT
/// when asked for one, so callers have to reject them first.
pub fn is_shell_or_desktop(h: HWND) -> bool {
    if h.0.is_null() {
        return true;
    }
    unsafe { h == GetShellWindow() || h == GetDesktopWindow() }
}

pub fn is_child(parent: HWND, child: HWND) -> bool {
    unsafe { IsChild(parent, child).as_bool() }
}

pub fn foreground() -> HWND {
    unsafe { GetForegroundWindow() }
}

pub fn cursor_pos() -> Option<(i32, i32)> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok().map(|_| (p.x, p.y))
}

pub fn process_id(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

pub fn thread_id(h: HWND) -> u32 {
    unsafe { GetWindowThreadProcessId(h, None) }
}

pub fn screen_to_client(h: HWND, x: i32, y: i32) -> Option<(i32, i32)> {
    let mut p = POINT { x, y };
    unsafe { ScreenToClient(h, &mut p) }.as_bool().then_some((p.x, p.y))
}

pub fn client_to_screen(h: HWND, x: i32, y: i32) -> Option<(i32, i32)> {
    let mut p = POINT { x, y };
    unsafe { ClientToScreen(h, &mut p) }.as_bool().then_some((p.x, p.y))
}

/// `ChildWindowFromPointEx` with an explicit skip mask.
pub fn child_window_from_point(h: HWND, x: i32, y: i32, flags: u32) -> HWND {
    let p = POINT { x, y };
    unsafe { ChildWindowFromPointEx(h, p, CWP_FLAGS(flags)) }
}

/// HWND comparisons go through the raw pointer: windows-rs 0.58 wraps handles in
/// a newtype whose `PartialEq` still works, but the null check needs `.0`.
fn is_null(h: HWND) -> bool {
    h.0.is_null()
}

/// Deepest child window under a screen point, skipping invisible/disabled ones.
pub fn deepest_child(h: HWND, x: i32, y: i32) -> HWND {
    let mut recipient = h;
    for _ in 0..64 {
        let (cx, cy) = match screen_to_client(recipient, x, y) {
            Some(p) => p,
            None => return h,
        };
        let child = child_window_from_point(recipient, cx, cy, CWP_SKIP_FLAGS);
        if is_null(child) || child == recipient {
            return recipient;
        }
        recipient = child;
    }
    recipient
}

pub fn post(h: HWND, msg: u32, wparam: usize, lparam: isize) -> bool {
    unsafe { PostMessageW(h, msg, WPARAM(wparam), LPARAM(lparam)).is_ok() }
}

pub fn send(h: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    unsafe { SendMessageW(h, msg, WPARAM(wparam), LPARAM(lparam)).0 as isize }
}

pub fn attach_thread_input(from: u32, to: u32, attach: bool) -> bool {
    unsafe { AttachThreadInput(from, to, BOOL(attach as i32)).as_bool() }
}

pub fn gui_thread_info(thread: u32) -> Option<GUITHREADINFO> {
    let mut info = GUITHREADINFO::default();
    unsafe { GetGUIThreadInfo(thread, &mut info as *mut GUITHREADINFO) }
        .ok()
        .map(|_| info)
}

pub fn set_focus(h: HWND) {
    unsafe {
        let _ = SetFocus(h);
    }
}

/// Resolve the window that actually receives posted keyboard input.
///
/// The C# side attached to the target thread, called `SetFocus(hwnd)` and read
/// `GUITHREADINFO.hwndFocus`. That works when `SetFocus` on the frame forwards
/// to the child that owns focus (classic Win32 apps), but modern hosts — the
/// Win11 Notepad among them — leave `hwndFocus` null, and posting WM_CHAR to the
/// frame window then goes nowhere. So when the focus query comes back empty we
/// fall back to the deepest child under the window's centre, which is the same
/// control `click` already descends to.
///
/// Focus must then be moved onto that child, not left on the frame: a posted
/// chord is only translated into WM_CHAR by the control that owns focus, and
/// with focus still on the frame the modifier never reaches it — `Ctrl+A` types
/// a literal "a".
///
/// The caller must already be attached to `thread`.
pub fn focus_recipient(handle: HWND, thread: u32) -> HWND {
    set_focus(handle);
    let mut recipient = None;
    if let Some(info) = gui_thread_info(thread) {
        if !info.hwndFocus.0.is_null() {
            recipient = Some(info.hwndFocus);
        }
    }
    if recipient.is_none() {
        // Still attached, so GetFocus answers for the target thread.
        let focused = focus_window();
        if !focused.0.is_null() {
            recipient = Some(focused);
        }
    }
    let resolved = match recipient {
        Some(r) => r,
        None => {
            // Last resort: the deepest child at the window's centre. A window
            // with no children returns its own handle, the old behaviour.
            match window_rect(handle) {
                Some(r) => {
                    let cx = r.left + (r.right - r.left) / 2;
                    let cy = r.top + (r.bottom - r.top) / 2;
                    deepest_child(handle, cx, cy)
                }
                None => handle,
            }
        }
    };
    // Move focus onto the control that will receive the messages.
    if resolved != handle {
        set_focus(resolved);
    }
    resolved
}

pub fn focus_window() -> HWND {
    unsafe { GetFocus() }
}

pub fn capture_window() -> HWND {
    unsafe { GetCapture() }
}

pub fn set_foreground(h: HWND) -> bool {
    unsafe { SetForegroundWindow(h).as_bool() }
}

pub fn show_window(h: HWND, cmd: i32) -> bool {
    unsafe { ShowWindow(h, SHOW_WINDOW_CMD(cmd)).as_bool() }
}

pub fn send_close(h: HWND) -> bool {
    post(h, WM_CLOSE_MSG, 0, 0)
}

/// `WM_CLOSE` delivered synchronously, which is what a window that must react
/// before we continue needs.
pub fn send_message_close(h: HWND) -> isize {
    send(h, WM_CLOSE_MSG, 0, 0)
}

pub fn redraw(h: HWND, flags: u32, frame: bool) -> bool {
    let mut f = REDRAW_WINDOW_FLAGS(flags);
    if frame {
        f = REDRAW_WINDOW_FLAGS(f.0 | RDW_FRAME_BIT);
    }
    unsafe { windows::Win32::Graphics::Gdi::RedrawWindow(h, None, None, f).as_bool() }
}

pub fn update_window(h: HWND) -> bool {
    unsafe { UpdateWindow(h).as_bool() }
}

pub fn set_cursor(x: i32, y: i32) -> bool {
    unsafe { SetCursorPos(x, y).is_ok() }
}

pub fn map_virtual_key_ex(vk: u32, map_type: u32, hkl: HKL) -> u32 {
    unsafe { MapVirtualKeyExW(vk, MAP_VIRTUAL_KEY_TYPE(map_type), hkl) }
}

pub fn keyboard_layout(thread: u32) -> HKL {
    unsafe { GetKeyboardLayout(thread) }
}

pub fn get_keyboard_state() -> Option<[u8; 256]> {
    let mut state = [0u8; 256];
    unsafe { GetKeyboardState(&mut state) }.ok().map(|_| state)
}

pub fn set_keyboard_state(state: &[u8; 256]) -> bool {
    unsafe { SetKeyboardState(state) }.is_ok()
}

pub fn key_state(vk: i32) -> i16 {
    unsafe { GetKeyState(vk) }
}

pub fn async_key_state(vk: i32) -> i16 {
    unsafe { GetAsyncKeyState(vk) }
}

thread_local! {
    /// The callback currently running inside `EnumWindows`.
    ///
    /// `EnumWindows` takes a plain function pointer, so the closure has to be
    /// smuggled through a thread-local. It is boxed for the duration of the
    /// enumeration and dropped before returning.
    static ENUM_CB: std::cell::RefCell<Option<Box<dyn FnMut(HWND) -> bool>>> =
        const { std::cell::RefCell::new(None) };
}

/// Run `f` for every top-level window.
///
/// SAFETY of the lifetime erasure: the boxed closure is created and dropped
/// inside this function, and `EnumWindows` cannot invoke the callback after it
/// returns. The `'static` bound the thread-local forces is therefore satisfied
/// in practice by the call's own stack frame, not by the value living forever.
pub fn enum_top_level(f: impl FnMut(HWND) -> bool) {
    run_enum(f, |proc| {
        let _ = unsafe { EnumWindows(Some(proc), LPARAM(0)) };
    });
}

pub fn enum_child(h: HWND, f: impl FnMut(HWND) -> bool) {
    run_enum(f, |proc| {
        unsafe {
            EnumChildWindows(h, Some(proc), LPARAM(0));
        }
    });
}

fn run_enum(f: impl FnMut(HWND) -> bool, call: impl FnOnce(unsafe extern "system" fn(HWND, LPARAM) -> BOOL)) {
    // Erase the closure's lifetime for the thread-local slot; it is reclaimed
    // before `call` returns, so nothing outlives its referent.
    let erased: Box<dyn FnMut(HWND) -> bool + 'static> =
        unsafe { std::mem::transmute(Box::new(f) as Box<dyn FnMut(HWND) -> bool>) };
    ENUM_CB.with(|slot| {
        *slot.borrow_mut() = Some(erased);
        call(enum_proc);
        *slot.borrow_mut() = None;
    });
}

unsafe extern "system" fn enum_proc(hwnd: HWND, _lparam: LPARAM) -> BOOL {
    ENUM_CB.with(|slot| {
        let mut guard = slot.borrow_mut();
        match guard.as_mut() {
            Some(cb) => BOOL(cb(hwnd) as i32),
            None => BOOL(0),
        }
    })
}

pub fn get_window(h: HWND, cmd: u32) -> HWND {
    unsafe { GetWindow(h, GET_WINDOW_CMD(cmd)).unwrap_or_default() }
}

pub fn double_click_time() -> u32 {
    unsafe { GetDoubleClickTime() }
}

pub fn window_info(h: HWND) -> Option<WINDOWINFO_X> {
    let mut info = WINDOWINFO::default();
    unsafe { GetWindowInfo(h, &mut info) }
        .ok()
        .map(|_| WINDOWINFO_X::from(&info))
}

pub fn style_of(h: HWND) -> u32 {
    unsafe { GetWindowLongPtrW(h, GWL_STYLE) as u32 }
}

pub fn extended_style_of(h: HWND) -> u32 {
    unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 }
}

pub fn is_zoomed(h: HWND) -> bool {
    unsafe { IsZoomed(h).as_bool() }
}

pub fn is_enabled(h: HWND) -> bool {
    unsafe { IsWindowEnabled(h).as_bool() }
}

pub fn active_window() -> HWND {
    unsafe { GetActiveWindow() }
}

/// Physical rectangle of the visible window border (DWM extended frame).
pub fn extended_frame_bounds(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    let hr = unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    hr.is_ok().then_some(r)
}

pub fn dpi_of(h: HWND) -> u32 {
    unsafe { GetDpiForWindow(h) }
}

pub fn set_dpi_aware() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

// ---------------------------------------------------------------- clipboard

pub const CF_UNICODETEXT: u32 = 13;
pub const GMEM_MOVEABLE: u32 = 0x0002;

/// Put `text` on the clipboard so a following Ctrl+V pastes it.
///
/// `OpenClipboard` fails while another process holds the clipboard, so it is
/// retried briefly; a slow owner should not make the whole paste fail.
pub fn clipboard_set_text(text: &str) -> Result<(), String> {
    let mut ok = false;
    for _ in 0..10 {
        if unsafe { OpenClipboard(HWND::default()) }.as_bool() {
            ok = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    if !ok {
        return Err("OpenClipboard failed (another app holds the clipboard)".into());
    }
    let result = (|| -> Result<(), String> {
        unsafe {
            if !EmptyClipboard().as_bool() {
                return Err("EmptyClipboard failed".into());
            }
            // UTF-16LE plus a NUL terminator, the format CF_UNICODETEXT expects.
            let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = units.len() * 2;
            let hmem = GlobalAlloc(GLOBAL_ALLOC_FLAGS(GMEM_MOVEABLE), bytes)
                .map_err(|_| "GlobalAlloc failed".to_string())?;
            let ptr = GlobalLock(hmem);
            if ptr.is_null() {
                return Err("GlobalLock failed".into());
            }
            std::ptr::copy_nonoverlapping(units.as_ptr() as *const u8, ptr as *mut u8, bytes);
            GlobalUnlock(hmem);
            if SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0 as *mut c_void)).0.is_null() {
                return Err("SetClipboardData failed".into());
            }
            Ok(())
        }
    })();
    unsafe {
        CloseClipboard();
    }
    result
}

// ---------------------------------------------------------------- sendinput

/// Absolute-coordinate conversion: SendInput counts positions across all
/// displays in 65,536 steps. Rounding up lands on the same pixel Windows rounds
/// down to.
fn to_absolute(screen: i32, extent: i32) -> i32 {
    if extent <= 0 {
        return 0;
    }
    (((screen as f64) * 65536.0 / extent as f64).ceil()) as i32
}

/// Send a batch of inputs, reporting whether every one was accepted.
///
/// A short count means the desktop's input filters dropped events; callers
/// surface that instead of claiming `sent:true`.
pub fn send_inputs(inputs: &[INPUT]) -> bool {
    if inputs.is_empty() {
        return true;
    }
    let n = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    n as usize == inputs.len()
}

pub fn button_flags(button: &str, down: bool) -> u32 {
    match button.to_lowercase().as_str() {
        "right" => {
            if down {
                MOUSEEVENTF_RIGHTDOWN
            } else {
                MOUSEEVENTF_RIGHTUP
            }
        }
        "middle" => {
            if down {
                MOUSEEVENTF_MIDDLEDOWN
            } else {
                MOUSEEVENTF_MIDDLEUP
            }
        }
        _ => {
            if down {
                MOUSEEVENTF_LEFTDOWN
            } else {
                MOUSEEVENTF_LEFTUP
            }
        }
    }
}

/// Real pointer click at a screen point, `count` balanced down/up pairs.
pub fn sendinput_click(x: i32, y: i32, button: &str, count: u32) -> bool {
    let (ox, oy, w, h) = virtual_screen();
    let ax = to_absolute(x - ox, w);
    let ay = to_absolute(y - oy, h);
    let mut list = vec![INPUT::mouse(MOUSEINPUT {
        dx: ax,
        dy: ay,
        mouseData: 0,
        flags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
        time: 0,
        dwExtraInfo: 0,
    })];
    for _ in 0..count.max(1) {
        for down in [true, false] {
            list.push(INPUT::mouse(MOUSEINPUT {
                dx: ax,
                dy: ay,
                mouseData: 0,
                flags: button_flags(button, down),
                time: 0,
                dwExtraInfo: 0,
            }));
        }
    }
    send_inputs(&list)
}

/// Move the pointer without clicking.
pub fn sendinput_move(x: i32, y: i32) -> bool {
    let (ox, oy, w, h) = virtual_screen();
    send_inputs(&[INPUT::mouse(MOUSEINPUT {
        dx: to_absolute(x - ox, w),
        dy: to_absolute(y - oy, h),
        mouseData: 0,
        flags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
        time: 0,
        dwExtraInfo: 0,
    })])
}

/// One key event built from a virtual key and its scan code.
fn key_input(vk: u16, down: bool, extended: bool, scan: u16) -> INPUT {
    let mut flags = if down { 0 } else { KEYEVENTF_KEYUP };
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT::keyboard(KEYBDINPUT {
        wVk: vk,
        wScan: scan,
        flags,
        time: 0,
        dwExtraInfo: 0,
    })
}

/// Press a key chord: modifiers down, base key down/up, modifiers up.
pub fn sendinput_chord(key: u16, modifiers: &[u16], extended: bool) -> bool {
    let mut list = Vec::new();
    for m in modifiers {
        list.push(key_input(*m, true, extended, scan_of(*m)));
    }
    list.push(key_input(key, true, extended, scan_of(key)));
    list.push(key_input(key, false, extended, scan_of(key)));
    for m in modifiers.iter().rev() {
        list.push(key_input(*m, false, extended, scan_of(*m)));
    }
    send_inputs(&list)
}

/// Scan code for a virtual key on the current layout, 0 when unavailable.
fn scan_of(vk: u16) -> u16 {
    let hkl = keyboard_layout(0);
    let raw = map_virtual_key_ex(vk as u32, 0, HKL(hkl.0));
    raw as u16
}

/// Type literal text as UTF-16 code units, down/up per unit.
pub fn sendinput_type_text(text: &str) -> bool {
    let mut list = Vec::new();
    for ch in text.encode_utf16() {
        list.push(INPUT::keyboard(KEYBDINPUT {
            wVk: 0,
            wScan: ch,
            flags: KEYEVENTF_UNICODE,
            time: 0,
            dwExtraInfo: 0,
        }));
        list.push(INPUT::keyboard(KEYBDINPUT {
            wVk: 0,
            wScan: ch,
            flags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
            time: 0,
            dwExtraInfo: 0,
        }));
    }
    send_inputs(&list)
}

/// Wheel scroll at the current pointer position. Positive delta is up.
pub fn sendinput_scroll(delta: i32) -> bool {
    send_inputs(&[INPUT::mouse(MOUSEINPUT {
        dx: 0,
        dy: 0,
        mouseData: delta as u32,
        flags: MOUSEEVENTF_WHEEL,
        time: 0,
        dwExtraInfo: 0,
    })])
}

/// Real-injection drag: activate is the caller's job, this walks the path with
/// the button held and releases at the end.
pub fn sendinput_drag(path: &[(i32, i32)], button: &str, hold_ms: u32) -> bool {
    if path.len() < 2 {
        return false;
    }
    let (ox, oy, w, h) = virtual_screen();
    let (sx, sy) = path[0];
    let ax = to_absolute(sx - ox, w);
    let ay = to_absolute(sy - oy, h);

    let mut list = vec![INPUT::mouse(MOUSEINPUT {
        dx: ax,
        dy: ay,
        mouseData: 0,
        flags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
        time: 0,
        dwExtraInfo: 0,
    })];
    list.push(INPUT::mouse(MOUSEINPUT {
        dx: ax,
        dy: ay,
        mouseData: 0,
        flags: button_flags(button, true),
        time: 0,
        dwExtraInfo: 0,
    }));
    if hold_ms > 0 {
        std::thread::sleep(std::time::Duration::from_millis(hold_ms as u64));
    }
    if !send_inputs(&list) {
        return false;
    }
    // Each intermediate point moves with the button held.
    for (px, py) in path.iter().skip(1) {
        let dx = to_absolute(px - ox, w);
        let dy = to_absolute(py - oy, h);
        if !send_inputs(&[INPUT::mouse(MOUSEINPUT {
            dx,
            dy,
            mouseData: 0,
            flags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
            time: 0,
            dwExtraInfo: 0,
        })]) {
            return false;
        }
        if hold_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(hold_ms as u64));
        }
    }
    let (ex, ey) = *path.last().unwrap();
    let dx = to_absolute(ex - ox, w);
    let dy = to_absolute(ey - oy, h);
    send_inputs(&[INPUT::mouse(MOUSEINPUT {
        dx,
        dy,
        mouseData: 0,
        flags: button_flags(button, false),
        time: 0,
        dwExtraInfo: 0,
    })])
}

/// Integrity level RID of this process, for UIPI pre-checks.
pub fn own_integrity() -> u32 {
    process_integrity(unsafe { GetCurrentProcess() })
}

/// Read the process integrity RID out of its token.
///
/// `TOKEN_MANDATORY_LABEL` holds a `SID_AND_ATTRIBUTES`: a `PSID` pointer
/// followed by a `DWORD` of attributes. On x64 that is 8 + 4 bytes with the
/// trailing padding the C compiler would add.
pub fn process_integrity(proc_handle: HANDLE) -> u32 {
    let mut token: HANDLE = HANDLE::default();
    if !unsafe { OpenProcessToken(proc_handle, TOKEN_QUERY, &mut token) }.as_bool() {
        return u32::MAX;
    }
    let mut len = 0u32;
    unsafe {
        GetTokenInformation(token, TokenIntegrityLevel, std::ptr::null_mut(), 0, &mut len);
    }
    let mut buf = vec![0u8; len as usize];
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenIntegrityLevel,
            buf.as_mut_ptr() as *mut c_void,
            len,
            &mut len,
        )
    };
    unsafe {
        CloseHandle(token);
    }
    if !ok.as_bool() {
        return u32::MAX;
    }
    unsafe {
        let sid_and_attr = buf.as_ptr() as *const (usize, u32);
        (*sid_and_attr).1
    }
}

pub fn open_process_read(pid: u32) -> Option<HANDLE> {
    // Reading a token needs PROCESS_QUERY_INFORMATION; the limited variant is
    // the one that succeeds across integrity levels and on modern Windows.
    unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .ok()
    }
}

pub const WS_MINIMIZEBOX: u32 = 0x0002_0000;
pub const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
pub const WS_SYSMENU: u32 = 0x0008_0000;
pub const WS_THICKFRAME: u32 = 0x0004_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_CAPTION: u32 = 0x00C0_0000;

pub fn has_style(h: HWND, style: u32) -> bool {
    style_of(h) & style != 0
}

pub fn monitor_rect(h: HWND) -> Option<RECT> {
    unsafe {
        let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO::default();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut info)
            .as_bool()
            .then(|| info.rcMonitor)
    }
}

/// Size metrics for the title-bar buttons, used by `window-info`.
pub fn caption_metrics() -> (i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_CXSIZE),
            GetSystemMetrics(SM_CYSIZE),
            GetSystemMetrics(SM_CYCAPTION),
        )
    }
}

pub fn placement_of(h: HWND) -> Option<WINDOWPLACEMENT> {
    let mut wp = WINDOWPLACEMENT::default();
    wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
    unsafe { GetWindowPlacement(h, &mut wp as *mut WINDOWPLACEMENT) }
        .ok()
        .map(|_| wp)
}

/// Maximize via ShowWindow(SW_MAXIMIZE).
pub fn maximize(h: HWND) -> bool {
    unsafe { ShowWindow(h, SHOW_WINDOW_CMD(3)).as_bool() }
}

/// Restore via ShowWindow(SW_RESTORE).
pub fn restore_window(h: HWND) -> bool {
    unsafe { ShowWindow(h, SHOW_WINDOW_CMD(9)).as_bool() }
}

/// Minimize via ShowWindow(SW_MINIMIZE).
pub fn minimize_window(h: HWND) -> bool {
    unsafe { ShowWindow(h, SHOW_WINDOW_CMD(6)).as_bool() }
}

pub fn can_minimize(h: HWND) -> bool {
    has_style(h, WS_MINIMIZEBOX)
}

pub fn can_maximize(h: HWND) -> bool {
    has_style(h, WS_MAXIMIZEBOX)
}

pub fn can_close(h: HWND) -> bool {
    has_style(h, WS_SYSMENU)
}

/// Current window state: minimized / maximized / normal.
pub fn window_state(h: HWND) -> &'static str {
    if is_minimized(h) {
        "minimized"
    } else if is_zoomed(h) {
        "maximized"
    } else {
        "normal"
    }
}

/// The three title-bar button rectangles, in screen pixels, derived the way the
/// system draws them: the caption is `SM_CYCAPTION` tall, and the buttons sit
/// flush against the right edge in `SM_CXSIZE` steps. A window without the
/// matching style bit gets `None` for that button.
pub fn title_bar_buttons(h: HWND) -> Option<(Option<RECT>, Option<RECT>, Option<RECT>)> {
    let info = window_info(h)?;
    let r = info.rcWindow;
    let (cx, cy, _caption) = caption_metrics();
    if cx <= 0 || cy <= 0 || r.right <= r.left {
        return None;
    }
    let top = r.top;
    let bottom = r.top + cy;
    let close = RECT {
        left: r.right - cx,
        top,
        right: r.right,
        bottom,
    };
    let maximize = RECT {
        left: r.right - 2 * cx,
        top,
        right: r.right - cx,
        bottom,
    };
    let minimize = RECT {
        left: r.right - 3 * cx,
        top,
        right: r.right - 2 * cx,
        bottom,
    };
    Some((
        can_minimize(h).then_some(minimize),
        can_maximize(h).then_some(maximize),
        can_close(h).then_some(close),
    ))
}

/// `GetWindowPlacement().showCmd`, the flag Windows keeps for the last state.
pub fn placement_show_cmd(h: HWND) -> Option<u32> {
    placement_of(h).map(|p| p.showCmd)
}

pub fn close_posted(h: HWND) -> bool {
    post(h, WM_CLOSE_MSG, 0, 0)
}

/// `PrintWindow` into a caller-supplied DC, with the full-content flag so
/// DirectComposition/DirectX surfaces render too.
pub fn print_window(h: HWND, dc: HDC, flags: u32) -> bool {
    unsafe { PrintWindow(h, dc, flags).as_bool() }
}

/// Integrity-level check before real injection.
///
/// UIPI silently drops input from a lower-integrity process to a higher one, and
/// SendInput then returns a short count that looks like a filter problem. Doing
/// the comparison up front turns that into an explicit `blocked_by_uipi`.
///
/// Returns `None` when the target's level cannot be read (the process is gone or
/// access is denied), which callers treat as "unknown, try anyway".
pub fn uipi_blocked(handle: HWND) -> Option<bool> {
    let pid = process_id(handle);
    if pid == 0 {
        return None;
    }
    let proc = open_process_read(pid)?;
    let target = process_integrity(proc);
    unsafe {
        CloseHandle(proc);
    }
    if target == u32::MAX {
        return None;
    }
    Some(target > own_integrity())
}

// The GDI capture calls the stage-4 screenshot path needs. Referenced here so the
// feature gate is exercised and the types stay in scope.
#[allow(dead_code)]
fn _gdi_touch() {
    let hdc = unsafe { GetDC(HWND::default()) };
    let _ = unsafe { ReleaseDC(HWND::default(), hdc) };
    let _ = unsafe { CreateCompatibleDC(None) };
    let _ = unsafe { CreateCompatibleBitmap(hdc, 1, 1) };
    let _ = unsafe { DeleteObject(HGDIOBJ(std::ptr::null_mut())) };
    let _ = unsafe { DeleteDC(hdc) };
    let _ = unsafe {
        GetDIBits(
            hdc,
            HBITMAP(std::ptr::null_mut()),
            0,
            0,
            None,
            std::ptr::null_mut(),
            DIB_RGB_COLORS,
        )
    };
    let _ = unsafe {
        CreateDIBSection(
            hdc,
            std::ptr::null(),
            DIB_RGB_COLORS,
            std::ptr::null_mut(),
            None,
            0,
        )
    };
    let _ = unsafe { BitBlt(hdc, 0, 0, 0, 0, hdc, 0, 0, SRCCOPY) };
    let _ = unsafe { GetPixel(hdc, 0, 0) };
    let _ = unsafe { SetBkMode(hdc, TRANSPARENT) };
    let _ = CAPTUREBLT.0;
    let _ = BI_RGB.0;
    let _: BITMAPINFO = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER::default(),
        bmiColors: [RGBQUAD::default()],
    };
}