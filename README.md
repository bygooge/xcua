# xcua — 全 Rust 单文件 Windows 桌面控制 CLI

给 AI agent 用的 Windows 桌面控制命令行：**全 Rust 单文件**，OCR 引擎与模型内嵌，
零运行时依赖，每个命令输出一行 JSON。

```
xcua.exe   约 40 MB   （自带 PP-OCR 引擎 + 模型，单个文件即可运行）
```

> **v0.2.0**：把原「Rust 前端 xcua + C# 后端 pcc.exe」合并为单一 Rust exe。
> 所有 Win32 / UIA / WinRT 调用经 `windows` crate 直接完成，不再需要 `pcc.exe`、
> `pcc-ocr-rust.exe`、`ocr-models` 等外部文件；旧版 v0.1.0 的 Release 资产不适用于本版。

## 为什么要有它

Windows 上的桌面观察与操作（窗口枚举、截图、OCR、UIA、键鼠注入）通常散落在多套工具里，
且大多输出给人读的文本。`xcua` 把它们收进一个单文件 CLI，统一给 agent 返回结构化 JSON：

```json
{"ok":true,"command":"ocr","data":{"matched":"此电脑","screen":{"x":48,"y":81},
"opensky":{"x":25,"y":75},"rect":{"x":20,"y":68,"w":57,"h":27},"score":0.981,"matches":1},"error":null}
```

## 下载即用

从 [Releases](https://github.com/bygooge/xcua/releases/latest) 下载 `xcua.exe`，放到任意目录
（可加入 PATH）直接运行，不需要任何其他文件：

```powershell
xcua --help
xcua windows
xcua shot --hwnd <h> --out shot.png
xcua ocr  --hwnd <h> --words
xcua observe --hwnd <h> --no-image
```

- 默认 OCR（`--engine rust`）把内嵌的 `pcc-ocr-rust.exe`、三个 ONNX 模型和字符表在首次使用时
  释放到 `%LOCALAPPDATA%\xcua-rs\v0.2.0`，之后按文件大小判重直接复用。
- `--engine win` 走进程内 `Windows.Media.Ocr`（WinRT），需要系统装有中文 OCR 语言包；
  返回逐字词框，`score` 为 `null`。

## 命令速览

| 分类 | 命令 |
|---|---|
| 观察 | `windows` `bounds` `cursor` `foreground` `recipient` `probe` |
| 截图 / OCR | `shot` `ocr` `observe` |
| 输入 | `click` `move` `type` `key` `chord` `scroll` `drag` `paste` |
| UIA 控件 | `uia-tree` `uia-find` `uia-invoke` `uia-invoke-id` `uia-set` `uia-read` `uia-toggle` `uia-select` `uia-selectonly` `wait` `wait-absent` |
| 窗口状态 | `activate` `minimize` `restore` `maximize` `redraw` `close` `window-info` `uipi-check` `wait-window` `wait-window-absent` |

共 41 个命令，完整用法见 `xcua --help`。常用示例：

```powershell
# 观察
xcua windows                                    # 列出可见顶层窗口（handle/pid/class/title/pos/size）
xcua foreground                                 # 前台窗口
xcua probe --title Notepad --x 100 --y 100      # 该点下的子窗口链

# 截图与 OCR
xcua shot --title 微信 --capture auto --out wechat.png
xcua shot --title 记事本 --element "文本编辑器"    # 按 UIA 元素裁剪
xcua ocr  --title 记事本 --words | --find "保存" --norm
xcua ocr  --title 记事本 --engine win --words
xcua observe --title 记事本 --no-image          # bounds + uia_tree + ocr_words + image_base64 一次拿全

# 输入（默认 PostMessage 到后台窗口，不抢焦点；--input sendinput 改真实注入）
xcua click --title 记事本 --x 200 --y 150
xcua type  --title 记事本 --text "XCUA-TYPE-OK 中文测试"
xcua paste --title 微信 --text "要发的消息" --x 483 --y 732
xcua chord --title 记事本 --vk 65 --mods 162 --input sendinput   # Ctrl+A

# UIA
xcua uia-tree --title 资源管理器 --depth 2
xcua uia-find --title 资源管理器 --name "文件"
xcua uia-invoke --title 资源管理器 --name "文件" --index 0
xcua uia-set --title 记事本 --name "文本编辑器" --text "hello"
xcua wait --title 记事本 --name "保存" --timeout 5000
```

## 输出契约

每个命令打印**一行** JSON：

```json
{"ok": true|false, "command": "...", "data": {...}|null, "error": "..."|null}
```

| 退出码 | 含义 |
|---|---|
| 0 | 成功 |
| 1 | 「未找到」（窗口不存在、OCR 没匹配到）——干净的答案，不是故障 |
| 2 | 用法错误（缺参数、参数越界） |
| 3 | 底层失败（截屏失败、元素不存在等） |

「未找到」与「出错」分开：`ocr --find "不存在的词"` 返回 `ok:true, found:false`；
窗口不存在则返回 `ok:false` + `error`，退出码 1。

## 从源码构建

仓库只含源码，OCR 资产（约 37 MB）走 Release 以保持轻量。首次构建前：

1. 从 [v0.2.0 Release](https://github.com/bygooge/xcua/releases/tag/v0.2.0) 下载
   `xcua-assets.zip`
2. 解压到仓库根目录，得到 `assets/`：

```
assets/
  pcc-ocr-rust.exe                  # 编译时内嵌进 xcua.exe（23 MB）
  ppocr_keys.txt                    # 字符表（32 KB）
  ocr-models/ch_PP-OCRv4_det_infer.onnx
  ocr-models/ch_PP-OCRv4_rec_infer.onnx
  ocr-models/ch_ppocr_mobile_v2.0_cls_infer.onnx
```

然后：

```powershell
cargo build --release      # → target\release\xcua.exe
cargo test                 # 15 个单测
```

- 依赖只有 `windows = "0.58"` 与 `png = "0.17"`；JSON 输出手写，不引 serde。
- 作者本机用 `stable-x86_64-pc-windows-gnu` + WinLibs MinGW(UCRT) 链接器（因无 MSVC 工具链），
  `.cargo/config.toml` 里配置 `linker = "gcc"` 与 `+crt-static`；用 MSVC 工具链构建时可去掉该配置。
- 首次拉 crate 依赖直连 crates.io，需要的网络代理自行在命令里注入，不要写进全局配置。

## 代码结构

```
src/
  main.rs      命令分发、DPI 感知、JSON 输出、退出码、--help
  json.rs      手写 JSON 输出器（零依赖）+ Envelope
  native.rs    Win32 封装：P/Invoke、剪贴板、SendInput、UIPI、窗口状态
  observe.rs   观察命令：windows/bounds/cursor/foreground/recipient/probe + Target 解析
  input.rs     输入与窗口状态命令（PostMessage + SendInput 双路径）
  shot.rs      截图：PrintWindow / WGC / CopyFromScreen + 黑图检测 + PNG + base64 + element 裁剪
  uia.rs       UIA COM 封装：单元管理、树遍历、runtime id、属性读取
  uia_cmd.rs   UIA 命令层：tree/find/invoke/set/read/toggle/select/wait
  ocr.rs       PP-OCR 子进程 + 内嵌资产释放 + observe 组合命令
  ocr_win.rs   Windows.Media.Ocr 进程内后端（WinRT）
```

## 已知限制

1. **`chord` 的 PostMessage 路径无法表达修饰键**：posted 键消息不携带键盘状态，`Ctrl+A` 会落成
   `a`。组合键请用 `--input sendinput`；`paste` 内部固定走注入。
2. **PostMessage 的 `sent:true` 不等于送达**：发完必须用 `ocr` / `shot` 回读确认。
3. **PostMessage 不触发重绘**：改完内容要 `redraw` 再截屏；也不合成双击。
4. **Chromium（Edge/Chrome）窗口 UIA 为空**：`observe` 会自动退化为「UIA 空 + OCR 有结果」。
5. **`--engine rapid`（Python RapidOCR）已移除**：新版不带 Python 依赖；与 rust 引擎共用同一套
   ONNX 模型与 ONNX Runtime。
6. **`--engine win` 局限**：逐字框、无 score，依赖中文 OCR 语言包。
7. 旧版 `observe-stdio` 协议已移除（只服务于旧前端）。

## License

MIT
