# xcua — pcc 的 JSON 前端

`xcua.exe` 是给 **agent** 用的桌面控制命令行：Rust 写的单文件，**零运行时依赖**，
每个命令输出一行 JSON。它不重新实现 Win32——内部调 `pcc.exe`，只把 pcc 给人看的
文本输出解析成结构化 JSON。

```
xcua.exe   360 KB   （pcc.exe 66 KB + pcc-ocr-rust.exe 22 MB 仍需在同处）
```

## 为什么要有它

`pcc.exe` 的输出是给人读的：

```
OK   '此电脑' at screen (48,81)  opensky (25,75)  rect=(20,68,57,27) score=0.981  [1 match(es), rust]
```

agent 要用得先解析这行字符串。`xcua` 直接给 JSON：

```json
{"ok":true,"command":"ocr","data":{"matched":"此电脑","screen":{"x":48,"y":81},
"opensky":{"x":25,"y":75},"rect":{"x":20,"y":68,"w":57,"h":27},"score":0.981,"matches":1},"error":null}
```

**价值在接口，不在能力**——能力全部来自 pcc。

## 与 pcc / cua 的关系

| | xcua | pcc | DSH `cua` |
|---|---|---|---|
| 输出 | **JSON** | 人读文本 | JS 对象 |
| 调用方 | 任何 agent（WorkrPi/AtomCode/脚本） | 任何 agent | **只有 DSH** |
| OCR | ✅（转调 pcc） | ✅ | ❌ 没有 |
| UIA | ✅（转调 pcc） | ✅ | ✅ 更深（菜单项/状态栏/disabled） |
| 输入 | PostMessage（后台） | PostMessage | SendInput（需前台） |
| 依赖 | 需要 pcc.exe 在同处 | 独立 | DSH 进程 |

**选型**：

- 在 DSH 里 → 标准控件用 `cua`（控件树更深），自绘用 pcc OCR，自绘输入框用 `cua paste`
- 在 WorkrPi 等其他 agent 里 → **xcua**（要 JSON）或直接 pcc（不介意解析文本）

## 构建

```powershell
cargo build --release        # → target\release\xcua.exe
cargo test --release         # 19 个解析器单测
```

### OCR 二进制与模型（clone 后需补）

仓库为了轻，**不含** 22MB 的 OCR 引擎和 16MB 的模型（它们走 GitHub Releases）。
clone 下来后，从 Releases 页下载这两个，放到 `pcc\` 下：

```
pcc\pcc-ocr-rust.exe          ← OCR 引擎
pcc\ocr-models\               ← PP-OCRv4 的 det/rec/cls 三个 .onnx
```

放好后 OCR 即可用（`xcua ocr --engine rust`）。没有它们时 `xcua` 的窗口/输入/UIA
命令仍可用，只是 OCR 会报「no OCR backend」。

`pcc.exe`（66KB，核心）随源码走，不需要单独下载。重编译 pcc 用 `build-pcc.ps1`。

产物在 `target\release\xcua.exe`。**它需要找到 pcc.exe**，查找顺序：

1. `--pcc <path>` 参数
2. `XCUA_PCC` 环境变量
3. `OPENSKY_PCC` 环境变量
4. `xcua.exe` 同级的 `pcc\pcc.exe` 或 `pcc.exe`
5. `C:\Users\xiaogu\Desktop\OH-WorkSpace\tools\desktop-control\pcc\pcc.exe`

想完全独立分发，把 `xcua.exe` 和 `pcc.exe`（+ OCR 三件套）放同一目录即可，
或设 `XCUA_PCC`。

## 命令

### 观察

```powershell
xcua windows                                    # 列出可见顶层窗口
xcua bounds                                     # 主屏几何（物理像素）
xcua cursor                                     # 当前指针位置
xcua foreground                                 # 前台窗口 handle/pid
xcua shot [--title|--hwnd] [--region x,y,w,h] [--out f] [--element name] [--base64]
xcua ocr [--title|--hwnd|--region] [--words | --find S [--index N]] [--norm] [--engine rust|rapid|win]
xcua uia-tree [--title|--hwnd] [--depth N] [--max N]
xcua uia-find --title|--hwnd --name S
xcua probe --title|--hwnd --x N --y N
xcua recipient --title|--hwnd
```

`shot --base64` 在 JSON 的 `data.base64` 里附 PNG 的 base64，agent 拿到可直接喂模型，
不必再读文件。`uia-tree` / `uia-find` 输出 `runtime_id`，供 `uia-invoke-id` 精确点。
2026-12-19 实测：base64 解码回 PNG 魔数正确；invoke-id 按 id 精确命中。

### 输入（PostMessage 到后台窗口，不抢焦点）

```powershell
xcua click  --title|--hwnd --x N --y N [--button left|right|middle] [--count N] [--hold ms]
xcua move   --title|--hwnd --x N --y N
xcua type   --title|--hwnd --text S
xcua key    --title|--hwnd --vk N [--up]
xcua chord  --title|--hwnd --vk N --mods vk,vk [--extended]
xcua scroll --title|--hwnd --x N --y N --delta N
xcua drag   --title|--hwnd --path "x1,y1;x2,y2" [--button] [--hold ms]
xcua paste  --title|--hwnd --text S [--x N --y N]
```

**`xcua paste`**（2026-12-19 新增）：一条龙可靠粘贴——设剪贴板 + 可选点击聚焦 + Ctrl+V。
这是自绘聊天输入框（微信）的正解：`type` 逐字符打不进，`paste` 一次性注入成功。
```powershell
xcua paste --title "微信" --text "要发的消息" --x 483 --y 732   # x/y 是输入框位置
```
内部三步：`set-clipboard` → `click --input sendinput`（带 x/y 时）→ `chord Ctrl+V --input sendinput`。
实测中文 + 全角标点无损（OCR 回读 0.993）。**英文 OCR 回读不准是 OCR 的连字符识别问题，不是 paste 失败**。

**`--input sendinput`**：改用真 SendInput 注入（xcua 会先激活窗口）。PostMessage
打不进的自绘控件（微信输入框等）用这个，也是可靠 paste 的底层。2026-12-19 实测
`type --input sendinput` 后台注入中文成功（OCR 回读 0.987/0.989）。

### UIA 控件

```powershell
xcua uia-invoke --title|--hwnd --name S [--index N] [--any-name]
xcua uia-invoke-id --title|--hwnd --runtimeid N     按 id 精确点（来自 uia-tree/find 的 runtime_id）
xcua uia-set    --title|--hwnd --name S --text T
xcua uia-read   --title|--hwnd --name S
xcua uia-toggle / uia-select / uia-selectonly --title|--hwnd --name S
xcua wait / wait-absent --title|--hwnd --name S [--timeout ms] [--poll ms]
```

`uia-tree` / `uia-find` 现在输出 `runtime_id`。按它精确点比按名字子串更准（无歧义）。
**注意**：runtime_id 只在元素存活期间有效，窗口重建就变；同一父元素的子部件（如滚动条
及其按钮）可能共享同一个 id，这是 UIA 本身的特性，此时配合 `--index` 或改用名字。

### 窗口状态

```powershell
xcua activate / minimize / restore --title|--hwnd
xcua redraw --title|--hwnd [--frame]
```

## 输出约定

每个命令打印**一行** JSON：

```json
{"ok": true|false, "command": "...", "data": {...}|null, "error": "..."|null}
```

退出码：

| 码 | 含义 |
|---|---|
| 0 | 成功 |
| 1 | 「未找到」（OCR 没匹配到、窗口不存在）——这是干净的答案，不是故障 |
| 2 | 用法错误（缺参数、找不到 pcc.exe） |
| 3 | pcc 本身失败 |

**「未找到」和「出错」要分开**：`ocr --find "不存在的词"` 返回 `ok:true` + `found:false`，
因为「屏幕上确实没有这个词」是有效信息。而 pcc 报错（窗口不存在）返回 `ok:false`。

## 实测记录（2026-12-19）

全部命令在本机验证通过：

| 命令 | 结果 |
|---|---|
| `windows` | 5 窗口，中文标题与负坐标 `pos.x:-9` 正确 |
| `bounds` | `{"width":1920,"height":1080}` |
| `cursor` / `foreground` | 正常 |
| `ocr --words` | 7 个框，rect/score/text 齐全 |
| `ocr --find --norm` | `此电脑` → screen(48,81) + opensky(25,75)，score 0.981 |
| `ocr --find`（未命中） | `ok:true` + `found:false` + 原因 |
| `probe` | `has_children:true` + 三级链（Progman→SHELLDLL_DefView→SysListView32） |
| `recipient` | 正常 |
| `uia-tree` | role/name/patterns/disabled 全解析，中文按钮名正确 |
| **`type` 后台中文输入** | **`XCUA-TYPE-OK 中文测试` 写入后台记事本，OCR 独立回读 0.993** |
| `click` / `chord`(Ctrl+A) / `key`(Enter) | 全部生效（文字高亮、换行） |
| `minimize` / `restore --title` | 最小化后按标题还原成功 |
| 缺参校验 | `need --title or --hwnd` |
| 窗口不存在 | 透传 pcc 的 `ERROR: no visible window matching`，退出码 1 |

单元测试 19 个全通过（覆盖五种 pcc 输出格式 + JSON 转义 + 中文保留）。

## 已知限制（继承自 pcc，不是 xcua 的 bug）

1. **`uia-find` / `uia-invoke` 不支持 `--hwnd`**，只认 `--title`。多个同名窗口
   （如记事本主窗口 + 保存对话框）会匹配错。用 `--title` 时注意同名歧义。
2. **PostMessage 的 OK 不等于送达**。pcc 不检查投递结果，xcua 如实透传 `sent:true`。
   **发完必须回读**（`xcua ocr` / `xcua shot`）确认。
3. **PostMessage 不触发重绘**，改完内容要 `xcua redraw` 才能截到变化。
4. **PostMessage 不合成双击**，WinForms/WPF 的 `MouseDoubleClick` 不会触发。
5. **需要 pcc.exe 在同处**。xcua 不自带 OCR，删了 pcc 就用不了。

## 代码结构

```
src/
  main.rs      命令分发、全局旗标、退出码
  json.rs      手写 JSON 输出器（只出不进，零依赖）+ Envelope
  pcc.rs       pcc.exe 调用：CLI 模式 + observe-stdio 协议
  parse.rs     五种 pcc 文本格式 → JSON（19 个单测）
  observe.rs   观察类命令 + Target/参数解析助手
  input.rs     输入与窗口控制命令
```

**为什么不用 serde**：xcua 只输出不解析，手写 `json.rs` 省掉 proc-macro 编译时间，
产物 360 KB。解析 pcc 输出的活由 `parse.rs` 的窄函数承担，形状不符就返回 `None`
让上层报「unrecognised output」，绝不猜。

## 相关页面

- [[pcc后台窗口控制CLI]] — pcc 全部命令与实测坑（xcua 的能力上限就是它）
- [[dsh-cua电脑控制使用说明]] — DSH 里的 `cua`，标准控件更深、有 paste
- [[电脑操作标准流程]] — 四步 SOP、坐标口径、排错表
