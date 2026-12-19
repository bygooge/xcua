//! xcua — a JSON front end for pcc.exe.
//!
//! Every command prints one JSON envelope and exits 0 on success, 1 on a clean
//! "not found", 2 on a usage error and 3 when pcc itself failed. That makes xcua
//! safe to call from any agent: parse stdout, branch on `ok`.

mod input;
mod json;
mod observe;
mod parse;
mod pcc;

use json::{Envelope, Value};
use pcc::Pcc;
use std::process::ExitCode;

const USAGE: &str = "\
xcua — JSON desktop control (wraps pcc.exe)

观察 (observe)
  xcua windows                              列出可见顶层窗口
  xcua bounds                               主屏几何（物理像素）
  xcua cursor                               当前指针位置
  xcua foreground                           前台窗口 handle/pid
  xcua shot [--title|--hwnd] [--region x,y,w,h] [--out f] [--element name] [--base64]
  xcua ocr [--title|--hwnd|--region] [--words | --find S [--index N]] [--norm] [--engine rust|rapid|win]
  xcua uia-tree [--title|--hwnd] [--depth N] [--max N]
  xcua uia-find --title|--hwnd --name S
  xcua probe --title|--hwnd --x N --y N
  xcua recipient --title|--hwnd

输入 (input，默认 PostMessage 到后台窗口，不抢焦点)
  xcua click --title|--hwnd --x N --y N [--button left|right|middle] [--count N] [--input sendinput]
  xcua move  --title|--hwnd --x N --y N [--input sendinput]
  xcua type  --title|--hwnd --text S [--input sendinput]
  xcua key   --title|--hwnd --vk N [--up] [--input sendinput]
  xcua chord --title|--hwnd --vk N --mods vk,vk [--extended] [--input sendinput]
  xcua scroll --title|--hwnd --x N --y N --delta N [--input sendinput]
  xcua drag  --title|--hwnd --path \"x1,y1;x2,y2\" [--button] [--hold ms]
  xcua paste --title|--hwnd --text S [--x N --y N]   可靠粘贴：设剪贴板+可选点击聚焦+Ctrl+V

  --input sendinput 改用真 SendInput 注入（需窗口在前台，xcua 会先激活）。
  PostMessage 打不进的自绘控件（如微信输入框）用这个；也是可靠 paste 的底层。

UIA 控件
  xcua uia-invoke    --title|--hwnd --name S [--index N] [--any-name]
  xcua uia-invoke-id --title|--hwnd --runtimeid N     按 id 精确点（来自 uia-tree/find 的 id=）
  xcua uia-set    --title|--hwnd --name S --text T
  xcua uia-read   --title|--hwnd --name S
  xcua uia-toggle / uia-select / uia-selectonly --title|--hwnd --name S
  xcua wait / wait-absent --title|--hwnd --name S [--timeout ms] [--poll ms]

窗口状态
  xcua activate / minimize / restore --title|--hwnd
  xcua redraw --title|--hwnd [--frame]

全局
  --pcc <path>    pcc.exe 位置（默认：XCUA_PCC → 同级 pcc\\ → desktop-control 检出）
  --json          显式要求 JSON（默认就是 JSON，此旗标为兼容保留）
  -h, --help      显示本帮助

输出：每个命令打印一行 {\"ok\":..,\"command\":..,\"data\":..,\"error\":..}
退出码：0 成功 / 1 未找到 / 2 用法错误 / 3 pcc 失败";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = run(&args);
    ExitCode::from(code as u8)
}

/// Split the global flags off, then dispatch. Returns a process exit code.
fn run(args: &[String]) -> u32 {
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return if args.is_empty() { 2 } else { 0 };
    }
    let pcc_path = observe::opt_str(args, "pcc");
    let pcc = match Pcc::new(pcc_path.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            emit(&Envelope::fail("init", e));
            return 2;
        }
    };
    // The command name is the first non-flag argument.
    let command = match args.iter().position(|a| !a.starts_with('-')) {
        Some(i) => args[i].clone(),
        None => {
            emit(&Envelope::fail("init", "no command given"));
            return 2;
        }
    };
    let rest: Vec<String> = args
        .iter()
        .filter(|a| a.as_str() != command && !a.starts_with("--pcc"))
        .cloned()
        .collect();
    // Drop the value that followed --pcc if it leaked into rest.
    let rest: Vec<String> = if pcc_path.is_some() {
        let mut v = Vec::new();
        let mut skip_next = false;
        for a in &rest {
            if skip_next {
                skip_next = false;
                continue;
            }
            if a == "--pcc" {
                skip_next = true;
                continue;
            }
            v.push(a.clone());
        }
        v
    } else {
        rest
    };

    let target = observe::parse_target(&rest);
    let envelope = dispatch(&pcc, &command, &rest, &target);
    emit(&envelope);
    if envelope.ok {
        0
    } else if envelope
        .error
        .as_deref()
        .map(|e| e.contains("not found") || e.contains("no window"))
        .unwrap_or(false)
    {
        1
    } else {
        3
    }
}

fn dispatch(pcc: &Pcc, command: &str, args: &[String], target: &observe::Target) -> Envelope {
    match command {
        // observe
        "windows" | "ls" => observe::windows(pcc),
        "bounds" => observe::bounds(pcc),
        "cursor" => observe::cursor(pcc),
        "foreground" => observe::foreground(pcc),
        "shot" => observe::shot(
            pcc,
            target,
            observe::opt_str(args, "region").as_deref(),
            observe::opt_str(args, "out").as_deref(),
            observe::opt_str(args, "element").as_deref(),
            observe::has_flag(args, "base64"),
        ),
        "ocr" => observe::ocr(
            pcc,
            target,
            observe::opt_str(args, "region").as_deref(),
            observe::has_flag(args, "words"),
            observe::opt_str(args, "find").as_deref(),
            observe::opt_i64(args, "index"),
            observe::has_flag(args, "norm"),
            observe::opt_str(args, "engine").as_deref(),
        ),
        "uia-tree" => observe::uia_tree(
            pcc,
            target,
            observe::opt_i64(args, "depth"),
            observe::opt_i64(args, "max"),
        ),
        "uia-find" => match observe::opt_str(args, "name") {
            Some(n) => observe::uia_find(pcc, target, &n),
            None => Envelope::fail("uia-find", "need --name"),
        },
        "probe" => match (observe::opt_i64(args, "x"), observe::opt_i64(args, "y")) {
            (Some(x), Some(y)) => observe::probe(pcc, target, x, y),
            _ => Envelope::fail("probe", "need --x and --y"),
        },
        "recipient" => observe::recipient(pcc, target),

        // input
        "click" => input::click(pcc, args),
        "move" => input::move_(pcc, args),
        "type" => input::type_text(pcc, args),
        "key" => input::key(pcc, args),
        "chord" => input::chord(pcc, args),
        "scroll" => input::scroll(pcc, args),
        "drag" => input::drag(pcc, args),
        "paste" => input::paste(pcc, args),

        // uia verbs
        "uia-invoke" => input::uia_invoke(pcc, args),
        "uia-invoke-id" => input::uia_invoke_id(pcc, args),
        "uia-set" => input::uia_set(pcc, args),
        "uia-read" => input::uia_read(pcc, args),
        "uia-toggle" => input::uia_toggle(pcc, args, "uia-toggle"),
        "uia-select" => input::uia_toggle(pcc, args, "uia-select"),
        "uia-selectonly" => input::uia_toggle(pcc, args, "uia-selectonly"),
        "wait" => input::wait(pcc, args, false),
        "wait-absent" => input::wait(pcc, args, true),

        // window state
        "activate" => input::activate(pcc, target),
        "minimize" => input::minimize(pcc, target),
        "restore" => input::restore(pcc, target),
        "redraw" => input::redraw(pcc, target, observe::has_flag(args, "frame")),

        other => Envelope::fail(
            other,
            format!("unknown command '{other}'. Run `xcua --help` for the list."),
        ),
    }
}

fn emit(envelope: &Envelope) {
    println!("{}", envelope.to_string());
}