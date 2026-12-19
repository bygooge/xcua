// PccCli — command-line front end for background window control.
using System;
using System.Collections.Generic;
using System.Linq;
using System.IO;
using System.Text;
using System.Runtime.InteropServices;
using System.Threading;
using Pcc;

/// <summary>
/// Per-thread DPI awareness for commands that read screen metrics.
/// Without it Windows virtualises GetSystemMetrics to 1536x864 on this
/// machine, and a normalised coordinate would be divided by the wrong size.
/// The call is harmless when awareness was already fixed (process manifest).
/// </summary>
internal static class Dpi
{
    [DllImport("user32.dll")]
    private static extern IntPtr SetThreadDpiAwarenessContext(IntPtr value);

    private static bool done;

    public static void MakeAware()
    {
        if (done) return;
        done = true;
        SetThreadDpiAwarenessContext(new IntPtr(-4));
    }
}

internal static class Program
{
    private static int Main(string[] argv)
    {
        if (argv.Length == 0) return Usage();

        // Do this before anything reads screen metrics or captures pixels:
        // without it Windows virtualises the process to 1536x864 while the
        // opensky driver and this machine's real desktop are 1920x1080.
        Dpi.MakeAware();

        try
        {
            switch (argv[0])
            {
                case "windows":
                case "ls":
                    return CmdWindows();

                case "recipient":
                    return CmdRecipient(argv);

                case "probe":
                    return CmdProbe(argv);

                case "type":
                    return CmdType(argv);

                case "key":
                    return CmdKey(argv);

                case "chord":
                    return CmdChord(argv);

                case "click":
                    return CmdClick(argv);

                case "drag":
                    return CmdDrag(argv);

                case "move":
                    return CmdMove(argv);

                case "scroll":
                    return CmdScroll(argv);

                case "help":
                case "-h":
                case "--help":
                    return Usage();

                case "uia-tree":
                    return CmdUiaTree(argv);

                case "uia-find":
                    return CmdUiaFind(argv);

                case "uia-invoke":
                    return ReportUia(argv, f => PccUia.Invoke(f));

                // Same as uia-invoke but selects by runtime id (--runtimeid N),
                // the precise form: no name ambiguity. The id comes from
                // uia-tree/uia-find output and is valid until the element is
                // recreated.
                case "uia-invoke-id":
                    return ReportUia(argv, f => PccUia.Invoke(f));

                case "uia-set":
                    return ReportUia(argv, f => PccUia.SetValue(f));

                case "uia-toggle":
                    return ReportUia(argv, f => PccUia.Toggle(f));

                case "uia-select":
                    return ReportUia(argv, f => PccUia.Select(f));

                case "uia-selectonly":
                    return ReportUia(argv, f => PccUia.SelectOnly(f));

                case "uia-read":
                    return ReportUia(argv, f => PccUia.Read(f));

                case "shot":
                    return CmdShot(argv);

                case "ocr":
                    return CmdOcrExternal(argv);

                case "observe-stdio":
                    {
                        var utf8 = new UTF8Encoding(false);
                        Console.SetIn(new StreamReader(Console.OpenStandardInput(), utf8));
                        using var stdout = new StreamWriter(Console.OpenStandardOutput(), utf8);
                        return PccObserve.Run(Console.In, stdout);
                    }

                case "batch":
                    return CmdBatch(argv);

                case "activate":
                    return CmdActivate(argv);

                case "wait":
                    return CmdWait(argv);

                case "wait-absent":
                    return CmdWaitAbsent(argv);

                case "minimize":
                    return CmdMinimize(argv);

                case "restore":
                    return CmdRestore(argv);

                case "redraw":
                    return CmdRedraw(argv);

                case "set-clipboard":
                    return CmdSetClipboard(argv);

                default:
                    Console.Error.WriteLine($"unknown command: {argv[0]}");
                    return Usage();
            }
        }
        catch (Exception e)
        {
            Console.Error.WriteLine($"ERROR: {e.Message}");
            return 3;
        }
    }

    private static int Usage()
    {
        Console.Out.WriteLine(@"pcc — window control. Default is message-posting (background, no focus steal);
add --input sendinput to any input command for real injection (needs foreground).

  pcc windows                        list visible top-level windows
  pcc recipient  --title <text>      resolve the real focus recipient for a window
  pcc probe      --title <text> --x <n> --y <n>   describe child windows under a point
  pcc type       --title <text> --text <s>        type text via WM_CHAR
  pcc key        --title <text> --vk <n> [--up]    one key down/up
  pcc chord      --title <text> --vk <n> --mods <vk,vk>   key with modifiers
  pcc click      --title <text> --x <n> --y <n> [--button left|right|middle] [--count n]
  pcc drag       --title X --path ""x1,y1;x2,y2;..."" [--button left|right] [--hold ms]
  pcc move       --title <text> --x <n> --y <n>
  pcc scroll     --title <text> --x <n> --y <n> --delta <n>
  pcc set-clipboard --text <s>          put text on the clipboard (pair with Ctrl+V)

  --input sendinput   on type/key/chord/click/move/scroll: use real SendInput instead
                      of PostMessage. pcc activates the window first. Use it when a
                      self-drawn control ignores posted messages (chat input boxes).

UIA (self-drawn controls with no child HWND):
  pcc uia-tree   --title <text> [--depth N] [--max N]     list the control tree (prints id=)
  pcc uia-find   --title <text> --name <substr>           find elements by name (prints id=)
  pcc uia-invoke --title <text> --name <substr>           click via InvokePattern
  pcc uia-invoke-id --title <text> --runtimeid <n>        click the element with that id
  pcc uia-set    --title <text> --name <substr> --text S  type via ValuePattern
  pcc uia-toggle --title <text> --name <substr>           checkbox / expand
  pcc uia-select --title <text> --name <substr>           select item
  pcc uia-selectonly --title <text> --name <substr>       select without invoking
  pcc uia-read   --title <text> --name <substr>           read value/text

Wait for a control:
  pcc wait        --title <text> --name <substr> [--timeout 10000] [--poll 150]
                                                wait until the control appears
  pcc wait-absent --title <text> --name <substr> [--timeout 10000] [--poll 150]
                                                wait until it disappears

  --hold <ms> on any input command overrides the default 50ms per-message gap.
  --no-descend posts the mouse message to the window itself, not its deepest
    child. Needed when handlers live on the Form (canvas, drawing area) rather
    than on a child control.

Window state:
  pcc activate   --title <text> | --hwnd <n>      bring a window to the foreground
  pcc redraw     --title <text> | --hwnd <n> [--frame]   force a synchronous repaint
  pcc minimize   --title <text> | --hwnd <n>      minimize a window
  pcc restore    --title <text> | --hwnd <n>      restore a minimized window

Screenshot:
  pcc shot       [--title X | --hwnd N] [--out f.png]     PrintWindow (works covered)
  pcc shot       --element <name> --title X [--out f]     crop to a UIA element
  pcc shot       --region x,y,w,h [--out f]               an explicit screen rect
  pcc shot       [--out f]                                full screen
  --base64 on any shot: also print the PNG as base64 on a B64 line

OCR (Rust+ort by default, Python RapidOCR or Windows.Media.Ocr as fallbacks):
  --engine rust|rapid|win|auto     pick the backend (default auto: rust first)
  pcc ocr        [--title X | --hwnd N | --region x,y,w,h] [--lang tag]
  pcc ocr        --find <phrase> [...] [--index N]        screen point of a phrase
  pcc ocr        --find <phrase> --norm                  also print the opensky 0-1000 point
  pcc ocr        --words                                  every word with its rect

Batch (stdin, one command per line, process starts once):
  pcc batch      < commands.txt
  # each line: type --title X --text Y | click --title X --x N --y N | ...

  --title matches a window title substring (case-insensitive).
  --hwnd may be used instead of --title when the handle is known.
");
        return 2;
    }

    private static Dictionary<string, string> ParseFlags(string[] argv, int start)
    {
        var map = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        for (var i = start; i < argv.Length; i++)
        {
            var a = argv[i];
            if (!a.StartsWith("--")) continue;
            var key = a.Substring(2);
            if (i + 1 < argv.Length && !argv[i + 1].StartsWith("--"))
                map[key] = argv[++i];
            else
                map[key] = "true";
        }
        return map;
    }

    /// <summary>--no-descend posts to the window itself instead of its deepest child.</summary>
    private static bool DescendOf(Dictionary<string, string> f) => !f.ContainsKey("no-descend");

    /// <summary>--hold N overrides the per-message gap; -1 means use the default.</summary>
    private static int HoldOf(Dictionary<string, string> f)
    {
        return f.TryGetValue("hold", out var h) ? int.Parse(h) : -1;
    }

    private static long ResolveHandle(Dictionary<string, string> f)
    {
        if (f.TryGetValue("hwnd", out var h)) return long.Parse(h);
        if (!f.TryGetValue("title", out var title)) throw new ArgumentException("need --title or --hwnd");
        var w = PccControl.FindByTitle(title) ?? throw new ArgumentException($"no visible window matching '{title}'");
        return w.Handle;
    }

    // Window commands must still reach a minimized window, so this falls back to
    // a lookup that does not skip IsIconic. Only that, otherwise "restore
    // --title X" could not name a window it had just hidden.
    private static long ResolveHandleAllowMinimized(Dictionary<string, string> f)
    {
        if (f.TryGetValue("hwnd", out var h)) return long.Parse(h);
        if (!f.TryGetValue("title", out var title)) throw new ArgumentException("need --title or --hwnd");
        var w = PccControl.FindByTitle(title)
            ?? PccControl.FindByTitleIncludingMinimized(title)
            ?? throw new ArgumentException($"no window matching '{title}'");
        return w.Handle;
    }

    private static int CmdWindows()
    {
        var wins = PccControl.ListWindows();
        Console.Out.WriteLine($"{"handle",-10} {"pid",-8} {"pos",-14} {"size",-12} {"class",-26} title");
        foreach (var w in wins)
            Console.Out.WriteLine($"{w.Handle,-10} {w.ProcessId,-8} {w.Left + "," + w.Top,-14} {w.Width + "x" + w.Height,-12} {w.ClassName,-26} {w.Title}");
        Console.Out.WriteLine($"({wins.Count} windows)");
        return 0;
    }

    private static int CmdRecipient(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var h = ResolveHandle(f);
        var r = PccControl.ResolveRecipient(h);
        Console.Out.WriteLine($"window {h} -> focus recipient {r} (class {Native.WindowClass((IntPtr)r)})");
        return 0;
    }

    private static int CmdProbe(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var h = ResolveHandle(f);
        var x = int.Parse(f["x"]);
        var y = int.Parse(f["y"]);
        Console.Out.WriteLine(PccControl.DescribePoint(h, x, y));
        return 0;
    }

    private static int Report(StepResult r)
    {
        Console.Out.WriteLine((r.Ok ? "OK   " : "FAIL ") + r.Detail);
        return r.Ok ? 0 : 1;
    }

    /// <summary>True when this call asked for real input injection
    /// (`--input sendinput`) instead of the default posted-message path.
    /// SendInput needs the target foreground, so the caller activates it first.</summary>
    private static bool UseSendInput(Dictionary<string, string> f) =>
        f.TryGetValue("input", out var mode) &&
        string.Equals(mode, "sendinput", StringComparison.OrdinalIgnoreCase);

    /// <summary>Bring a window forward before injecting real input. SendInput
    /// lands wherever the pointer is, so the window must be front first.</summary>
    private static void SendInputGuard(long handle)
    {
        PccControl.Activate(handle);
        Thread.Sleep(60);
    }

    private static int CmdType(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var h = ResolveHandle(f);
        if (!f.TryGetValue("text", out var text)) throw new ArgumentException("need --text");
        var interval = f.TryGetValue("interval", out var iv) ? int.Parse(iv) : 0;
        if (UseSendInput(f))
        {
            SendInputGuard(h);
            return Report(SendInputHelper.TypeText(text, interval > 0 ? interval : 8));
        }
        return Report(PccControl.TypeText(h, text, interval, HoldOf(f)));
    }

    private static int CmdKey(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var h = ResolveHandle(f);
        var vk = ushort.Parse(f["vk"]);
        var down = !f.ContainsKey("up");
        var ext = f.ContainsKey("extended");
        if (UseSendInput(f))
        {
            SendInputGuard(h);
            // A single key is a chord with no modifiers; --up is not meaningful
            // for injection, which always sends a balanced down/up pair.
            return Report(SendInputHelper.Chord(vk, Array.Empty<ushort>(), ext, 30));
        }
        return Report(PccControl.PressKey(h, vk, ext, down, HoldOf(f)));
    }

    private static int CmdChord(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var h = ResolveHandle(f);
        var vk = ushort.Parse(f["vk"]);
        var mods = (f.TryGetValue("mods", out var m) ? m : "")
            .Split(new[] { ',' }, StringSplitOptions.RemoveEmptyEntries)
            .Select(x => ushort.Parse(x.Trim())).ToArray();
        if (UseSendInput(f))
        {
            SendInputGuard(h);
            return Report(SendInputHelper.Chord(vk, mods, f.ContainsKey("extended"), 30));
        }
        return Report(PccControl.PressChord(h, vk, mods, f.ContainsKey("extended"), HoldOf(f)));
    }

    private static int CmdClick(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var h = ResolveHandle(f);
        var x = int.Parse(f["x"]);
        var y = int.Parse(f["y"]);
        var button = f.TryGetValue("button", out var b) ? b : "left";
        var count = f.TryGetValue("count", out var c) ? int.Parse(c) : 1;
        if (UseSendInput(f))
        {
            SendInputGuard(h);
            return Report(SendInputHelper.Click(x, y, button, count, 30));
        }
        return Report(PccControl.Click(h, x, y, button, count, HoldOf(f), DescendOf(f)));
    }

    private static int CmdDrag(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var h = ResolveHandle(f);
        if (!f.TryGetValue("path", out var raw)) throw new ArgumentException("need --path \"x1,y1;x2,y2;...\"");
        var pts = raw.Split(new[] { ';' }, StringSplitOptions.RemoveEmptyEntries)
            .Select(p => p.Split(','))
            .Select(c => new[] { int.Parse(c[0].Trim()), int.Parse(c[1].Trim()) })
            .ToArray();
        var button = f.TryGetValue("button", out var b) ? b : "left";
        return Report(PccControl.Drag(h, pts, button, HoldOf(f), DescendOf(f)));
    }

    private static int CmdMove(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var h = ResolveHandle(f);
        if (UseSendInput(f))
            return Report(SendInputHelper.Move(int.Parse(f["x"]), int.Parse(f["y"])));
        return Report(PccControl.Move(h, int.Parse(f["x"]), int.Parse(f["y"]), HoldOf(f), DescendOf(f)));
    }

    private static int CmdScroll(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var h = ResolveHandle(f);
        if (UseSendInput(f))
        {
            SendInputGuard(h);
            return Report(SendInputHelper.Scroll(int.Parse(f["delta"])));
        }
        return Report(PccControl.Scroll(h, int.Parse(f["x"]), int.Parse(f["y"]), int.Parse(f["delta"]), HoldOf(f), DescendOf(f)));
    }

    private static int CmdRedraw(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var h = ResolveHandle(f);
        return Report(PccControl.Redraw(h, f.ContainsKey("frame")));
    }

    // set-clipboard --text S : put text on the clipboard so a following Ctrl+V
    // pastes it. Pairs with `chord --vk 86 --mods 162 --input sendinput`.
    private static int CmdSetClipboard(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        if (!f.TryGetValue("text", out var text)) throw new ArgumentException("need --text");
        return Report(ClipboardHelper.SetText(text));
    }

    private static int CmdActivate(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var h = ResolveHandle(f);
        return Report(PccControl.Activate(h));
    }

    private static int CmdWait(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        if (!f.TryGetValue("title", out var title) && !f.ContainsKey("hwnd"))
            throw new ArgumentException("need --title or --hwnd");
        if (!f.TryGetValue("name", out var name)) throw new ArgumentException("need --name");
        var timeout = f.TryGetValue("timeout", out var t) ? int.Parse(t) : 10000;
        var poll = f.TryGetValue("poll", out var p) ? int.Parse(p) : 150;
        return Report(PccUia.Wait(title ?? "", name, wantPresent: true, timeoutMs: timeout, pollMs: poll, f: f));
    }

    private static int CmdWaitAbsent(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        if (!f.TryGetValue("title", out var title) && !f.ContainsKey("hwnd"))
            throw new ArgumentException("need --title or --hwnd");
        if (!f.TryGetValue("name", out var name)) throw new ArgumentException("need --name");
        var timeout = f.TryGetValue("timeout", out var t) ? int.Parse(t) : 10000;
        var poll = f.TryGetValue("poll", out var p) ? int.Parse(p) : 150;
        return Report(PccUia.Wait(title ?? "", name, wantPresent: false, timeoutMs: timeout, pollMs: poll, f: f));
    }

    private static int CmdMinimize(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var h = ResolveHandleAllowMinimized(f);
        return Report(PccControl.Minimize(h));
    }

    private static int CmdRestore(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var h = ResolveHandleAllowMinimized(f);
        return Report(PccControl.Restore(h));
    }

    // ---------- UIA ----------

    private static int ReportUia(string[] argv, Func<Dictionary<string, string>, StepResult> op)
    {
        var f = ParseFlags(argv, 1);
        var r = op(f);
        Console.Out.WriteLine((r.Ok ? "OK   " : "FAIL ") + r.Detail);
        return r.Ok ? 0 : 1;
    }

    private static int CmdUiaTree(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        if (!f.TryGetValue("title", out var title)) throw new ArgumentException("need --title");
        var depth = f.TryGetValue("depth", out var d) ? int.Parse(d) : 12;
        var max = f.TryGetValue("max", out var m) ? int.Parse(m) : 400;
        var tree = PccUia.Tree(title, depth, max);
        foreach (var n in tree)
            Console.Out.WriteLine($"{new string(' ', n.Depth * 2)}{n.ControlType,-12} id={n.RuntimeId} name='{n.Name}' class='{n.ClassName}' value='{n.Value}' [{n.Patterns}]");
        Console.Out.WriteLine($"({tree.Count} nodes)");
        return 0;
    }

    private static int CmdUiaFind(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        if (!f.TryGetValue("title", out var title)) throw new ArgumentException("need --title");
        if (!f.TryGetValue("name", out var name)) throw new ArgumentException("need --name");
        var hits = PccUia.Find(title, name);
        for (var i = 0; i < hits.Count; i++)
        {
            var n = hits[i];
            Console.Out.WriteLine($"[{i}] {n.ControlType,-12} id={n.RuntimeId} name='{n.Name}' class='{n.ClassName}' value='{n.Value}' rect=({n.X},{n.Y},{n.W},{n.H}) [{n.Patterns}]");
        }
        Console.Out.WriteLine($"({hits.Count} hits)");
        return 0;
    }

    // ---------- screenshot ----------

    private static int CmdShot(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var out_ = f.TryGetValue("out", out var o) ? o : "shot.png";
        // --base64 also prints the captured PNG as base64 so a caller can hand
        // it straight to a model without reading the file back.
        var wantBase64 = f.ContainsKey("base64");
        void EmitShot(string path, int w, int h, string how, string extra)
        {
            Console.Out.WriteLine($"OK   saved {path} ({w}x{h}) via {how}{extra}");
            if (wantBase64)
                Console.Out.WriteLine("B64  " + Convert.ToBase64String(System.IO.File.ReadAllBytes(path)));
        }

        // --element: crop to one UIA element's rectangle.
        if (f.TryGetValue("element", out var elName))
        {
            if (!f.TryGetValue("title", out var t) && !f.ContainsKey("hwnd"))
                throw new ArgumentException("--element needs --title or --hwnd");
            var node = PccUia.FirstNode(t ?? "", elName, f);
            if (node == null) throw new ArgumentException($"no element matching '{elName}'");
            var r = new PccShot.Rect { Left = node.X, Top = node.Y, Width = node.W, Height = node.H };
            var how = PccShot.CaptureScreenRegion(r, out_);
            EmitShot(out_, r.Width, r.Height, how, $" (element '{node.Name}')");
            return 0;
        }

        // --region x,y,w,h: an explicit screen rectangle.
        if (f.TryGetValue("region", out var region))
        {
            var parts = region.Split(',');
            if (parts.Length != 4) throw new ArgumentException("--region needs x,y,w,h");
            var r = new PccShot.Rect
            {
                Left = int.Parse(parts[0]), Top = int.Parse(parts[1]),
                Width = int.Parse(parts[2]), Height = int.Parse(parts[3]),
            };
            var how = PccShot.CaptureRect(r, out_);
            EmitShot(out_, r.Width, r.Height, how, "");
            return 0;
        }

        // --title/--hwnd: PrintWindow, so a covered window still renders.
        if (f.ContainsKey("title") || f.ContainsKey("hwnd"))
        {
            var h = ResolveHandle(f);
            var how = PccShot.CaptureWindow(h, out_, out var wpx, out var hpx);
            EmitShot(out_, wpx, hpx, how, "");
            return 0;
        }

        var full = PccShot.FullScreen();
        var how2 = PccShot.CaptureRect(full, out_);
        EmitShot(out_, full.Width, full.Height, how2, "");
        return 0;
    }

    /// <summary>
    /// OCR through the bundled PowerShell 5.1 script. WinRT projections
    /// (Windows.Media.Ocr) cannot be referenced by csc on this machine — the
    /// Windows.winmd and Facades assemblies are absent — but Windows PowerShell
    /// 5.1 loads them, so OCR runs there and pcc only captures the window.
    /// </summary>
    /// <summary>Quote one argument for a Windows command line.</summary>
    private static string QuoteArg(string v)
    {
        if (v.Length == 0) return "\"\"";
        if (v.IndexOfAny(new[] { ' ', '	', '"' }) < 0) return v;
        return "\"" + v.Replace("\\", "\\\\").Replace("\"", "\\\"") + "\"";
    }

    /// <summary>
    /// OCR through an external backend.
    ///
    /// Preferred: RapidOCR via pcc-ocr.py (PP-OCR ONNX models). It keeps whole
    /// CJK words together, where the OS recogniser splits them ("此 脑" for
    /// 此电脑) and missed 微信 entirely. Measured on the same desktop:
    /// RapidOCR read 此电脑 / 微信 / 回收站 at score 1.000, Windows OCR
    /// produced 此 脑 / nothing / 回站.
    ///
    /// Fallback: pcc-ocr.ps1 on Windows PowerShell 5.1, which loads the
    /// Windows.Media.Ocr WinRT projection that csc cannot compile against.
    /// </summary>
    private static int CmdOcrExternal(string[] argv)
    {
        var f = ParseFlags(argv, 1);
        var baseDir = AppDomain.CurrentDomain.BaseDirectory;
        var pyScript = Path.Combine(baseDir, "pcc-ocr.py");
        var psScript = Path.Combine(baseDir, "pcc-ocr.ps1");

        // Capture once here, then hand the PNG to whichever backend runs.
        var png = Path.Combine(Path.GetTempPath(), "pcc-ocr-" + Guid.NewGuid().ToString("N") + ".png");
        var originX = 0;
        var originY = 0;

        try
        {
            if (f.ContainsKey("title") || f.ContainsKey("hwnd"))
            {
                var h = ResolveHandle(f);
                var rect = PccShot.WindowRect(h);
                originX = rect.Left; originY = rect.Top;
                PccShot.CaptureWindow(h, png, out _, out _);
            }
            else if (f.TryGetValue("region", out var region))
            {
                var parts = region.Split(',');
                if (parts.Length != 4) throw new ArgumentException("--region needs x,y,w,h");
                originX = int.Parse(parts[0]); originY = int.Parse(parts[1]);
                var r = new PccShot.Rect
                {
                    Left = originX, Top = originY,
                    Width = int.Parse(parts[2]), Height = int.Parse(parts[3]),
                };
                PccShot.CaptureRect(r, png);
            }
            else
            {
                PccShot.CaptureRect(PccShot.FullScreen(), png);
            }
        }
        catch (Exception e)
        {
            Console.Error.WriteLine("FAIL capture: " + e.Message);
            return 3;
        }

        try
        {
            var engine = f.TryGetValue("engine", out var en) ? en : "auto";
            var venv = FindVenvPython();
            var rustExe = FindRustOcr();

            // Rust + ort is the fastest backend (1.1 s vs 3.6 s for the Python
            // one) and uses the same ONNX Runtime engine, so its output matches.
            if (engine != "win" && engine != "rapid" && rustExe != null)
            {
                var ra = new StringBuilder();
                ra.Append("--png ").Append(QuoteArg(png));
                ra.Append(" --origin-x ").Append(originX).Append(" --origin-y ").Append(originY);
                if (f.TryGetValue("find", out var rfind)) ra.Append(" --find ").Append(QuoteArg(rfind));
                if (f.ContainsKey("words")) ra.Append(" --words");
                if (f.TryGetValue("index", out var ridx)) ra.Append(" --index ").Append(ridx);
                // --norm: also print the opensky (0–1000) point so the caller
                // can hand it straight to opensky without converting.
                if (f.ContainsKey("norm"))
                {
                    ra.Append(" --norm --screen-w ").Append(Native.GetSystemMetrics(0))
                      .Append(" --screen-h ").Append(Native.GetSystemMetrics(1));
                }

                var rrc = RunAndEcho(rustExe, ra.ToString(), out _);
                if (rrc == 0 || engine == "rust")
                {
                    TryDelete(png);
                    return rrc;
                }
            }

            if (engine != "win" && File.Exists(pyScript) && venv != null)
            {
                var a = new StringBuilder();
                a.Append(QuoteArg(pyScript));
                a.Append(" --png ").Append(QuoteArg(png));
                a.Append(" --origin-x ").Append(originX).Append(" --origin-y ").Append(originY);
                a.Append(" --engine rapid");
                if (f.TryGetValue("find", out var needle)) a.Append(" --find ").Append(QuoteArg(needle));
                if (f.ContainsKey("words")) a.Append(" --words");
                if (f.TryGetValue("index", out var idx)) a.Append(" --index ").Append(idx);

                var rc = RunAndEcho(venv, a.ToString(), out _);
                if (rc == 0 || engine == "rapid")
                {
                    TryDelete(png);
                    return rc;
                }
            }

            if (!File.Exists(psScript))
            {
                Console.Error.WriteLine("FAIL no OCR backend (need pcc-ocr.py with a venv python, or " + psScript + ")");
                TryDelete(png);
                return 3;
            }

            var pb = new StringBuilder();
            pb.Append("-NoProfile -ExecutionPolicy Bypass -File ").Append(QuoteArg(psScript));
            pb.Append(" -Png ").Append(QuoteArg(png));
            if (f.TryGetValue("lang", out var lang)) pb.Append(" -Lang ").Append(QuoteArg(lang));
            if (f.TryGetValue("find", out var find2)) pb.Append(" -Find ").Append(QuoteArg(find2));
            if (f.ContainsKey("words")) pb.Append(" -Words");
            if (f.TryGetValue("index", out var idx2)) pb.Append(" -Index ").Append(idx2);
            pb.Append(" -Pcc ").Append(QuoteArg(System.Reflection.Assembly.GetExecutingAssembly().Location));

            var rc2 = RunAndEcho("powershell.exe", pb.ToString(), out _);
            TryDelete(png);
            return rc2;
        }
        catch (Exception e)
        {
            Console.Error.WriteLine("FAIL ocr: " + e.Message);
            TryDelete(png);
            return 3;
        }
    }

    /// <summary>Locate the Rust OCR backend next to pcc.exe (or in the source tree).</summary>
    private static string? FindRustOcr()
    {
        var baseDir = AppDomain.CurrentDomain.BaseDirectory;
        foreach (var p in new[]
        {
            Path.Combine(baseDir, "pcc-ocr-rust.exe"),
            Path.Combine(baseDir, "..", "rust-ocr", "target", "release", "pcc-ocr-rust.exe"),
        })
        {
            if (File.Exists(p)) return p;
        }
        return null;
    }

    /// <summary>Locate a Python interpreter that carries rapidocr (the rapid
    /// OCR backend). Tries PCC_VENV_PYTHON, then a venv next to the executable
    /// or the current directory, so the build is not tied to one machine.</summary>
    private static string FindVenvPython()
    {
        var candidates = new List<string>();
        var env = Environment.GetEnvironmentVariable("PCC_VENV_PYTHON");
        if (!string.IsNullOrEmpty(env)) candidates.Add(env);

        // A .venv beside the executable or in the current directory.
        string[] roots = { AppDomain.CurrentDomain.BaseDirectory, Directory.GetCurrentDirectory() };
        foreach (var root in roots)
        {
            try
            {
                var venv = Path.Combine(root, ".venv", "Scripts", "python.exe");
                if (File.Exists(venv)) candidates.Add(venv);
                var venv2 = Path.Combine(root, "venv", "Scripts", "python.exe");
                if (File.Exists(venv2)) candidates.Add(venv2);
            }
            catch { }
        }
        foreach (var c in candidates)
            if (File.Exists(c)) return c;
        return null;
    }

    private static int RunAndEcho(string exe, string args, out string stdout)
    {
        var psi = new System.Diagnostics.ProcessStartInfo
        {
            FileName = exe,
            Arguments = args,
            UseShellExecute = false,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            CreateNoWindow = true,
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8,
        };
        // Python must emit UTF-8 and read argv as UTF-8; the console default
        // here is the OEM code page, which turns Chinese arguments into "???".
        psi.EnvironmentVariables["PYTHONIOENCODING"] = "utf-8";
        psi.EnvironmentVariables["PYTHONUTF8"] = "1";
        using var proc = System.Diagnostics.Process.Start(psi);
        stdout = proc.StandardOutput.ReadToEnd();
        var err = proc.StandardError.ReadToEnd();
        proc.WaitForExit();
        Console.Out.Write(stdout);
        if (proc.ExitCode != 0 && err.Length > 0) Console.Error.Write(err);
        return proc.ExitCode;
    }

    private static void TryDelete(string path)
    {
        try { if (File.Exists(path)) File.Delete(path); } catch { }
    }

    private static int CmdBatch(string[] argv)
    {
        // stdin defaults to the OEM code page; batch lines carry UTF-8 (Chinese
        // window titles and control names), so read it as UTF-8 explicitly.
        var utf8 = new System.IO.StreamReader(Console.OpenStandardInput(), new UTF8Encoding(false));
        Console.SetIn(utf8);
        var verbose = argv.Contains("--quiet", StringComparer.Ordinal) ? false : true;
        var failures = 0;
        var total = 0;
        string? line;
        while ((line = Console.In.ReadLine()) != null)
        {
            line = line.Trim();
            if (line.Length == 0 || line.StartsWith("#")) continue;
            total++;
            if (verbose) Console.Out.WriteLine($"> {line}");
            var parts = line.Split(new[] { ' ' }, 3, StringSplitOptions.RemoveEmptyEntries);
            var rest = line.Substring(line.IndexOf(parts[0]) + parts[0].Length).Trim();
            var rc = Main(new[] { parts[0] }.Concat(SplitArgs(rest)).ToArray());
            if (rc != 0) failures++;
        }
        Console.Out.WriteLine($"# batch: {total} commands, {failures} failures");
        return failures == 0 ? 0 : 1;
    }

    private static IEnumerable<string> SplitArgs(string s)
    {
        var inQuote = false;
        var sb = new System.Text.StringBuilder();
        foreach (var c in s)
        {
            if (c == '"') { inQuote = !inQuote; continue; }
            if (c == ' ' && !inQuote)
            {
                if (sb.Length > 0) { yield return sb.ToString(); sb.Clear(); }
            }
            else sb.Append(c);
        }
        if (sb.Length > 0) yield return sb.ToString();
    }
}
