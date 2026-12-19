// PccControl — background window control: resolve a real input recipient, then
// post window messages. This is the mechanism that survives input-injection
// filtering, where SendInput is silently dropped.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

namespace Pcc;

/// <summary>One visible top-level window.</summary>
public sealed class WindowInfo
{
    public long Handle { get; }
    public uint ProcessId { get; }
    public string Title { get; }
    public string ClassName { get; }
    public int Left { get; }
    public int Top { get; }
    public int Right { get; }
    public int Bottom { get; }

    public WindowInfo(long handle, uint processId, string title, string className, int left, int top, int right, int bottom)
    {
        Handle = handle; ProcessId = processId; Title = title; ClassName = className;
        Left = left; Top = top; Right = right; Bottom = bottom;
    }

    public int Width => Right - Left;
    public int Height => Bottom - Top;
}

/// <summary>Outcome of a control attempt.</summary>
public sealed class StepResult
{
    public bool Ok { get; }
    public string Detail { get; }
    public StepResult(bool ok, string detail) { Ok = ok; Detail = detail; }
}

public static class PccControl
{
    // dsh uses 50ms after posting a key so the target can process it.
    /// <summary>
    /// Default hold after each posted message. Posted messages only queue;
    /// the target processes them asynchronously, so a small gap keeps ordering
    /// intact. Override per call with --hold, or globally via SetHoldMs.
    /// </summary>
    public static int DefaultHoldMs = 50;

    /// <summary>Set the process-wide hold (ms) used when a call does not pass one.</summary>
    public static void SetHoldMs(int ms) => DefaultHoldMs = Math.Max(0, ms);

    private static int WindowMessageHoldMs => DefaultHoldMs;

    /// <summary>Enumerate visible, non-minimized top-level windows.</summary>
    public static List<WindowInfo> ListWindows()
    {
        var list = new List<WindowInfo>();
        Native.EnumWindows((h, _) =>
        {
            if (!Native.IsWindowVisible(h) || Native.IsIconic(h)) return true;
            Native.RECT r;
            if (!Native.GetWindowRect(h, out r)) return true;
            uint pid;
            Native.GetWindowThreadProcessId(h, out pid);
            var title = Native.WindowText(h);
            if (title.Length == 0) return true;
            list.Add(new WindowInfo(h.ToInt64(), pid, title, Native.WindowClass(h), r.Left, r.Top, r.Right, r.Bottom));
            return true;
        }, IntPtr.Zero);
        return list;
    }

    /// <summary>Find a window whose title contains the text (case-insensitive).</summary>
    public static WindowInfo? FindByTitle(string fragment)
    {
        var all = ListWindows();
        var hit = all.FirstOrDefault(w => w.Title.IndexOf(fragment, StringComparison.OrdinalIgnoreCase) >= 0);
        return hit;
    }

    /// <summary>
    /// Find a window by title including minimized ones. ListWindows skips
    /// IsIconic, so a minimized window is addressable only by --hwnd; restore
    /// needs this to take a title at all. Exact matches come first.
    /// </summary>
    public static WindowInfo? FindByTitleIncludingMinimized(string fragment)
    {
        WindowInfo? partial = null;
        Native.EnumWindows((h, _) =>
        {
            if (!Native.IsWindowVisible(h)) return true;
            var title = Native.WindowText(h);
            if (title.Length == 0) return true;
            if (title.IndexOf(fragment, StringComparison.OrdinalIgnoreCase) < 0) return true;
            Native.RECT r;
            Native.GetWindowRect(h, out r);
            uint pid;
            Native.GetWindowThreadProcessId(h, out pid);
            var info = new WindowInfo(h.ToInt64(), pid, title, Native.WindowClass(h),
                r.Left, r.Top, r.Right, r.Bottom);
            if (string.Equals(title, fragment, StringComparison.OrdinalIgnoreCase))
            {
                partial = info;
                return false;
            }
            partial ??= info;
            return true;
        }, IntPtr.Zero);
        return partial;
    }

    /// <summary>
    /// Run <paramref name="action"/> on the target window's input thread with
    /// its focus recipient resolved. Attaching is what makes posted messages
    /// land: without it the target's input queue is not ours and messages drop.
    /// </summary>
    private static T WithInputThread<T>(IntPtr hwnd, Func<IntPtr, T> action)
    {
        uint pid;
        var targetThread = Native.GetWindowThreadProcessId(hwnd, out pid);
        if (targetThread == 0)
            throw new InvalidOperationException("WINDOW_CHANGED: window is gone; re-read state");

        var self = Native.GetCurrentThreadId();
        if (!Native.AttachThreadInput(self, targetThread, true))
            throw new InvalidOperationException(
                $"UNSUPPORTED: AttachThreadInput failed (Win32 {Marshal.GetLastWin32Error()}). " +
                "UWP restrictions, a different desktop, or a missing input queue can cause this.");

        try
        {
            // SetFocus fails for minimized windows; post to the top-level handle anyway.
            Native.SetFocus(hwnd);
            var info = new Native.GUITHREADINFO { cbSize = (uint)Marshal.SizeOf<Native.GUITHREADINFO>() };
            var recipient = Native.GetGUIThreadInfo(targetThread, ref info) && info.hwndFocus != IntPtr.Zero
                ? info.hwndFocus
                : hwnd;
            return action(recipient);
        }
        finally
        {
            Native.AttachThreadInput(self, targetThread, false);
        }
    }

    /// <summary>Resolve the focus recipient for a window (the real typing target).</summary>
    public static long ResolveRecipient(long handle)
    {
        return (long)WithInputThread((IntPtr)handle, recipient => recipient);
    }

    /// <summary>Post one key down/up pair to the window's focus recipient.</summary>
    public static StepResult PressKey(long handle, ushort virtualKey, bool extended = false, bool down = true, int holdMs = -1)
    {
        if (holdMs < 0) holdMs = WindowMessageHoldMs;
        try
        {
            var ok = WithInputThread((IntPtr)handle, recipient =>
            {
                uint pid;
                var targetThread = Native.GetWindowThreadProcessId(recipient, out pid);
                var layout = Native.GetKeyboardLayout(targetThread);
                var scan = Native.MapVirtualKeyEx(virtualKey, 4, layout);

                uint lParam = 1u | ((scan & 0xFF) << 16);
                if (extended || (scan & 0xFF00) == 0xE000) lParam |= 1u << 24;
                if (!down) lParam |= (1u << 30) | (1u << 31);

                // Posted messages carry no keyboard-state snapshot (dsh Input.cs):
                // set it manually so the target sees modifiers as held.
                var state = new byte[256];
                if (Native.GetKeyboardState(state))
                {
                    state[virtualKey] = (byte)(down ? 0x80 : 0);
                    Native.SetKeyboardState(state);
                }

                var message = down ? Native.WM_KEYDOWN : Native.WM_KEYUP;
                var posted = Native.PostMessageW(recipient, message,
                    (IntPtr)(int)virtualKey, unchecked((IntPtr)(int)lParam));
                Thread.Sleep(holdMs >= 0 ? holdMs : WindowMessageHoldMs);
                return posted;
            });
            return new StepResult(ok, ok ? "posted" : "PostMessage returned false");
        }
        catch (Exception e)
        {
            return new StepResult(false, e.Message);
        }
    }

    /// <summary>
    /// Type literal text. Characters are posted as WM_CHAR to the focus
    /// recipient; the window need not be in front (dsh Input.cs ResolveType).
    /// </summary>
    public static StepResult TypeText(long handle, string text, int intervalMs = 0, int holdMs = -1)
    {
        if (holdMs < 0) holdMs = WindowMessageHoldMs;
        if (text.Contains('\0')) return new StepResult(false, "INVALID_ARGUMENT: text cannot contain NUL");
        try
        {
            var failed = WithInputThread((IntPtr)handle, recipient =>
            {
                for (var i = 0; i < text.Length; i++)
                {
                    var ch = text[i];
                    var posted = Native.PostMessageW(recipient, Native.WM_CHAR,
                        (IntPtr)(ushort)ch, (IntPtr)1);
                    if (!posted) return $"PostMessage(WM_CHAR '{ch}') returned false at index {i}";
                    if (intervalMs > 0) Thread.Sleep(intervalMs * 2);
                }
                return string.Empty;
            });
            return failed.Length == 0
                ? new StepResult(true, $"typed {text.Length} char(s)")
                : new StepResult(false, failed);
        }
        catch (Exception e)
        {
            return new StepResult(false, e.Message);
        }
    }

    /// <summary>Press a key chord: modifiers held, base key pressed, all released.</summary>
    public static StepResult PressChord(long handle, ushort key, ushort[] modifiers, bool extended = false, int holdMs = -1)
    {
        if (holdMs < 0) holdMs = WindowMessageHoldMs;
        try
        {
            var detail = WithInputThread((IntPtr)handle, recipient =>
            {
                uint pid;
                var targetThread = Native.GetWindowThreadProcessId(recipient, out pid);
                var layout = Native.GetKeyboardLayout(targetThread);
                var log = new StringBuilder();

                uint ScanOf(ushort vk) => Native.MapVirtualKeyEx(vk, 4, layout);
                uint ParamOf(ushort vk, bool down)
                {
                    var scan = ScanOf(vk);
                    uint lp = 1u | ((scan & 0xFF) << 16);
                    if (extended || (scan & 0xFF00) == 0xE000) lp |= 1u << 24;
                    if (!down) lp |= (1u << 30) | (1u << 31);
                    return lp;
                }

                var state = new byte[256];
                Native.GetKeyboardState(state);

                foreach (var m in modifiers)
                {
                    var lp = ParamOf(m, true);
                    state[m] = 0x80;
                    Native.SetKeyboardState(state);
                    Native.PostMessageW(recipient, Native.WM_KEYDOWN, (IntPtr)(int)m, unchecked((IntPtr)(int)lp));
                    Thread.Sleep(holdMs);
                }

                var baseLp = ParamOf(key, true);
                state[key] = 0x80;
                Native.SetKeyboardState(state);
                Native.PostMessageW(recipient, Native.WM_KEYDOWN, (IntPtr)(int)key, unchecked((IntPtr)(int)baseLp));
                Thread.Sleep(holdMs);
                var baseLpUp = ParamOf(key, false);
                state[key] = 0;
                Native.SetKeyboardState(state);
                Native.PostMessageW(recipient, Native.WM_KEYUP, (IntPtr)(int)key, unchecked((IntPtr)(int)baseLpUp));
                Thread.Sleep(holdMs);

                foreach (var m in modifiers.Reverse())
                {
                    var lp = ParamOf(m, false);
                    state[m] = 0;
                    Native.SetKeyboardState(state);
                    Native.PostMessageW(recipient, Native.WM_KEYUP, (IntPtr)(int)m, unchecked((IntPtr)(int)lp));
                    Thread.Sleep(holdMs);
                }

                return log.Length == 0 ? $"chord sent (recipient {recipient})" : log.ToString();
            });
            return new StepResult(true, detail);
        }
        catch (Exception e)
        {
            return new StepResult(false, e.Message);
        }
    }

    /// <summary>
    /// Resolve the window that should receive a posted mouse message.
    ///
    /// Default descends to the deepest child under the point, which is right for
    /// pressing a button. It is wrong for a canvas: a WinForms Form with a Label
    /// covering its client area routes the messages to the Label, while the
    /// handlers live on the Form, so the caller sees no events at all. Pass
    /// descend: false to post to the window itself.
    /// </summary>
    public static long ResolveMouseRecipient(long handle, int screenX, int screenY, bool descend = true)
    {
        if (!descend) return handle;

        var recipient = (IntPtr)handle;
        for (var guard = 0; guard < 64; guard++)
        {
            var pt = new Native.POINT { X = screenX, Y = screenY };
            if (!Native.ScreenToClient(recipient, ref pt))
                return handle;   // coordinates unavailable: post to the window we were given
            var child = Native.ChildWindowFromPointEx(recipient, pt,
                Native.CWP_SKIPINVISIBLE | Native.CWP_SKIPDISABLED | Native.CWP_SKIPTRANSPARENT);
            if (child == IntPtr.Zero) return handle;   // outside the client area
            if (child == recipient) return (long)recipient;
            recipient = child;
        }
        return (long)recipient;
    }

    /// <summary>Click at a screen point by posting window messages (works in background).</summary>
    public static StepResult Click(long handle, int screenX, int screenY, string button = "left", int count = 1, int holdMs = -1, bool descend = true)
    {
        if (holdMs < 0) holdMs = WindowMessageHoldMs;
        try
        {
            var recipient = (IntPtr)ResolveMouseRecipient(handle, screenX, screenY, descend);
            var pt = new Native.POINT { X = screenX, Y = screenY };
            Native.ScreenToClient(recipient, ref pt);
            if (pt.X is < short.MinValue or > short.MaxValue || pt.Y is < short.MinValue or > short.MaxValue)
                return new StepResult(false, "INVALID_ARGUMENT: point exceeds window message range");

            uint down, up, mask;
            switch (button.ToLowerInvariant())
            {
                case "right": down = Native.WM_RBUTTONDOWN; up = Native.WM_RBUTTONUP; mask = Native.MK_RBUTTON; break;
                case "middle": down = Native.WM_MBUTTONDOWN; up = Native.WM_MBUTTONUP; mask = Native.MK_MBUTTON; break;
                default: down = Native.WM_LBUTTONDOWN; up = Native.WM_LBUTTONUP; mask = Native.MK_LBUTTON; break;
            }

            var lp = unchecked((IntPtr)(int)((pt.Y << 16) | (pt.X & 0xFFFF)));
            var moveLp = unchecked((IntPtr)(int)((pt.Y << 16) | (pt.X & 0xFFFF)));

            Native.PostMessageW(recipient, Native.WM_MOUSEMOVE, IntPtr.Zero, moveLp);
            Thread.Sleep(holdMs);

            var times = Math.Max(1, count);
            var dbl = down == Native.WM_LBUTTONDOWN ? 0x0203u
                : down == Native.WM_RBUTTONDOWN ? 0x0206u
                : 0x0209u;

            // `times` complete clicks, each a balanced DOWN/UP pair. For
            // count > 1 the second press carries WM_*BUTTONDBLCLK, which is what
            // shell icons (SysListView32) act on. Note this cannot make a
            // WinForms/WPF control raise MouseDoubleClick: those synthesize it
            // from real input timestamps in the message queue, which posting
            // bypasses. Use --count 1 twice, or UIA, when a control needs a true
            // double-click.
            for (var i = 0; i < times; i++)
            {
                var press = i == 1 ? dbl : down;
                Native.PostMessageW(recipient, press, (IntPtr)(int)mask, lp);
                Thread.Sleep(holdMs);
                Native.PostMessageW(recipient, up, IntPtr.Zero, lp);
                Thread.Sleep(holdMs);
            }

            return new StepResult(true, $"clicked {button} x{times} at ({screenX},{screenY}) -> recipient {recipient}");
        }
        catch (Exception e)
        {
            return new StepResult(false, e.Message);
        }
    }

    /// <summary>
    /// Press at one point, move through the given points with the button held,
    /// then release. Each move carries MK_LBUTTON so the target sees a drag.
    /// </summary>
    public static StepResult Drag(long handle, int[][] path, string button = "left", int holdMs = -1, bool descend = true)
    {
        if (holdMs < 0) holdMs = WindowMessageHoldMs;
        if (path == null || path.Length < 2)
            return new StepResult(false, "INVALID_ARGUMENT: drag needs at least a start and an end point");
        try
        {
            var start = path[0];
            var recipient = (IntPtr)ResolveMouseRecipient(handle, start[0], start[1], descend);

            uint down, up, mask;
            switch (button.ToLowerInvariant())
            {
                case "right": down = Native.WM_RBUTTONDOWN; up = Native.WM_RBUTTONUP; mask = Native.MK_RBUTTON; break;
                case "middle": down = Native.WM_MBUTTONDOWN; up = Native.WM_MBUTTONUP; mask = Native.MK_MBUTTON; break;
                default: down = Native.WM_LBUTTONDOWN; up = Native.WM_LBUTTONUP; mask = Native.MK_LBUTTON; break;
            }

            IntPtr Pack(int sx, int sy)
            {
                var p = new Native.POINT { X = sx, Y = sy };
                Native.ScreenToClient(recipient, ref p);
                return unchecked((IntPtr)(int)((p.Y << 16) | (p.X & 0xFFFF)));
            }

            // Move onto the start without the button, then press.
            Native.PostMessageW(recipient, Native.WM_MOUSEMOVE, IntPtr.Zero, Pack(start[0], start[1]));
            Thread.Sleep(holdMs);
            Native.PostMessageW(recipient, down, (IntPtr)(int)mask, Pack(start[0], start[1]));
            Thread.Sleep(holdMs);

            // Every intermediate move carries the button mask.
            for (var i = 1; i < path.Length; i++)
            {
                Native.PostMessageW(recipient, Native.WM_MOUSEMOVE,
                    (IntPtr)(int)mask, Pack(path[i][0], path[i][1]));
                Thread.Sleep(holdMs);
            }

            var end = path[path.Length - 1];
            Native.PostMessageW(recipient, up, IntPtr.Zero, Pack(end[0], end[1]));
            Thread.Sleep(holdMs);

            return new StepResult(true,
                $"dragged {button} through {path.Length} point(s) -> recipient {recipient}");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    /// <summary>Move the pointer inside a window by posting WM_MOUSEMOVE.</summary>
    public static StepResult Move(long handle, int screenX, int screenY, int holdMs = -1, bool descend = true)
    {
        if (holdMs < 0) holdMs = WindowMessageHoldMs;
        try
        {
            var recipient = (IntPtr)ResolveMouseRecipient(handle, screenX, screenY, descend);
            var pt = new Native.POINT { X = screenX, Y = screenY };
            Native.ScreenToClient(recipient, ref pt);
            var lp = unchecked((IntPtr)(int)((pt.Y << 16) | (pt.X & 0xFFFF)));
            var ok = Native.PostMessageW(recipient, Native.WM_MOUSEMOVE, IntPtr.Zero, lp);
            return new StepResult(ok, ok ? $"moved to ({screenX},{screenY})" : "PostMessage returned false");
        }
        catch (Exception e)
        {
            return new StepResult(false, e.Message);
        }
    }

    /// <summary>Scroll with the wheel at a screen point (WM_MOUSEWHEEL carries screen coords).</summary>
    public static StepResult Scroll(long handle, int screenX, int screenY, int delta, int holdMs = -1, bool descend = true)
    {
        if (holdMs < 0) holdMs = WindowMessageHoldMs;
        try
        {
            var recipient = (IntPtr)ResolveMouseRecipient(handle, screenX, screenY, descend);
            // WM_MOUSEWHEEL lParam is in SCREEN coordinates, wParam high word is the delta.
            var wParam = unchecked((IntPtr)(int)((delta << 16) & 0xFFFF0000));
            var lp = unchecked((IntPtr)(int)((screenY << 16) | (screenX & 0xFFFF)));
            var ok = Native.PostMessageW(recipient, Native.WM_MOUSEWHEEL, wParam, lp);
            return new StepResult(ok, ok ? $"scrolled {delta} at ({screenX},{screenY})" : "PostMessage returned false");
        }
        catch (Exception e)
        {
            return new StepResult(false, e.Message);
        }
    }

    /// <summary>
    /// Bring a window to the foreground without moving the pointer. Needed for
    /// targets (the desktop) that only act on messages while they are active.
    /// </summary>
    public static StepResult Activate(long handle)
    {
        try
        {
            var h = (IntPtr)handle;
            if (!Native.IsWindow(h)) return new StepResult(false, "window is gone");
            var ok = Native.SetForegroundWindow(h);
            if (!ok) Native.ShowWindow(h, Native.SW_SHOW);
            var now = Native.GetForegroundWindow() == h;
            return new StepResult(now, now ? $"activated {handle}" : "could not activate (Windows may refuse SetForegroundWindow)");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    /// <summary>Minimize a window (ShowWindow SW_MINIMIZE).</summary>
    public static StepResult Minimize(long handle)
    {
        try
        {
            var ok = Native.ShowWindow((IntPtr)handle, Native.SW_MINIMIZE);
            return new StepResult(ok, ok ? $"minimized {handle}" : "ShowWindow returned false");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    /// <summary>Restore a minimized window (ShowWindow SW_RESTORE).</summary>
    public static StepResult Restore(long handle)
    {
        try
        {
            var ok = Native.ShowWindow((IntPtr)handle, Native.SW_RESTORE);
            return new StepResult(ok, ok ? $"restored {handle}" : "ShowWindow returned false");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    /// <summary>
    /// Force the window to repaint now.
    ///
    /// Posted mouse messages reach the target's handlers, but they do not make
    /// Windows invalidate or repaint the window the way real input does. A
    /// control that only draws in WM_PAINT therefore looks unchanged until
    /// something else redraws it. RedrawWindow(RDW_UPDATENOW) sends WM_PAINT
    /// synchronously so the effect of a drag is visible.
    /// </summary>
    public static StepResult Redraw(long handle, bool includeFrame = false)
    {
        try
        {
            var flags = Native.RDW_INVALIDATE | Native.RDW_ERASE | Native.RDW_ALLCHILDREN
                      | Native.RDW_UPDATENOW | Native.RDW_ERASENOW;
            if (includeFrame) flags |= Native.RDW_FRAME;
            var ok = Native.RedrawWindow((IntPtr)handle, IntPtr.Zero, IntPtr.Zero, flags);
            if (!ok) return new StepResult(false, "RedrawWindow returned false");
            Native.UpdateWindow((IntPtr)handle);
            return new StepResult(true, $"redrawn {handle}");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    /// <summary>Describe the child-window structure under a point (diagnostics).</summary>
    public static string DescribePoint(long handle, int screenX, int screenY)
    {
        var sb = new StringBuilder();
        var recipient = (IntPtr)handle;
        var pt = new Native.POINT { X = screenX, Y = screenY };
        Native.ScreenToClient(recipient, ref pt);
        sb.AppendLine($"top hwnd={handle} class={Native.WindowClass(recipient)} client=({pt.X},{pt.Y})");
        for (var guard = 0; guard < 64; guard++)
        {
            var child = Native.ChildWindowFromPointEx(recipient, pt, 0);
            if (child == IntPtr.Zero || child == recipient) break;
            recipient = child;
            var cpt = new Native.POINT { X = screenX, Y = screenY };
            Native.ScreenToClient(recipient, ref cpt);
            sb.AppendLine($"  child hwnd={recipient.ToInt64()} class={Native.WindowClass(recipient)} text='{Native.WindowText(recipient)}' client=({cpt.X},{cpt.Y})");
            pt = cpt;
        }
        return sb.ToString();
    }
}

/// <summary>
/// Clipboard text, set so a following Ctrl+V pastes it. Used by the paste path:
/// set the text here, then SendInput a Ctrl+V chord into the focused control.
/// </summary>
public static class ClipboardHelper
{
    public static StepResult SetText(string text)
    {
        if (text == null) return new StepResult(false, "text is null");
        // OpenClipboard fails when another process holds it; retry briefly so a
        // slow clipboard owner does not make the whole paste fail.
        var ok = false;
        for (var attempt = 0; attempt < 10; attempt++)
        {
            if (Native.OpenClipboard(IntPtr.Zero)) { ok = true; break; }
            Thread.Sleep(30);
        }
        if (!ok)
            return new StepResult(false, "OpenClipboard failed (another app holds the clipboard)");
        try
        {
            Native.EmptyClipboard();
            // UTF-16LE plus a NUL terminator, the format CF_UNICODETEXT expects.
            var bytes = System.Text.Encoding.Unicode.GetBytes(text + "\0");
            var hMem = Native.GlobalAlloc(Native.GMEM_MOVEABLE, (UIntPtr)bytes.Length);
            if (hMem == IntPtr.Zero) return new StepResult(false, "GlobalAlloc failed");
            var ptr = Native.GlobalLock(hMem);
            if (ptr == IntPtr.Zero) { return new StepResult(false, "GlobalLock failed"); }
            System.Runtime.InteropServices.Marshal.Copy(bytes, 0, ptr, bytes.Length);
            Native.GlobalUnlock(hMem);
            if (Native.SetClipboardData(Native.CF_UNICODETEXT, hMem) == IntPtr.Zero)
                return new StepResult(false, "SetClipboardData failed");
            return new StepResult(true, $"clipboard set to {text.Length} char(s)");
        }
        finally
        {
            Native.CloseClipboard();
        }
    }
}

/// <summary>
/// Real input injection through SendInput. Unlike the PostMessage path, this
/// needs the target window foreground and is subject to whatever input filters
/// the desktop runs; it is the fallback for controls that ignore posted
/// messages, and the only path that makes a chat app's paste reliable.
/// Coordinates are screen pixels, so the caller resolves a window to a point
/// first (see ResolveScreenPoint).
/// </summary>
public static class SendInputHelper
{
    // SendInput counts mouse positions across all displays in 65,536 steps.
    // Rounding up lands on the same pixel when Windows rounds down.
    private static uint ToAbsolute(int screen, int extent)
    {
        if (extent <= 0) return 0;
        return (uint)Math.Ceiling((double)screen * 65536 / extent);
    }

    private static bool Send(Native.INPUT[] inputs)
    {
        if (inputs.Length == 0) return true;
        uint sent = Native.SendInput((uint)inputs.Length, inputs, Marshal.SizeOf<Native.INPUT>());
        return sent == (uint)inputs.Length;
    }

    private static uint ButtonFlags(string button, bool down)
    {
        switch (button.ToLowerInvariant())
        {
            case "right": return down ? Native.MOUSEEVENTF_RIGHTDOWN : Native.MOUSEEVENTF_RIGHTUP;
            case "middle": return down ? Native.MOUSEEVENTF_MIDDLEDOWN : Native.MOUSEEVENTF_MIDDLEUP;
            default: return down ? Native.MOUSEEVENTF_LEFTDOWN : Native.MOUSEEVENTF_LEFTUP;
        }
    }

    /// <summary>Move the pointer and click at a screen point. Count &gt; 1 sends
    /// that many balanced down/up pairs; a true double-click is two of these.</summary>
    public static StepResult Click(int screenX, int screenY, string button = "left", int count = 1, int holdMs = 30)
    {
        try
        {
            var w = Native.GetSystemMetrics(Native.SM_CXVIRTUALSCREEN);
            var h = Native.GetSystemMetrics(Native.SM_CYVIRTUALSCREEN);
            var ox = Native.GetSystemMetrics(Native.SM_XVIRTUALSCREEN);
            var oy = Native.GetSystemMetrics(Native.SM_YVIRTUALSCREEN);
            var ax = ToAbsolute(screenX - ox, w);
            var ay = ToAbsolute(screenY - oy, h);

            var list = new List<Native.INPUT> {
                new Native.INPUT {
                    type = Native.INPUT_MOUSE,
                    u = new Native.InputUnion { mi = new Native.MOUSEINPUT {
                        dx = (int)ax, dy = (int)ay,
                        flags = Native.MOUSEEVENTF_MOVE | Native.MOUSEEVENTF_ABSOLUTE } }
                }
            };
            var times = Math.Max(1, count);
            for (var i = 0; i < times; i++)
            {
                foreach (var down in new[] { true, false })
                {
                    list.Add(new Native.INPUT {
                        type = Native.INPUT_MOUSE,
                        u = new Native.InputUnion { mi = new Native.MOUSEINPUT {
                            dx = (int)ax, dy = (int)ay, flags = ButtonFlags(button, down) } }
                    });
                }
                if (i < times - 1 && holdMs > 0) Thread.Sleep(holdMs);
            }
            return Send(list.ToArray())
                ? new StepResult(true, $"sendinput clicked {button} x{times} at ({screenX},{screenY})")
                : new StepResult(false, "SendInput dropped one or more events (filter?)");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    /// <summary>Move the pointer to a screen point without clicking.</summary>
    public static StepResult Move(int screenX, int screenY)
    {
        try
        {
            if (Native.SetCursorPos(screenX, screenY))
                return new StepResult(true, $"moved to ({screenX},{screenY})");
            return new StepResult(false, "SetCursorPos failed");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    /// <summary>Press a key chord by virtual-key code, modifiers held. Uses
    /// KEYBDINPUT with scan codes so the target sees modifiers as held.</summary>
    public static StepResult Chord(ushort key, ushort[] modifiers, bool extended = false, int holdMs = 30)
    {
        try
        {
            var list = new List<Native.INPUT>();
            foreach (var m in modifiers)
                list.Add(KeyInput(m, true, extended, holdMs));
            list.Add(KeyInput(key, true, extended, holdMs));
            list.Add(KeyInput(key, false, extended, holdMs));
            foreach (var m in modifiers.Reverse())
                list.Add(KeyInput(m, false, extended, holdMs));
            return Send(list.ToArray())
                ? new StepResult(true, $"sendinput chord vk={key} mods=[{string.Join(",", modifiers)}]")
                : new StepResult(false, "SendInput dropped one or more events (filter?)");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    private static Native.INPUT KeyInput(ushort vk, bool down, bool extended, int holdMs)
    {
        // GetKeyboardState is not used here; SendInput carries its own flags.
        // Scan code lets the target distinguish left/right keys.
        ushort scan = 0;
        try { scan = (ushort)Native.MapVirtualKeyEx(vk, 0, Native.GetKeyboardLayout(0)); }
        catch { scan = 0; }
        uint flags = Native.KEYEVENTF_EXTENDEDKEY;
        if (!down) flags |= Native.KEYEVENTF_KEYUP;
        if (holdMs > 0) Thread.Sleep(holdMs);
        return new Native.INPUT {
            type = Native.INPUT_KEYBOARD,
            u = new Native.InputUnion { ki = new Native.KEYBDINPUT {
                wVk = vk, wScan = scan, flags = extended ? flags : (down ? 0u : Native.KEYEVENTF_KEYUP) } }
        };
    }

    /// <summary>Type literal text via KEYEVENTF_UNICODE. This is the path a chat
    /// app's self-drawn input accepts when posted WM_CHAR does not land.</summary>
    public static StepResult TypeText(string text, int intervalMs = 8)
    {
        try
        {
            if (text.Contains('\0')) return new StepResult(false, "INVALID_ARGUMENT: text cannot contain NUL");
            var list = new List<Native.INPUT>();
            foreach (var ch in text)
            {
                // KEYEVENTF_UNICODE sends one UTF-16 code unit per event.
                list.Add(new Native.INPUT { type = Native.INPUT_KEYBOARD,
                    u = new Native.InputUnion { ki = new Native.KEYBDINPUT {
                        wScan = ch, flags = Native.KEYEVENTF_UNICODE } } });
                list.Add(new Native.INPUT { type = Native.INPUT_KEYBOARD,
                    u = new Native.InputUnion { ki = new Native.KEYBDINPUT {
                        wScan = ch, flags = Native.KEYEVENTF_UNICODE | Native.KEYEVENTF_KEYUP } } });
                if (intervalMs > 0) Thread.Sleep(intervalMs);
            }
            return Send(list.ToArray())
                ? new StepResult(true, $"sendinput typed {text.Length} char(s)")
                : new StepResult(false, "SendInput dropped one or more events (filter?)");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    /// <summary>Scroll at the current pointer position. delta &gt; 0 is up.</summary>
    public static StepResult Scroll(int delta)
    {
        try
        {
            var input = new Native.INPUT { type = Native.INPUT_MOUSE,
                u = new Native.InputUnion { mi = new Native.MOUSEINPUT {
                    mouseData = (uint)delta, flags = Native.MOUSEEVENTF_WHEEL } } };
            return Send(new[] { input })
                ? new StepResult(true, $"sendinput scrolled {delta}")
                : new StepResult(false, "SendInput dropped the wheel event");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }
}
