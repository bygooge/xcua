//! xcua — all-Rust desktop control, one JSON line per command.
//!
//! This build replaces the old split design (Rust front end + C# pcc.exe).
//! Every Win32 call now lives in this binary through the `windows` crate, and
//! the envelope shape is unchanged: {"ok":..,"command":..,"data":..,"error":..}.
//!
//! Exit codes: 0 success / 1 not found / 2 usage / 3 backend failure.

mod input;
mod json;
mod native;
mod observe;
mod ocr;
mod ocr_win;
mod shot;
mod uia;
mod uia_cmd;

use json::Envelope;
use std::process::ExitCode;

const USAGE: &str = "\
xcua — JSON desktop control (all-Rust, no pcc.exe)

观察 (observe)
  xcua windows                              列出可见顶层窗口
  xcua bounds                               主屏几何（物理像素）
  xcua cursor                               当前指针位置
  xcua foreground                           前台窗口 handle/pid/class/title
  xcua recipient --title|--hwnd             解析真实焦点接收控件
  xcua probe --title|--hwnd --x N --y N     该点下的子窗口链

截图与 OCR
  xcua shot [--title|--hwnd] [--region x,y,w,h] [--out f] [--base64]
        [--element name] [--capture auto|printwindow|wgc|screen]
  xcua ocr  [--title|--hwnd|--region x,y,w,h] [--words | --find S [--index N]]
        [--norm] [--engine rust|win] [--capture auto|printwindow|wgc|screen]
  xcua observe --title|--hwnd [--no-image] [--capture MODE]
        bounds + uia_tree + ocr_words + image_base64 一次拿全

输入 (默认 PostMessage 到后台窗口，不抢焦点；--input sendinput 改真实注入)
  xcua click --title|--hwnd --x N --y N [--button left|right|middle] [--count N]
  xcua move  --title|--hwnd --x N --y N
  xcua type  --title|--hwnd --text S [--interval ms]
  xcua key   --title|--hwnd --vk N [--up] [--extended]
  xcua chord --title|--hwnd --vk N --mods vk,vk [--extended]
  xcua scroll --title|--hwnd --x N --y N --delta N   (sendinput 只读 --delta)
  xcua drag  --title|--hwnd --path \"x1,y1;x2,y2;...\" [--button] [--hold ms]
  xcua paste --title|--hwnd --text S [--x N --y N]

UIA 控件
  xcua uia-tree --title|--hwnd [--depth N] [--max N]
  xcua uia-find --title|--hwnd --name S [--limit N]
  xcua uia-invoke    --title|--hwnd (--name S | --runtimeid N) [--index N] [--any-name]
  xcua uia-invoke-id --title|--hwnd --runtimeid N
  xcua uia-set    --title|--hwnd --name S --text T
  xcua uia-read   --title|--hwnd --name S
  xcua uia-toggle / uia-select / uia-selectonly --title|--hwnd --name S
  xcua wait / wait-absent --title|--hwnd --name S [--timeout ms] [--poll ms]

窗口状态
  xcua activate / minimize / restore / maximize --title|--hwnd
  xcua redraw --title|--hwnd [--frame]
  xcua close  --title|--hwnd
  xcua window-info --title|--hwnd
  xcua uipi-check  --title|--hwnd
  xcua wait-window / wait-window-absent --title|--hwnd [--timeout ms] [--poll ms]

全局
  --json          显式要求 JSON（默认就是 JSON，此旗标为兼容保留）
  -h, --help      显示本帮助
  XCUA_OCR         指定 pcc-ocr-rust.exe 的位置（默认用本 EXE 内嵌释放的引擎）

输出：每个命令打印一行 {\"ok\":..,\"command\":..,\"data\":..,\"error\":..}
退出码：0 成功 / 1 未找到 / 2 用法错误 / 3 底层失败

OCR 引擎：
  --engine rust（默认）内嵌 PP-OCR 引擎与模型，首次使用释放到
           %LOCALAPPDATA%\\xcua-rs\\v0.2.0，单个 xcua.exe 即可运行。
  --engine win   进程内 Windows.Media.Ocr（无子进程，中文不受代码页影响），
           需已安装中文 OCR 语言包；返回逐字词框，score 恒为 null。

注意：chord 的 PostMessage 路径无法可靠表达修饰键（posted 消息不携带键盘状态），
      Ctrl+A 等组合键请用 --input sendinput；paste 内部已固定用注入。";

fn main() -> ExitCode {
    // Physical pixels from the very first call: without this Windows
    // virtualises the process to 1536x864 on a 1920x1080 desktop and every
    // normalised coordinate lands in the wrong space.
    native::set_dpi_aware();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = run(&args);
    ExitCode::from(code as u8)
}

fn run(args: &[String]) -> u32 {
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return if args.is_empty() { 2 } else { 0 };
    }
    let command = match args.iter().find(|a| !a.starts_with('-')) {
        Some(c) => c.clone(),
        None => {
            emit(&Envelope::fail("init", "no command given"));
            return 2;
        }
    };
    let rest: Vec<String> = args
        .iter()
        .filter(|a| a.as_str() != command)
        .cloned()
        .collect();

    let envelope = dispatch(&command, &rest);
    emit(&envelope);
    envelope.exit_code()
}

fn dispatch(command: &str, args: &[String]) -> Envelope {
    let target = observe::parse_target(args);
    match command {
        "windows" | "ls" => observe::windows(),
        "bounds" => observe::bounds(),
        "cursor" => observe::cursor(),
        "foreground" => observe::foreground(),
        "recipient" => observe::recipient(&target),
        "probe" => match (observe::opt_i64(args, "x"), observe::opt_i64(args, "y")) {
            (Some(x), Some(y)) => observe::probe(&target, x as i32, y as i32),
            _ => Envelope::usage("probe", "need --x and --y"),
        },

        // input
        "click" => input::click(&target, args),
        "move" => input::move_(&target, args),
        "type" => input::type_text(&target, args),
        "key" => input::key(&target, args),
        "chord" => input::chord(&target, args),
        "scroll" => input::scroll(&target, args),
        "drag" => input::drag(&target, args),
        "paste" => input::paste(&target, args),

        // window state
        "activate" => input::activate(&target),
        "minimize" => input::minimize(&target),
        "restore" => input::restore(&target),
        "maximize" => input::maximize(&target),
        "redraw" => input::redraw(&target, args),
        "close" => input::close(&target),
        "window-info" => input::window_info(&target),
        "uipi-check" => input::uipi_check(&target),
        "wait-window" => input::wait_window(&target, args, false),
        "wait-window-absent" => input::wait_window(&target, args, true),

        // screenshot
        "shot" => shot::shot(
            &target,
            observe::opt_str(args, "region").as_deref(),
            observe::opt_str(args, "out").as_deref(),
            observe::has_flag(args, "base64"),
            observe::opt_str(args, "capture").as_deref().unwrap_or("auto"),
            observe::opt_str(args, "element").as_deref(),
        ),
        "ocr" => ocr::ocr(
            &target,
            observe::opt_str(args, "region").as_deref(),
            observe::has_flag(args, "words"),
            observe::opt_str(args, "find").as_deref(),
            observe::opt_i64(args, "index").unwrap_or(0),
            observe::has_flag(args, "norm"),
            observe::opt_str(args, "engine").as_deref().unwrap_or("auto"),
            observe::opt_str(args, "capture").as_deref().unwrap_or("auto"),
        ),
        "observe" => ocr::observe(&target, args),

        // UIA
        "uia-tree" => uia_cmd::tree(&target, args),
        "uia-find" => uia_cmd::find(&target, args),
        "uia-invoke" => uia_cmd::invoke(&target, args),
        "uia-invoke-id" => uia_cmd::invoke(&target, args),
        "uia-set" => uia_cmd::set_value(&target, args),
        "uia-read" => uia_cmd::read(&target, args),
        "uia-toggle" => uia_cmd::toggle(&target, args),
        "uia-select" => uia_cmd::select(&target, args, "uia-select"),
        "uia-selectonly" => uia_cmd::select(&target, args, "uia-selectonly"),
        "wait" => uia_cmd::wait(&target, args, false),
        "wait-absent" => uia_cmd::wait(&target, args, true),

        other => Envelope::fail(
            other,
            format!("unknown command '{other}'. Run `xcua --help` for the list."),
        ),
    }
}

fn emit(envelope: &Envelope) {
    println!("{}", envelope.to_string());
}