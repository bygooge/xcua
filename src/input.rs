//! Input and window-control commands.
//!
//! These forward to pcc's PostMessage path, which reaches a window without
//! bringing it to the foreground. That is the whole point: an agent can type into
//! a background window while the user keeps working. The trade-off is that pcc
//! reports success on投递 it cannot verify, so every command here returns the raw
//! pcc message and callers should read back (ocr/shot) to confirm.

use crate::json::{Envelope, Value};
use crate::observe::{self, Target};
use crate::pcc::Pcc;

/// Report pcc's exit status as an envelope, keeping its message.
fn report(command: &str, out: crate::pcc::Output) -> Envelope {
    if out.is_ok() {
        Envelope::ok(
            command,
            Value::obj(vec![
                ("sent", Value::Bool(true)),
                ("detail", Value::Str(out.message())),
            ]),
        )
    } else {
        Envelope::fail(command, out.message())
    }
}

fn run(pcc: &Pcc, command: &str, args: &[String]) -> Envelope {
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    match pcc.cli(&refs) {
        Ok(out) => report(command, out),
        Err(e) => Envelope::fail(command, e),
    }
}

/// `xcua click --title|--hwnd --x N --y N [--button left|right|middle] [--count N] [--hold ms] [--no-descend]`
pub fn click(pcc: &Pcc, args: &[String]) -> Envelope {
    let target = observe::parse_target(args);
    if target.is_empty() {
        return Envelope::fail("click", "need --title or --hwnd");
    }
    let x = match observe::opt_i64(args, "x") {
        Some(v) => v,
        None => return Envelope::fail("click", "need --x"),
    };
    let y = match observe::opt_i64(args, "y") {
        Some(v) => v,
        None => return Envelope::fail("click", "need --y"),
    };
    let mut a = vec!["click".to_string()];
    target.apply(&mut a);
    a.push("--x".into());
    a.push(x.to_string());
    a.push("--y".into());
    a.push(y.to_string());
    for key in ["button", "count", "hold"] {
        if let Some(v) = observe::opt_str(args, key) {
            a.push(format!("--{key}"));
            a.push(v);
        }
    }
    if observe::has_flag(args, "no-descend") {
        a.push("--no-descend".into());
    }
    // --input sendinput switches pcc to real injection instead of PostMessage.
    if let Some(v) = observe::opt_str(args, "input") {
        a.push("--input".into());
        a.push(v);
    }
    run(pcc, "click", &a)
}

/// `xcua move --title|--hwnd --x N --y N`
pub fn move_(pcc: &Pcc, args: &[String]) -> Envelope {
    let target = observe::parse_target(args);
    if target.is_empty() {
        return Envelope::fail("move", "need --title or --hwnd");
    }
    let (x, y) = match (observe::opt_i64(args, "x"), observe::opt_i64(args, "y")) {
        (Some(x), Some(y)) => (x, y),
        _ => return Envelope::fail("move", "need --x and --y"),
    };
    let mut a = vec!["move".to_string()];
    target.apply(&mut a);
    a.push("--x".into());
    a.push(x.to_string());
    a.push("--y".into());
    a.push(y.to_string());
    if let Some(v) = observe::opt_str(args, "input") {
        a.push("--input".into());
        a.push(v);
    }
    run(pcc, "move", &a)
}

/// `xcua type --title|--hwnd --text S [--hold ms]`
pub fn type_text(pcc: &Pcc, args: &[String]) -> Envelope {
    let target = observe::parse_target(args);
    if target.is_empty() {
        return Envelope::fail("type", "need --title or --hwnd");
    }
    let text = match observe::opt_str(args, "text") {
        Some(t) => t,
        None => return Envelope::fail("type", "need --text"),
    };
    let mut a = vec!["type".to_string()];
    target.apply(&mut a);
    a.push("--text".into());
    a.push(text);
    if let Some(h) = observe::opt_str(args, "hold") {
        a.push("--hold".into());
        a.push(h);
    }
    if let Some(v) = observe::opt_str(args, "input") {
        a.push("--input".into());
        a.push(v);
    }
    run(pcc, "type", &a)
}

/// `xcua key --title|--hwnd --vk N [--up]`
pub fn key(pcc: &Pcc, args: &[String]) -> Envelope {
    let target = observe::parse_target(args);
    if target.is_empty() {
        return Envelope::fail("key", "need --title or --hwnd");
    }
    let vk = match observe::opt_i64(args, "vk") {
        Some(v) => v,
        None => return Envelope::fail("key", "need --vk"),
    };
    let mut a = vec!["key".to_string()];
    target.apply(&mut a);
    a.push("--vk".into());
    a.push(vk.to_string());
    if observe::has_flag(args, "up") {
        a.push("--up".into());
    }
    if let Some(v) = observe::opt_str(args, "input") {
        a.push("--input".into());
        a.push(v);
    }
    run(pcc, "key", &a)
}

/// `xcua chord --title|--hwnd --vk N --mods vk,vk [--extended]`
pub fn chord(pcc: &Pcc, args: &[String]) -> Envelope {
    let target = observe::parse_target(args);
    if target.is_empty() {
        return Envelope::fail("chord", "need --title or --hwnd");
    }
    let vk = match observe::opt_i64(args, "vk") {
        Some(v) => v,
        None => return Envelope::fail("chord", "need --vk"),
    };
    let mods = match observe::opt_str(args, "mods") {
        Some(m) => m,
        None => return Envelope::fail("chord", "need --mods"),
    };
    let mut a = vec!["chord".to_string()];
    target.apply(&mut a);
    a.push("--vk".into());
    a.push(vk.to_string());
    a.push("--mods".into());
    a.push(mods);
    if observe::has_flag(args, "extended") {
        a.push("--extended".into());
    }
    if let Some(v) = observe::opt_str(args, "input") {
        a.push("--input".into());
        a.push(v);
    }
    run(pcc, "chord", &a)
}

/// `xcua scroll --title|--hwnd --x N --y N --delta N`
pub fn scroll(pcc: &Pcc, args: &[String]) -> Envelope {
    let target = observe::parse_target(args);
    if target.is_empty() {
        return Envelope::fail("scroll", "need --title or --hwnd");
    }
    let (x, y, delta) = match (
        observe::opt_i64(args, "x"),
        observe::opt_i64(args, "y"),
        observe::opt_i64(args, "delta"),
    ) {
        (Some(x), Some(y), Some(d)) => (x, y, d),
        _ => return Envelope::fail("scroll", "need --x, --y and --delta"),
    };
    let mut a = vec!["scroll".to_string()];
    target.apply(&mut a);
    a.push("--x".into());
    a.push(x.to_string());
    a.push("--y".into());
    a.push(y.to_string());
    a.push("--delta".into());
    a.push(delta.to_string());
    if let Some(v) = observe::opt_str(args, "input") {
        a.push("--input".into());
        a.push(v);
    }
    run(pcc, "scroll", &a)
}

/// `xcua drag --title|--hwnd --path "x1,y1;x2,y2;..." [--button] [--hold ms]`
pub fn drag(pcc: &Pcc, args: &[String]) -> Envelope {
    let target = observe::parse_target(args);
    if target.is_empty() {
        return Envelope::fail("drag", "need --title or --hwnd");
    }
    let path = match observe::opt_str(args, "path") {
        Some(p) => p,
        None => return Envelope::fail("drag", "need --path"),
    };
    let mut a = vec!["drag".to_string()];
    target.apply(&mut a);
    a.push("--path".into());
    a.push(path);
    for k in ["button", "hold"] {
        if let Some(v) = observe::opt_str(args, k) {
            a.push(format!("--{k}"));
            a.push(v);
        }
    }
    if observe::has_flag(args, "no-descend") {
        a.push("--no-descend".into());
    }
    run(pcc, "drag", &a)
}

/// `xcua activate --title|--hwnd`
pub fn activate(pcc: &Pcc, target: &Target) -> Envelope {
    if target.is_empty() {
        return Envelope::fail("activate", "need --title or --hwnd");
    }
    let mut a = vec!["activate".to_string()];
    target.apply(&mut a);
    run(pcc, "activate", &a)
}

/// `xcua minimize --title|--hwnd`
pub fn minimize(pcc: &Pcc, target: &Target) -> Envelope {
    if target.is_empty() {
        return Envelope::fail("minimize", "need --title or --hwnd");
    }
    let mut a = vec!["minimize".to_string()];
    target.apply(&mut a);
    run(pcc, "minimize", &a)
}

/// `xcua restore --title|--hwnd`
pub fn restore(pcc: &Pcc, target: &Target) -> Envelope {
    if target.is_empty() {
        return Envelope::fail("restore", "need --title or --hwnd");
    }
    let mut a = vec!["restore".to_string()];
    target.apply(&mut a);
    run(pcc, "restore", &a)
}

/// `xcua redraw --title|--hwnd [--frame]`
pub fn redraw(pcc: &Pcc, target: &Target, frame: bool) -> Envelope {
    if target.is_empty() {
        return Envelope::fail("redraw", "need --title or --hwnd");
    }
    let mut a = vec!["redraw".to_string()];
    target.apply(&mut a);
    if frame {
        a.push("--frame".into());
    }
    run(pcc, "redraw", &a)
}

/// `xcua wait --title|--hwnd --name S [--timeout ms] [--poll ms]`
pub fn wait(pcc: &Pcc, args: &[String], absent: bool) -> Envelope {
    let target = observe::parse_target(args);
    if target.is_empty() {
        return Envelope::fail("wait", "need --title or --hwnd");
    }
    let name = match observe::opt_str(args, "name") {
        Some(n) => n,
        None => return Envelope::fail("wait", "need --name"),
    };
    let cmd = if absent { "wait-absent" } else { "wait" };
    let mut a = vec![cmd.to_string()];
    target.apply(&mut a);
    a.push("--name".into());
    a.push(name);
    for k in ["timeout", "poll"] {
        if let Some(v) = observe::opt_str(args, k) {
            a.push(format!("--{k}"));
            a.push(v);
        }
    }
    run(pcc, cmd, &a)
}

/// `xcua uia-invoke --title|--hwnd --name S [--index N] [--any-name]`
pub fn uia_invoke(pcc: &Pcc, args: &[String]) -> Envelope {
    uia_pattern(pcc, args, "uia-invoke", "invoke")
}

/// `xcua paste --title|--hwnd --text S [--x N --y N]`
///
/// One reliable paste: set the clipboard, optionally click to focus, then send
/// Ctrl+V through real injection. This is the path a self-drawn chat input
/// accepts when posted WM_CHAR does not land. Ctrl+V is VK 86 with Ctrl (162);
/// injection needs the window foreground, so pcc activates it first.
pub fn paste(pcc: &Pcc, args: &[String]) -> Envelope {
    let target = observe::parse_target(args);
    if target.is_empty() {
        return Envelope::fail("paste", "need --title or --hwnd");
    }
    let text = match observe::opt_str(args, "text") {
        Some(t) => t,
        None => return Envelope::fail("paste", "need --text"),
    };

    // 1. Put the text on the clipboard.
    let mut set = vec!["set-clipboard".to_string(), "--text".into(), text.clone()];
    let refs: Vec<&str> = set.iter().map(|s| s.as_str()).collect();
    match pcc.cli(&refs) {
        Ok(out) if out.is_ok() => {}
        Ok(out) => return Envelope::fail("paste", format!("set-clipboard: {}", out.message())),
        Err(e) => return Envelope::fail("paste", e),
    }

    // 2. Optional click to focus the input. Without --x/--y the caller has
    //    already focused it, or the window keeps whatever it had.
    if let (Some(x), Some(y)) = (observe::opt_i64(args, "x"), observe::opt_i64(args, "y")) {
        let mut click = vec!["click".to_string()];
        target.apply(&mut click);
        click.push("--x".into());
        click.push(x.to_string());
        click.push("--y".into());
        click.push(y.to_string());
        click.push("--input".into());
        click.push("sendinput".into());
        let refs: Vec<&str> = click.iter().map(|s| s.as_str()).collect();
        if let Ok(out) = pcc.cli(&refs) {
            if !out.is_ok() {
                return Envelope::fail("paste", format!("focus click: {}", out.message()));
            }
        }
    }

    // 3. Ctrl+V through real injection. pcc activates the window first.
    let mut chord = vec!["chord".to_string()];
    target.apply(&mut chord);
    chord.push("--vk".into());
    chord.push("86".into()); // V
    chord.push("--mods".into());
    chord.push("162".into()); // CONTROL
    chord.push("--input".into());
    chord.push("sendinput".into());
    let refs: Vec<&str> = chord.iter().map(|s| s.as_str()).collect();
    match pcc.cli(&refs) {
        Ok(out) if out.is_ok() => Envelope::ok(
            "paste",
            Value::obj(vec![
                ("sent", Value::Bool(true)),
                ("chars", Value::Int(text.chars().count() as i64)),
                ("detail", Value::Str(out.message())),
            ]),
        ),
        Ok(out) => Envelope::fail("paste", out.message()),
        Err(e) => Envelope::fail("paste", e),
    }
}

/// `xcua uia-invoke-id --title|--hwnd --runtimeid N`
///
/// Precise form: select by the runtime id that uia-tree/uia-find printed, with
/// no name ambiguity. The id is valid only until the element is recreated, so a
/// miss means "re-list", not "try another control".
pub fn uia_invoke_id(pcc: &Pcc, args: &[String]) -> Envelope {
    let target = observe::parse_target(args);
    if target.is_empty() {
        return Envelope::fail("uia-invoke-id", "need --title or --hwnd");
    }
    let rid = match observe::opt_i64(args, "runtimeid") {
        Some(v) => v,
        None => return Envelope::fail("uia-invoke-id", "need --runtimeid"),
    };
    let mut a = vec!["uia-invoke-id".to_string()];
    target.apply(&mut a);
    a.push("--runtimeid".into());
    a.push(rid.to_string());
    run(pcc, "uia-invoke-id", &a)
}

/// `xcua uia-set --title|--hwnd --name S --text T`
pub fn uia_set(pcc: &Pcc, args: &[String]) -> Envelope {
    let target = observe::parse_target(args);
    if target.is_empty() {
        return Envelope::fail("uia-set", "need --title or --hwnd");
    }
    let name = match observe::opt_str(args, "name") {
        Some(n) => n,
        None => return Envelope::fail("uia-set", "need --name"),
    };
    let text = match observe::opt_str(args, "text") {
        Some(t) => t,
        None => return Envelope::fail("uia-set", "need --text"),
    };
    let mut a = vec!["uia-set".to_string()];
    target.apply(&mut a);
    a.push("--name".into());
    a.push(name);
    a.push("--text".into());
    a.push(text);
    if let Some(i) = observe::opt_i64(args, "index") {
        a.push("--index".into());
        a.push(i.to_string());
    }
    run(pcc, "uia-set", &a)
}

/// `xcua uia-read --title|--hwnd --name S`
pub fn uia_read(pcc: &Pcc, args: &[String]) -> Envelope {
    uia_pattern(pcc, args, "uia-read", "read")
}

/// Shared plumbing for the uia-* verbs that take --name.
fn uia_pattern(pcc: &Pcc, args: &[String], command: &str, _kind: &str) -> Envelope {
    let target = observe::parse_target(args);
    if target.is_empty() {
        return Envelope::fail(command, "need --title or --hwnd");
    }
    let name = match observe::opt_str(args, "name") {
        Some(n) => n,
        None => return Envelope::fail(command, "need --name"),
    };
    let mut a = vec![command.to_string()];
    target.apply(&mut a);
    a.push("--name".into());
    a.push(name);
    if let Some(i) = observe::opt_i64(args, "index") {
        a.push("--index".into());
        a.push(i.to_string());
    }
    if observe::has_flag(args, "any-name") {
        a.push("--any-name".into());
    }
    run(pcc, command, &a)
}

/// `xcua uia-toggle` / `uia-select` / `uia-selectonly`
pub fn uia_toggle(pcc: &Pcc, args: &[String], command: &str) -> Envelope {
    uia_pattern(pcc, args, command, "toggle")
}
