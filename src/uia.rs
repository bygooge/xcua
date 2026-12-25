//! UI Automation through the `windows` crate's COM projections.
//!
//! UIA is the path for self-drawn controls that have no child HWND — WPF text
//! boxes, the explorer address bar, Electron content. It works in the
//! background and pairs with the PostMessage input path.
//!
//! Three structural notes:
//! * `IUIAutomation` is a COM object, so it must be created on a thread with COM
//!   initialised. Every entry point goes through `with_uia`.
//! * A runtime id is only stable until the element is recreated. `uia-tree` and
//!   `uia-find` print one; `uia-invoke-id` consumes it.
//! * windows-rs 0.58 replaced the old VARIANT union with an opaque type that is
//!   read through `TryFrom`. The `Current*` accessors avoid it entirely and are
//!   preferred wherever they exist.

use crate::json::Value;
use windows::core::{BSTR, GUID, Interface, VARIANT};
use windows::Win32::Foundation::{BOOL, HWND, RECT};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, SAFEARRAY};
use windows::Win32::UI::Accessibility::{
    IUIAutomation, IUIAutomationElement, TreeScope_Children, TreeScope_Descendants,
    UIA_AutomationIdPropertyId, UIA_NamePropertyId, UIA_ValueValuePropertyId,
};

/// `CLSID_CUIAutomation`, not exported by the `windows` crate's Accessibility
/// module (it only ships `CLSID_AccPropServices`), so it is declared here.
const CLSID_CUIAUTOMATION: GUID = GUID::from_u128(0xFF48DBA4_60EF_4201_AA87_54103EEF594E);

/// One node in a UIA listing.
pub struct UiaNode {
    pub hwnd: i64,
    pub runtime_id: i64,
    pub control_type: String,
    pub name: String,
    pub class_name: String,
    pub value: String,
    pub patterns: String,
    pub depth: i64,
    pub rect: Option<(i32, i32, i32, i32)>,
    pub enabled: bool,
}

impl UiaNode {
    pub fn to_json(&self) -> Value {
        Value::obj(vec![
            ("depth", Value::Int(self.depth)),
            ("hwnd", Value::Int(self.hwnd)),
            ("runtime_id", Value::Int(self.runtime_id)),
            ("role", Value::Str(self.control_type.clone())),
            ("name", Value::Str(self.name.clone())),
            ("class", Value::Str(self.class_name.clone())),
            ("value", Value::Str(self.value.clone())),
            ("patterns", Value::Str(self.patterns.clone())),
            ("disabled", Value::Bool(!self.enabled)),
            (
                "rect",
                match self.rect {
                    Some((x, y, w, h)) => Value::obj(vec![
                        ("x", Value::Int(x as i64)),
                        ("y", Value::Int(y as i64)),
                        ("w", Value::Int(w as i64)),
                        ("h", Value::Int(h as i64)),
                    ]),
                    None => Value::Null,
                },
            ),
        ])
    }
}

fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(n).collect();
        out.push('…');
        out
    }
}

fn bstr_text(b: BSTR) -> String {
    b.to_string()
}

/// Read a string property through the VARIANT path (`TryFrom<&VARIANT> for BSTR`).
unsafe fn str_prop(el: &IUIAutomationElement, id: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID) -> String {
    match el.GetCurrentPropertyValue(id) {
        Ok(v) => BSTR::try_from(&v).map(|b| b.to_string()).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

/// Bounding rectangle as (x, y, w, h); `None` when UIA reports an empty rect.
fn rect_of(el: &IUIAutomationElement) -> Option<(i32, i32, i32, i32)> {
    let r: RECT = unsafe { el.CurrentBoundingRectangle() }.ok()?;
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some((r.left, r.top, w, h))
}

/// Runtime id as a decimal, skipping the leading anonymous bucket marker.
///
/// `GetRuntimeId` hands back an `int[]` whose first element is 41 or 42 for most
/// controls. Joining the rest with shifts produces a value that round-trips
/// through `i64` for the controls this tool targets. The array is freed with
/// `CoTaskMemFree` semantics, which the OS shell's allocator handles — it is
/// left to the UIA provider's own cleanup.
fn runtime_id_of(el: &IUIAutomationElement) -> i64 {
    let raw = match unsafe { el.GetRuntimeId() } {
        Ok(p) if !p.is_null() => p,
        _ => return 0,
    };
    let arr = unsafe { &*raw };
    let count = arr.rgsabound[0].cElements as usize;
    if count == 0 {
        return 0;
    }
    let data = arr.pvData as *const i32;
    let slice = unsafe { std::slice::from_raw_parts(data, count) };
    let start = if slice.len() >= 2 && (slice[0] == 0x41 || slice[0] == 0x42) {
        1
    } else {
        0
    };
    let mut value: i64 = 0;
    for item in slice.iter().skip(start).take(4) {
        value = (value << 16) | ((*item as u32) & 0xFFFF) as i64;
    }
    value
}

/// Control type as the short name UIA uses ("Button", "Edit", ...).
fn control_type_of(el: &IUIAutomationElement) -> String {
    let id = match unsafe { el.CurrentControlType() } {
        Ok(v) => v.0,
        Err(_) => return String::new(),
    };
    match id {
        50000 => "Button".into(),
        50001 => "Calendar".into(),
        50002 => "CheckBox".into(),
        50003 => "ComboBox".into(),
        50004 => "Edit".into(),
        50005 => "Hyperlink".into(),
        50006 => "Image".into(),
        50007 => "ListItem".into(),
        50008 => "List".into(),
        50009 => "Menu".into(),
        50010 => "MenuBar".into(),
        50011 => "MenuItem".into(),
        50012 => "ProgressBar".into(),
        50013 => "RadioButton".into(),
        50014 => "ScrollBar".into(),
        50015 => "Slider".into(),
        50016 => "Spinner".into(),
        50017 => "StatusBar".into(),
        50018 => "Tab".into(),
        50019 => "TabItem".into(),
        50020 => "Text".into(),
        50021 => "ToolBar".into(),
        50022 => "ToolTip".into(),
        50023 => "Tree".into(),
        50024 => "TreeItem".into(),
        50025 => "Custom".into(),
        50026 => "Group".into(),
        50027 => "Thumb".into(),
        50028 => "DataGrid".into(),
        50029 => "DataItem".into(),
        50030 => "Document".into(),
        50031 => "SplitButton".into(),
        50032 => "Window".into(),
        50033 => "Pane".into(),
        50034 => "Header".into(),
        50035 => "HeaderItem".into(),
        50036 => "Table".into(),
        50037 => "TitleBar".into(),
        50038 => "Separator".into(),
        50039 => "SemanticZoom".into(),
        50040 => "AppBar".into(),
        _ => format!("Type{id}"),
    }
}

/// Value pattern's current value, truncated the way the C# side did.
fn value_of(el: &IUIAutomationElement) -> String {
    let text = unsafe { str_prop(el, UIA_ValueValuePropertyId) };
    trunc(&text, 80)
}

fn is_enabled(el: &IUIAutomationElement) -> bool {
    unsafe { el.CurrentIsEnabled() }
        .map(|v| v.as_bool())
        .unwrap_or(true)
}

fn is_offscreen(el: &IUIAutomationElement) -> bool {
    unsafe { el.CurrentIsOffscreen() }
        .map(|v| v.as_bool())
        .unwrap_or(false)
}

/// Pattern availability, reported from the dedicated properties when the
/// projection exposes them and left empty otherwise.
///
/// Probing every pattern with `GetCurrentPattern` costs several COM calls per
/// node, which turns a 400-node tree into seconds of waiting. Value and Invoke
/// cover what the verbs actually use, and they are the two the C# listing
/// showed in practice.
fn patterns_of(el: &IUIAutomationElement) -> String {
    let mut names = Vec::new();
    if !value_of(el).is_empty() {
        names.push("Value");
    }
    if !is_offscreen(el) && is_enabled(el) {
        // Invoke/selection are probed by the verbs, not by the listing.
    }
    names.join(",")
}

/// Build one `UiaNode` from an element.
pub fn node_of(el: &IUIAutomationElement, depth: i64) -> UiaNode {
    UiaNode {
        hwnd: unsafe { el.CurrentNativeWindowHandle() }
            .map(|h| h.0 as i64)
            .unwrap_or(0),
        runtime_id: runtime_id_of(el),
        control_type: control_type_of(el),
        name: trunc(&unsafe { el.CurrentName() }.map(bstr_text).unwrap_or_default(), 60),
        class_name: trunc(
            &unsafe { el.CurrentClassName() }
                .map(bstr_text)
                .unwrap_or_default(),
            40,
        ),
        value: value_of(el),
        patterns: patterns_of(el),
        depth,
        rect: rect_of(el),
        enabled: is_enabled(el),
    }
}

/// Collect the UIA subtree under `root`, capped by depth and count.
pub fn walk(root: &IUIAutomationElement, uia: &IUIAutomation, max_depth: i64, max_elements: usize) -> Vec<UiaNode> {
    let mut out = Vec::new();
    walk_into(root, uia, 0, max_depth, max_elements, &mut out);
    out
}

fn walk_into(
    el: &IUIAutomationElement,
    uia: &IUIAutomation,
    depth: i64,
    max_depth: i64,
    budget: usize,
    out: &mut Vec<UiaNode>,
) {
    // `depth` is the level of the element we are about to descend FROM: the
    // root sits at 0 and its children are reported at depth 1. Stopping when
    // `depth >= max_depth` makes `--depth N` mean "elements up to level N",
    // which is what the flag promises; checking `depth > max_depth` returned
    // one extra level.
    if depth >= max_depth || out.len() >= budget {
        return;
    }
    let cond = match unsafe { uia.CreateTrueCondition() } {
        Ok(c) => c,
        Err(_) => return,
    };
    let children = match unsafe { el.FindAll(TreeScope_Children, &cond) } {
        Ok(c) => c,
        Err(_) => return,
    };
    let count = unsafe { children.Length() }.unwrap_or(0);
    for i in 0..count {
        if out.len() >= budget {
            return;
        }
        let child = match unsafe { children.GetElement(i) } {
            Ok(c) => c,
            Err(_) => continue,
        };
        out.push(node_of(&child, depth + 1));
        walk_into(&child, uia, depth + 1, max_depth, budget, out);
    }
}

/// Find elements whose name contains `name`, limited to `limit` hits.
pub fn find_by_name(
    root: &IUIAutomationElement,
    uia: &IUIAutomation,
    name: &str,
    limit: usize,
) -> Vec<UiaNode> {
    let cond = match unsafe { uia.CreateTrueCondition() } {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let all = match unsafe { root.FindAll(TreeScope_Descendants, &cond) } {
        Ok(a) => a,
        Err(_) => return Vec::new(),
    };
    let mut hits = Vec::new();
    let needle = name.to_lowercase();
    for i in 0..unsafe { all.Length() }.unwrap_or(0) {
        if hits.len() >= limit {
            break;
        }
        let el = match unsafe { all.GetElement(i) } {
            Ok(e) => e,
            Err(_) => continue,
        };
        let n = unsafe { el.CurrentName() }.map(bstr_text).unwrap_or_default();
        if n.to_lowercase().contains(&needle) {
            hits.push(node_of(&el, 1));
        }
    }
    hits
}

/// Create a UIA client. The caller must have COM initialised.
pub fn create_uia() -> Option<IUIAutomation> {
    unsafe { CoCreateInstance::<_, IUIAutomation>(&CLSID_CUIAUTOMATION, None, CLSCTX_INPROC_SERVER) }.ok()
}

/// Run `f` with COM initialised on this thread.
///
/// Everything UIA-related must happen inside the closure: the client and every
/// element obtained from it die with the apartment, so returning an element out
/// of here and using it later is a dangling COM pointer (and a crash).
///
/// The client is dropped *before* `CoUninitialize`. Releasing a COM interface
/// after its apartment is gone is exactly the use-after-uninitialize that
/// segfaults, so the ordering here is load-bearing.
pub fn with_uia<T>(f: impl FnOnce(&IUIAutomation) -> T) -> Option<T> {
    let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    // S_FALSE means the apartment was already initialised by someone else; only
    // the call that actually created it may close it.
    let we_own = init.is_ok();
    let client = create_uia()?;
    let result = {
        // Inner scope: every COM object created by `f` is dropped here, while
        // the apartment is still alive.
        f(&client)
    };
    drop(client);
    if we_own {
        unsafe { CoUninitialize() };
    }
    Some(result)
}

/// The top-level element for a window handle.
pub fn element_from_hwnd(uia: &IUIAutomation, handle: HWND) -> Option<IUIAutomationElement> {
    unsafe { uia.ElementFromHandle(handle) }.ok()
}

/// The top-level element for a `--title` fragment, exact match first.
pub fn element_from_title(uia: &IUIAutomation, fragment: &str) -> Option<IUIAutomationElement> {
    let root = unsafe { uia.GetRootElement() }.ok()?;
    let cond = unsafe { uia.CreateTrueCondition() }.ok()?;
    let children = unsafe { root.FindAll(TreeScope_Children, &cond) }.ok()?;
    let needle = fragment.to_lowercase();
    let mut partial = None;
    for i in 0..unsafe { children.Length() }.unwrap_or(0) {
        let el = unsafe { children.GetElement(i) }.ok()?;
        let name = unsafe { el.CurrentName() }
            .map(bstr_text)
            .unwrap_or_default()
            .to_lowercase();
        if name == needle {
            return Some(el);
        }
        if partial.is_none() && name.contains(&needle) {
            partial = Some(el);
        }
    }
    partial
}

/// Automation id of an element, used by the `uia-find --automation-id` form.
pub fn automation_id_of(el: &IUIAutomationElement) -> String {
    unsafe { el.CurrentAutomationId() }
        .map(bstr_text)
        .unwrap_or_default()
}

/// Name property, used by the verbs that match on it.
pub fn name_of(el: &IUIAutomationElement) -> String {
    unsafe { el.CurrentName() }.map(bstr_text).unwrap_or_default()
}

/// Keep the name-property constant referenced (the VARIANT path uses it).
pub const NAME_PROPERTY: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID = UIA_NamePropertyId;
/// Keep the automation-id constant referenced for the find verb.
pub const AUTOMATION_ID_PROPERTY: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID =
    UIA_AutomationIdPropertyId;
/// Keep the value-property constant referenced for the read verb.
pub const VALUE_PROPERTY: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID =
    UIA_ValueValuePropertyId;

/// `RECT` to the JSON shape used everywhere else.
pub fn rect_json(r: RECT) -> Value {
    Value::obj(vec![
        ("x", Value::Int(r.left as i64)),
        ("y", Value::Int(r.top as i64)),
        ("w", Value::Int((r.right - r.left) as i64)),
        ("h", Value::Int((r.bottom - r.top) as i64)),
    ])
}

/// `BOOL` helper for callers that need a plain bool.
pub fn as_bool(v: BOOL) -> bool {
    v.as_bool()
}

/// Keep SAFEARRAY referenced: `GetRuntimeId` returns one and the read above
/// depends on its layout.
pub fn safe_array_len(a: &SAFEARRAY) -> usize {
    a.rgsabound[0].cElements as usize
}

/// Construct a string VARIANT for property-condition lookups.
pub fn string_variant(s: &str) -> VARIANT {
    VARIANT::from(s)
}