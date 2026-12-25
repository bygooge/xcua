//! UIA command layer: tree, find, and the pattern verbs.
//!
//! Everything here works in the background against self-drawn controls that have
//! no child HWND. The verbs select an element by the same priority the original
//! used — runtime id, then name, then control type, then click point — with an
//! exact name match winning over a substring hit, because a substring-only
//! search let "加" reach "内存添加".
//!
//! Every UIA call happens inside one `with_uia` closure. A COM element is only
//! valid while its apartment is alive, so resolving an element in one call and
//! using it in another is a dangling pointer.

use crate::json::{Envelope, Value};
use crate::observe::{self, Target};
use crate::uia;
use windows::Win32::UI::Accessibility::{
    IUIAutomation, IUIAutomationElement, TreeScope_Descendants, UIA_InvokePatternId,
    UIA_SelectionItemPatternId, UIA_TogglePatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::Accessibility::{
    IUIAutomationInvokePattern, IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern,
    IUIAutomationValuePattern,
};

/// What the verbs act on. Resolved and used inside a single apartment.
enum Selector {
    RuntimeId(i64),
    Name { name: String, any_name: bool, index: i64 },
    ControlType { control_type: String, index: i64 },
    ClickPoint { x: i32, y: i32 },
}

fn selector_from(args: &[String]) -> Result<Selector, String> {
    if let Some(v) = observe::opt_i64(args, "runtimeid") {
        return Ok(Selector::RuntimeId(v));
    }
    if let Some(v) = observe::opt_str(args, "name") {
        return Ok(Selector::Name {
            name: v,
            any_name: observe::has_flag(args, "any-name"),
            index: observe::opt_i64(args, "index").unwrap_or(0),
        });
    }
    if let Some(v) = observe::opt_str(args, "controltype") {
        return Ok(Selector::ControlType {
            control_type: v,
            index: observe::opt_i64(args, "index").unwrap_or(0),
        });
    }
    if let (Some(x), Some(y)) = (
        observe::opt_i64(args, "clickpoint-x"),
        observe::opt_i64(args, "clickpoint-y"),
    ) {
        return Ok(Selector::ClickPoint {
            x: x as i32,
            y: y as i32,
        });
    }
    Err("need --runtimeid, --name, --controltype or --clickpoint-x/--clickpoint-y".into())
}

/// Resolve the top-level element for a target, inside an apartment.
fn top_element(client: &IUIAutomation, target: &Target) -> Result<IUIAutomationElement, String> {
    if let Some(h) = target.handle() {
        return uia::element_from_hwnd(client, h)
            .ok_or_else(|| format!("no UIA element for hwnd {}", h.0 as i64));
    }
    if let Some(t) = &target.title {
        return uia::element_from_title(client, t)
            .ok_or_else(|| format!("no visible window matching '{t}'"));
    }
    Err("need --title or --hwnd".into())
}

/// All descendants, once, reused by every selector.
fn descendants(
    client: &IUIAutomation,
    top: &IUIAutomationElement,
) -> Option<Vec<IUIAutomationElement>> {
    let cond = unsafe { client.CreateTrueCondition() }.ok()?;
    let all = unsafe { top.FindAll(TreeScope_Descendants, &cond) }.ok()?;
    let mut out = Vec::new();
    for i in 0..unsafe { all.Length() }.unwrap_or(0) {
        if let Ok(el) = unsafe { all.GetElement(i) } {
            out.push(el);
        }
    }
    Some(out)
}

/// Apply a selector to the already-resolved element list.
fn apply_selector(elements: &[IUIAutomationElement], sel: &Selector) -> Option<IUIAutomationElement> {
    match sel {
        Selector::RuntimeId(want) => elements
            .iter()
            .find(|el| uia::node_of(el, 0).runtime_id == *want)
            .cloned(),
        Selector::Name {
            name,
            any_name,
            index,
        } => {
            let needle = name.to_lowercase();
            let mut hits: Vec<(IUIAutomationElement, bool)> = Vec::new();
            for el in elements {
                let n = uia::name_of(el).to_lowercase();
                if n.contains(&needle) {
                    hits.push((el.clone(), n == needle));
                }
                if hits.len() >= 30 {
                    break;
                }
            }
            if hits.is_empty() {
                return None;
            }
            if !any_name {
                let exact: Vec<_> = hits.iter().filter(|(_, e)| *e).collect();
                if exact.len() == 1 {
                    return Some(exact[0].0.clone());
                }
            }
            let idx = (*index).max(0) as usize;
            hits.get(idx).map(|(e, _)| e.clone())
        }
        Selector::ControlType { control_type, index } => {
            let hits: Vec<_> = elements
                .iter()
                .filter(|el| uia::node_of(el, 0).control_type.eq_ignore_ascii_case(control_type))
                .cloned()
                .collect();
            let idx = (*index).max(0) as usize;
            hits.get(idx).cloned()
        }
        Selector::ClickPoint { x, y } => {
            let mut best: Option<(i64, IUIAutomationElement)> = None;
            for el in elements {
                let r = match unsafe { el.CurrentBoundingRectangle() } {
                    Ok(r) => r,
                    Err(_) => continue,
                };
                if *x < r.left || *x > r.right || *y < r.top || *y > r.bottom {
                    continue;
                }
                let area = ((r.right - r.left) as i64) * ((r.bottom - r.top) as i64);
                if best.as_ref().map(|(a, _)| area < *a).unwrap_or(true) {
                    best = Some((area, el.clone()));
                }
            }
            best.map(|(_, e)| e)
        }
    }
}

/// Run a verb that needs a resolved element, reporting "no element matched"
/// uniformly when the selector misses.
///
/// The selector and the verb both run inside one apartment: a UIA element is a
/// COM object that dies with its apartment, so resolving it in one call and
/// using it in the next is a use-after-uninitialize.
fn with_element<T: 'static>(
    command: &str,
    target: &Target,
    args: &[String],
    f: impl FnOnce(&IUIAutomationElement) -> T,
) -> Result<T, Envelope> {
    if target.is_empty() {
        return Err(Envelope::usage(command, "need --title or --hwnd"));
    }
    let sel = selector_from(args).map_err(|e| Envelope::usage(command, e))?;
    let outcome = uia::with_uia(|client| {
        let top = top_element(client, target).ok()?;
        let elements = descendants(client, &top)?;
        let el = apply_selector(&elements, &sel)?;
        Some(f(&el))
    })
    .flatten();
    outcome.ok_or_else(|| Envelope::not_found(command, "no element matched"))
}

/// `uia-tree` — list the subtree with depth/count caps.
pub fn tree(target: &Target, args: &[String]) -> Envelope {
    let command = "uia-tree";
    if target.is_empty() {
        return Envelope::usage(command, "need --title or --hwnd");
    }
    let depth = observe::opt_i64(args, "depth").unwrap_or(12).max(0);
    let max = observe::opt_i64(args, "max").unwrap_or(400).max(1) as usize;
    let result = uia::with_uia(|client| {
        let top = top_element(client, target).ok()?;
        Some(uia::walk(&top, client, depth, max))
    })
    .flatten();
    match result {
        Some(nodes) => {
            let json: Vec<Value> = nodes.iter().map(|n| n.to_json()).collect();
            Envelope::ok(
                command,
                Value::obj(vec![
                    ("count", Value::Int(nodes.len() as i64)),
                    ("nodes", Value::Array(json)),
                ]),
            )
        }
        None => Envelope::not_found(command, "no UIA tree available for that window"),
    }
}

/// `uia-find` — elements whose name contains the given text.
pub fn find(target: &Target, args: &[String]) -> Envelope {
    let command = "uia-find";
    if target.is_empty() {
        return Envelope::usage(command, "need --title or --hwnd");
    }
    let name = match observe::opt_str(args, "name") {
        Some(n) => n,
        None => return Envelope::usage(command, "need --name"),
    };
    let limit = observe::opt_i64(args, "limit").unwrap_or(20).max(1) as usize;
    let result = uia::with_uia(|client| {
        let top = top_element(client, target).ok()?;
        Some(uia::find_by_name(&top, client, &name, limit))
    })
    .flatten();
    match result {
        Some(hits) => {
            let json: Vec<Value> = hits.iter().map(|n| n.to_json()).collect();
            Envelope::ok(
                command,
                Value::obj(vec![
                    ("count", Value::Int(hits.len() as i64)),
                    ("hits", Value::Array(json)),
                ]),
            )
        }
        // Zero hits is a valid answer, not a failure.
        None => Envelope::ok(
            command,
            Value::obj(vec![
                ("count", Value::Int(0)),
                ("hits", Value::Array(vec![])),
            ]),
        ),
    }
}

/// `uia-invoke` / `uia-invoke-id` — press a control through InvokePattern.
pub fn invoke(target: &Target, args: &[String]) -> Envelope {
    let command = if observe::opt_i64(args, "runtimeid").is_some() {
        "uia-invoke-id"
    } else {
        "uia-invoke"
    };
    let outcome = with_element(command, target, args, |el| {
        let name = uia::name_of(el);
        let pattern: Option<IUIAutomationInvokePattern> =
            unsafe { el.GetCurrentPatternAs(UIA_InvokePatternId) }.ok();
        match pattern {
            Some(p) => match unsafe { p.Invoke() } {
                Ok(()) => Ok((name, true)),
                Err(e) => Err(format!("Invoke failed: {e}")),
            },
            None => Err("element has no InvokePattern".to_string()),
        }
    });
    match outcome {
        Ok(Ok((name, _))) => Envelope::ok(
            command,
            Value::obj(vec![
                ("invoked", Value::Bool(true)),
                ("name", Value::Str(name)),
                ("detail", Value::Str("InvokePattern.Invoke() returned".into())),
            ]),
        ),
        Ok(Err(e)) => Envelope::fail(command, e),
        Err(e) => e,
    }
}

/// `uia-set` — write text through ValuePattern and read it back.
pub fn set_value(target: &Target, args: &[String]) -> Envelope {
    let command = "uia-set";
    let text = match observe::opt_str(args, "text") {
        Some(t) => t,
        None => return Envelope::usage(command, "need --text"),
    };
    let outcome = with_element(command, target, args, |el| {
        let name = uia::name_of(el);
        let pattern: Option<IUIAutomationValuePattern> =
            unsafe { el.GetCurrentPatternAs(UIA_ValuePatternId) }.ok();
        let vp = match pattern {
            Some(p) => p,
            None => return Err("element has no ValuePattern".to_string()),
        };
        let read_only = unsafe { vp.CurrentIsReadOnly() }
            .map(|v| v.as_bool())
            .unwrap_or(false);
        if read_only {
            return Err("element is read-only".to_string());
        }
        let value = windows::core::BSTR::from(text.as_str());
        if unsafe { vp.SetValue(&value) }.is_err() {
            return Err("SetValue failed".to_string());
        }
        // SetValue returning only means the call returned; read back what the
        // provider actually stored.
        Ok((name, uia::node_of(el, 0).value))
    });
    match outcome {
        Ok(Ok((name, after))) if after == text => Envelope::ok(
            command,
            Value::obj(vec![
                ("set", Value::Bool(true)),
                ("name", Value::Str(name)),
                ("verified", Value::Bool(true)),
            ]),
        ),
        Ok(Ok((_, after))) => Envelope::fail(
            command,
            format!("value-mismatch: reads back '{after}' instead of '{text}'"),
        ),
        Ok(Err(e)) => Envelope::fail(command, e),
        Err(e) => e,
    }
}

/// `uia-read` — the element's value, or its name when it exposes none.
pub fn read(target: &Target, args: &[String]) -> Envelope {
    let command = "uia-read";
    let outcome = with_element(command, target, args, |el| {
        let node = uia::node_of(el, 0);
        let value = if node.value.is_empty() {
            node.name.clone()
        } else {
            node.value.clone()
        };
        (node.name, value, node.control_type)
    });
    match outcome {
        Ok((name, value, role)) => Envelope::ok(
            command,
            Value::obj(vec![
                ("name", Value::Str(name)),
                ("value", Value::Str(value)),
                ("role", Value::Str(role)),
            ]),
        ),
        Err(e) => e,
    }
}

/// `uia-toggle` — checkbox / expand-collapse.
pub fn toggle(target: &Target, args: &[String]) -> Envelope {
    let command = "uia-toggle";
    let outcome = with_element(command, target, args, |el| {
        let name = uia::name_of(el);
        let pattern: Option<IUIAutomationTogglePattern> =
            unsafe { el.GetCurrentPatternAs(UIA_TogglePatternId) }.ok();
        match pattern {
            Some(p) => match unsafe { p.Toggle() } {
                Ok(()) => Ok(name),
                Err(e) => Err(format!("Toggle failed: {e}")),
            },
            None => Err("element has no TogglePattern".to_string()),
        }
    });
    match outcome {
        Ok(Ok(name)) => Envelope::ok(
            command,
            Value::obj(vec![
                ("toggled", Value::Bool(true)),
                ("name", Value::Str(name)),
            ]),
        ),
        Ok(Err(e)) => Envelope::fail(command, e),
        Err(e) => e,
    }
}

/// `uia-select` / `uia-selectonly` — select without invoking.
pub fn select(target: &Target, args: &[String], command: &str) -> Envelope {
    let outcome = with_element(command, target, args, |el| {
        let name = uia::name_of(el);
        let pattern: Option<IUIAutomationSelectionItemPattern> =
            unsafe { el.GetCurrentPatternAs(UIA_SelectionItemPatternId) }.ok();
        match pattern {
            Some(p) => match unsafe { p.Select() } {
                Ok(()) => Ok(name),
                Err(e) => Err(format!("Select failed: {e}")),
            },
            None => Err("element has no SelectionItemPattern".to_string()),
        }
    });
    match outcome {
        Ok(Ok(name)) => Envelope::ok(
            command,
            Value::obj(vec![
                ("selected", Value::Bool(true)),
                ("name", Value::Str(name)),
            ]),
        ),
        Ok(Err(e)) => Envelope::fail(command, e),
        Err(e) => e,
    }
}

/// `wait` / `wait-absent` — poll for a name to appear or disappear.
pub fn wait(target: &Target, args: &[String], absent: bool) -> Envelope {
    let command = if absent { "wait-absent" } else { "wait" };
    if target.is_empty() {
        return Envelope::usage(command, "need --title or --hwnd");
    }
    let name = match observe::opt_str(args, "name") {
        Some(n) => n,
        None => return Envelope::usage(command, "need --name"),
    };
    let timeout = observe::opt_i64(args, "timeout").unwrap_or(10_000).max(100) as u64;
    let poll = (observe::opt_i64(args, "poll").unwrap_or(150) as u64).clamp(10, timeout);
    let started = std::time::Instant::now();
    let mut attempts = 0u32;
    let needle = name.to_lowercase();
    loop {
        attempts += 1;
        // One apartment per poll: the previous iteration's elements are dead by
        // the time this one starts, so nothing crosses between them.
        let found = uia::with_uia(|client| {
            let top = top_element(client, target).ok()?;
            let elements = descendants(client, &top)?;
            elements
                .iter()
                .map(|el| uia::name_of(el))
                .find(|n| n.to_lowercase().contains(&needle))
        })
        .flatten();
        let present = found.is_some();
        if present != absent {
            return Envelope::ok(
                command,
                Value::obj(vec![
                    ("found", Value::Bool(present)),
                    ("name", Value::Str(found.unwrap_or_default())),
                    ("attempts", Value::Int(attempts as i64)),
                    ("elapsed_ms", Value::Int(started.elapsed().as_millis() as i64)),
                ]),
            );
        }
        if started.elapsed().as_millis() as u64 >= timeout {
            return Envelope::fail(
                command,
                format!(
                    "timeout after {timeout}ms ({attempts} polls): waiting for '{name}' to {}",
                    if absent { "disappear" } else { "appear" }
                ),
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(poll));
    }
}