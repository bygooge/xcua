// PccUia — UI Automation bridge for self-drawn controls that have no child
// HWND (WPF TextBox, explorer address bar, Electron content). Works in the
// background; pairs with the PostMessage path in PccControl.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Text;
using System.Windows.Automation;

namespace Pcc;

/// <summary>One element in a UIA subtree listing.</summary>
public sealed class UiaNode
{
    public long Handle { get; set; }
    /// <summary>UIA runtime id, stable only within one session; it changes when
    /// the element or window is recreated. Printed as a decimal so a caller can
    /// feed it back to `uia-invoke-id`.</summary>
    public long RuntimeId { get; set; }
    public string ControlType { get; set; } = "";
    public string Name { get; set; } = "";
    public string ClassName { get; set; } = "";
    public string Value { get; set; } = "";
    public string Patterns { get; set; } = "";
    public int Depth { get; set; }
    public int X { get; set; }
    public int Y { get; set; }
    public int W { get; set; }
    public int H { get; set; }
}

public static class PccUia
{
    private static AutomationElement? Root() => AutomationElement.RootElement;

    private static AutomationElement? TopWindow(string titleFragment)
    {
        var root = Root();
        if (root == null) return null;
        AutomationElement? partial = null;
        var all = root.FindAll(TreeScope.Children, Condition.TrueCondition);
        foreach (AutomationElement w in all)
        {
            try
            {
                var name = w.Current.Name ?? "";
                if (string.Equals(name, titleFragment, StringComparison.OrdinalIgnoreCase))
                    return w;
                if (partial == null && name.IndexOf(titleFragment, StringComparison.OrdinalIgnoreCase) >= 0)
                    partial = w;
            }
            catch { }
        }
        return partial;
    }

    private static AutomationElement? TopWindowByHandle(long handle)
    {
        var root = Root();
        if (root == null) return null;
        var cond = new PropertyCondition(AutomationElement.NativeWindowHandleProperty, (int)handle);
        return root.FindFirst(TreeScope.Children, cond);
    }

    private static AutomationElement? ResolveTop(Dictionary<string, string> f)
    {
        if (f.TryGetValue("hwnd", out var h))
            return TopWindowByHandle(long.Parse(h));
        if (!f.TryGetValue("title", out var t)) throw new ArgumentException("need --title or --hwnd");
        return TopWindow(t) ?? throw new ArgumentException($"no visible window matching '{t}'");
    }

    private static string PatternsOf(AutomationElement e)
    {
        var names = new List<string>();
        foreach (var p in e.GetSupportedPatterns())
        {
            var n = p.ProgrammaticName;
            const string suffix = "PatternIdentifiers.Pattern";
            if (n.EndsWith(suffix))
                names.Add(n.Substring(0, n.Length - suffix.Length));
        }
        return string.Join(",", names);
    }

    private static string ValueOf(AutomationElement e)
    {
        try
        {
            if (e.TryGetCurrentPattern(ValuePattern.Pattern, out var o) && o is ValuePattern vp)
            {
                var v = vp.Current.Value;
                return v.Length > 80 ? v.Substring(0, 80) + "…" : v;
            }
        }
        catch { /* value not readable */ }
        return "";
    }

    /// <summary>List the UIA subtree of a window, capped by depth and count.</summary>
    public static List<UiaNode> Tree(string titleFragment, int maxDepth = 12, int maxElements = 400)
    {
        var top = TopWindow(titleFragment) ?? throw new ArgumentException($"no window '{titleFragment}'");
        var list = new List<UiaNode>();
        Walk(top, 0, maxDepth, maxElements, list);
        return list;
    }

    private static void Walk(AutomationElement e, int depth, int maxDepth, int budget, List<UiaNode> list)
    {
        if (depth > maxDepth || list.Count >= budget) return;
        var cond = Condition.TrueCondition;
        var children = e.FindAll(TreeScope.Children, cond);
        foreach (AutomationElement c in children)
        {
            if (list.Count >= budget) return;
            try
            {
                list.Add(new UiaNode
                {
                    Handle = c.Current.NativeWindowHandle,
                    RuntimeId = RuntimeIdOf(c),
                    ControlType = c.Current.ControlType == null ? "" : c.Current.ControlType.ProgrammaticName.Replace("ControlType.", ""),
                    Name = Trunc(c.Current.Name, 60),
                    ClassName = Trunc(c.Current.ClassName, 40),
                    Value = ValueOf(c),
                    Patterns = PatternsOf(c),
                    Depth = depth + 1,
                    X = (int)c.Current.BoundingRectangle.X,
                    Y = (int)c.Current.BoundingRectangle.Y,
                    W = (int)c.Current.BoundingRectangle.Width,
                    H = (int)c.Current.BoundingRectangle.Height,
                });
            }
            catch { /* element vanished mid-walk */ }
            Walk(c, depth + 1, maxDepth, budget, list);
        }
    }

    private static string Trunc(string? s, int n)
    {
        if (string.IsNullOrEmpty(s)) return "";
        return s.Length <= n ? s : s.Substring(0, n) + "…";
    }

    /// <summary>RuntimeId as a decimal. UIA hands back an int[] whose first
    /// element is the anonymous-runtime bucket (42/41); joining the rest gives a
    /// value that round-trips through long.Parse for most controls.</summary>
    private static long RuntimeIdOf(AutomationElement e)
    {
        try
        {
            var ids = e.GetCurrentPropertyValue(AutomationElement.RuntimeIdProperty) as int[];
            if (ids == null || ids.Length == 0) return 0;
            // Skip the leading bucket marker (0x42/0x41) when present.
            var start = ids.Length >= 2 && (ids[0] == 0x41 || ids[0] == 0x42) ? 1 : 0;
            long value = 0;
            for (var i = start; i < ids.Length && i < start + 4; i++)
                value = (value << 16) | (uint)ids[i];
            return value;
        }
        catch { return 0; }
    }

    /// <summary>Find elements by name substring under a window.</summary>
    public static List<UiaNode> Find(string titleFragment, string nameContains, int limit = 20)
    {
        var top = TopWindow(titleFragment) ?? throw new ArgumentException($"no window '{titleFragment}'");
        var all = top.FindAll(TreeScope.Descendants, Condition.TrueCondition);
        var hits = new List<UiaNode>();
        foreach (AutomationElement e in all)
        {
            if (hits.Count >= limit) break;
            try
            {
                var name = e.Current.Name ?? "";
                if (name.IndexOf(nameContains, StringComparison.OrdinalIgnoreCase) >= 0)
                    hits.Add(new UiaNode
                    {
                        ControlType = e.Current.ControlType?.ProgrammaticName.Replace("ControlType.", "") ?? "",
                        RuntimeId = RuntimeIdOf(e),
                        Name = Trunc(name, 60),
                        ClassName = Trunc(e.Current.ClassName, 40),
                        Value = ValueOf(e),
                        Patterns = PatternsOf(e),
                        X = (int)e.Current.BoundingRectangle.X,
                        Y = (int)e.Current.BoundingRectangle.Y,
                        W = (int)e.Current.BoundingRectangle.Width,
                        H = (int)e.Current.BoundingRectangle.Height,
                    });
            }
            catch { }
        }
        return hits;
    }

    /// <summary>Invoke a control (click) through InvokePattern.</summary>
    public static StepResult Invoke(Dictionary<string, string> f)
    {
        var el = FindElement(f);
        if (el == null) return new StepResult(false, "no element matched");
        try
        {
            if (el.TryGetCurrentPattern(InvokePattern.Pattern, out var o) && o is InvokePattern ip)
            {
                var name = el.Current.Name ?? "";
                var before = Snapshot(el);
                ip.Invoke();

                // Invoke returns once the request was dispatched. Verify what
                // actually happened: the element may vanish (dialog closed), its
                // state may change, or it may be unchanged (handler ignored it).
                var state = AfterInvoke(el, before);
                return new StepResult(true, $"invoked '{name}' ({state})");
            }
            return new StepResult(false, "element has no InvokePattern");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    /// <summary>Set text through ValuePattern (WPF TextBox, address bars...).</summary>
    public static StepResult SetValue(Dictionary<string, string> f)
    {
        var el = FindElement(f);
        if (el == null) return new StepResult(false, "no element matched");
        if (!f.TryGetValue("text", out var text)) throw new ArgumentException("need --text");
        try
        {
            if (el.TryGetCurrentPattern(ValuePattern.Pattern, out var o) && o is ValuePattern vp)
            {
                if (vp.Current.IsReadOnly) return new StepResult(false, "element is read-only");
                vp.SetValue(text);

                // Read back: SetValue succeeding only means the call returned.
                // UIA providers differ (explorer's search box accepts it, some
                // legacy controls drop it), so report what the value actually is.
                var after = ReadValueFresh(el);
                if (string.Equals(after, text, StringComparison.Ordinal))
                    return new StepResult(true, $"set value on '{el.Current.Name}' (verified)");
                return new StepResult(false,
                    $"value-mismatch: SetValue returned but the element reads '{Trunc(after, 60)}' " +
                    $"instead of '{Trunc(text, 60)}'");
            }
            return new StepResult(false, "element has no ValuePattern");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    /// <summary>Select an item without invoking it (SelectionItemPattern.Select).</summary>
    public static StepResult SelectOnly(Dictionary<string, string> f)
    {
        var el = FindElement(f);
        if (el == null) return new StepResult(false, "no element matched");
        try
        {
            if (el.TryGetCurrentPattern(SelectionItemPattern.Pattern, out var o) && o is SelectionItemPattern sp)
            {
                sp.Select();
                return new StepResult(true, $"selected '{el.Current.Name}'");
            }
            return new StepResult(false, "element has no SelectionItemPattern");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    /// <summary>Capture the element axes that can change after a press.</summary>
    private static string Snapshot(AutomationElement e)
    {
        var parts = new List<string>();
        try
        {
            parts.Add("enabled=" + (e.Current.IsEnabled ? "1" : "0"));
            parts.Add("offscreen=" + (e.Current.IsOffscreen ? "1" : "0"));
        }
        catch { }
        try
        {
            if (e.TryGetCurrentPattern(TogglePattern.Pattern, out var t) && t is TogglePattern tp)
                parts.Add("toggle=" + tp.Current.ToggleState);
        }
        catch { }
        try
        {
            if (e.TryGetCurrentPattern(ExpandCollapsePattern.Pattern, out var x) && x is ExpandCollapsePattern ec)
                parts.Add("expanded=" + ec.Current.ExpandCollapseState);
        }
        catch { }
        try
        {
            if (e.TryGetCurrentPattern(SelectionItemPattern.Pattern, out var sl) && sl is SelectionItemPattern sp)
                parts.Add("selected=" + (sp.Current.IsSelected ? "1" : "0"));
        }
        catch { }
        return string.Join(" ", parts);
    }

    /// <summary>Classify what an Invoke changed, without claiming more than observed.</summary>
    private static string AfterInvoke(AutomationElement e, string before)
    {
        string after;
        try { after = Snapshot(e); }
        catch (ElementNotAvailableException) { return "element-gone"; }
        catch (Exception) { return "state-unreadable"; }
        if (after == before) return "no-visible-change";
        return "changed: " + after;
    }

    /// <summary>
    /// Read a ValuePattern value without the cached Current snapshot. The
    /// AutomatinElement.Current cache can serve a stale value right after a
    /// write, so re-acquire the pattern each time.
    /// </summary>
    private static string ReadValueFresh(AutomationElement e)
    {
        try
        {
            if (e.TryGetCurrentPattern(ValuePattern.Pattern, out var o) && o is ValuePattern vp)
                return vp.Current.Value ?? "";
        }
        catch { }
        return "";
    }

    /// <summary>Toggle (checkbox, expand/collapse).</summary>
    public static StepResult Toggle(Dictionary<string, string> f)
    {
        var el = FindElement(f);
        if (el == null) return new StepResult(false, "no element matched");
        try
        {
            if (el.TryGetCurrentPattern(TogglePattern.Pattern, out var o) && o is TogglePattern tp)
            {
                tp.Toggle();
                return new StepResult(true, $"toggled '{el.Current.Name}' -> {tp.Current.ToggleState}");
            }
            if (el.TryGetCurrentPattern(ExpandCollapsePattern.Pattern, out var o2) && o2 is ExpandCollapsePattern ec)
            {
                if (ec.Current.ExpandCollapseState == ExpandCollapseState.Collapsed) ec.Expand();
                else ec.Collapse();
                return new StepResult(true, $"expanded/collapsed '{el.Current.Name}'");
            }
            return new StepResult(false, "element has no Toggle/ExpandCollapse pattern");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    /// <summary>Select an item (list, tab, menu).</summary>
    public static StepResult Select(Dictionary<string, string> f)
    {
        var el = FindElement(f);
        if (el == null) return new StepResult(false, "no element matched");
        try
        {
            if (el.TryGetCurrentPattern(SelectionItemPattern.Pattern, out var o) && o is SelectionItemPattern sp)
            {
                sp.Select();
                return new StepResult(true, $"selected '{el.Current.Name}'");
            }
            return new StepResult(false, "element has no SelectionItemPattern");
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    /// <summary>Read the current value of an element.</summary>
    public static StepResult Read(Dictionary<string, string> f)
    {
        var el = FindElement(f);
        if (el == null) return new StepResult(false, "no element matched");
        try
        {
            var v = ValueOfFull(el);
            if (string.IsNullOrEmpty(v))
            {
                // A container (ToolBar, Pane) exposes no value; its name still
                // carries information, and an empty read is not a failure.
                var name = el.Current.Name ?? "";
                return new StepResult(true, name.Length > 0 ? "(name) " + name : "(no value)");
            }
            return new StepResult(true, v);
        }
        catch (Exception e) { return new StepResult(false, e.Message); }
    }

    private static string ValueOfFull(AutomationElement e)
    {
        if (e.TryGetCurrentPattern(ValuePattern.Pattern, out var o) && o is ValuePattern vp)
            return vp.Current.Value;
        if (e.TryGetCurrentPattern(TextPattern.Pattern, out var o2) && o2 is TextPattern tp)
        {
            var sb = new StringBuilder();
            foreach (var r in tp.GetSelection()) sb.AppendLine(r.GetText(-1));
            return sb.ToString();
        }
        return e.Current.Name ?? "";
    }

    private static AutomationElement? FindElement(Dictionary<string, string> f)
    {
        var top = ResolveTop(f);
        if (top == null) return null;
        AutomationElement? el = null;
        if (f.TryGetValue("runtimeid", out var ridText) && long.TryParse(ridText, out var rid))
        {
            // RuntimeId is the most precise selector: no name ambiguity. It is
            // valid only until the element is recreated, so a miss here means
            // "re-list with uia-find", not "try another control".
            var all = top.FindAll(TreeScope.Descendants, Condition.TrueCondition);
            foreach (AutomationElement e in all)
            {
                try { if (RuntimeIdOf(e) == rid) return e; }
                catch { }
            }
            return null;
        }
        if (f.TryGetValue("name", out var name))
        {
            var hits = new List<AutomationElement>();
            var all = top.FindAll(TreeScope.Descendants, Condition.TrueCondition);
            foreach (AutomationElement e in all)
            {
                try
                {
                    var n = e.Current.Name ?? "";
                    if (n.IndexOf(name, StringComparison.OrdinalIgnoreCase) >= 0)
                    {
                        hits.Add(e);
                        if (hits.Count >= 30) break;
                    }
                }
                catch { }
            }
            // A name that exactly matches one control is that control. Taking the
            // first substring hit instead let "加" reach "内存添加" and "清除"
            // reach "内存清除", so the call reported OK while acting on the wrong
            // button. Exact wins unless --name-eq is refused, and an ambiguous
            // exact match still falls through to the indexed list.
            if (!f.ContainsKey("any-name"))
            {
                var exact = hits.Where(e =>
                {
                    try { return string.Equals(e.Current.Name ?? "", name, StringComparison.OrdinalIgnoreCase); }
                    catch { return false; }
                }).ToList();
                if (exact.Count == 1) el = exact[0];
            }
            if (el != null) return el;
            if (hits.Count == 0) return null;
            var idx = f.TryGetValue("index", out var i) ? int.Parse(i) : 0;
            if (idx < 0 || idx >= hits.Count)
                throw new ArgumentOutOfRangeException("index",
                    $"--index {idx} is out of range: only {hits.Count} element(s) matched '{name}'. " +
                    "Refusing to fall back to a different element; re-run with uia-find to see the candidates.");
            el = hits[idx];
        }
        else if (f.TryGetValue("controltype", out var ct))
        {
            var want = ct.Trim();
            var all = top.FindAll(TreeScope.Descendants, Condition.TrueCondition);
            var hits = new List<AutomationElement>();
            foreach (AutomationElement e in all)
            {
                try
                {
                    var t = e.Current.ControlType?.ProgrammaticName.Replace("ControlType.", "") ?? "";
                    if (string.Equals(t, want, StringComparison.OrdinalIgnoreCase)) hits.Add(e);
                }
                catch { }
            }
            if (hits.Count == 0) return null;
            var idx = f.TryGetValue("index", out var i2) ? int.Parse(i2) : 0;
            if (idx < 0 || idx >= hits.Count)
                throw new ArgumentOutOfRangeException("index",
                    $"--index {idx} is out of range: only {hits.Count} element(s) matched controltype '{want}'. " +
                    "Refusing to fall back to a different element.");
            el = hits[idx];
        }
        else if (f.TryGetValue("clickpoint", out var cp))
        {
            // "x,y" screen point: hit-test through UIA
            var parts = cp.Split(',');
            var x = int.Parse(parts[0]);
            var y = int.Parse(parts[1]);
            // Scan for the deepest element whose bounding rect contains the point.
            var all = top.FindAll(TreeScope.Descendants, Condition.TrueCondition);
            var bestArea = double.MaxValue;
            foreach (AutomationElement e in all)
            {
                try
                {
                    var r = e.Current.BoundingRectangle;
                    if (r.IsEmpty) continue;
                    if (x < r.Left || x > r.Right || y < r.Top || y > r.Bottom) continue;
                    var area = r.Width * r.Height;
                    if (area < bestArea) { bestArea = area; el = e; }
                }
                catch { }
            }
        }
        return el;
    }

    /// <summary>First node matching a name substring, with its rectangle.</summary>
    public static UiaNode? FirstNode(string titleFragment, string name, Dictionary<string, string> f)
    {
        AutomationElement? top = null;
        try
        {
            top = f.TryGetValue("hwnd", out var h) ? TopWindowByHandle(long.Parse(h)) : TopWindow(titleFragment);
        }
        catch { }
        if (top == null) return null;
        var el = FirstDescendantNamed(top, name);
        if (el == null) return null;
        try
        {
            var r = el.Current.BoundingRectangle;
            return new UiaNode
            {
                ControlType = el.Current.ControlType?.ProgrammaticName.Replace("ControlType.", "") ?? "",
                Name = el.Current.Name ?? "",
                ClassName = el.Current.ClassName ?? "",
                X = (int)r.X, Y = (int)r.Y, W = (int)r.Width, H = (int)r.Height,
            };
        }
        catch { return null; }
    }

    /// <summary>Poll until a name substring is present or absent under the window.</summary>
    public static StepResult Wait(string titleFragment, string name, bool wantPresent,
                                  int timeoutMs, int pollMs, Dictionary<string, string> f)
    {
        var sw = System.Diagnostics.Stopwatch.StartNew();
        var attempts = 0;
        string last = "";
        while (true)
        {
            attempts++;
            AutomationElement? top = null;
            try
            {
                top = f.TryGetValue("hwnd", out var h) ? TopWindowByHandle(long.Parse(h)) : TopWindow(titleFragment);
                if (top == null)
                {
                    last = "window-not-found";
                }
                else
                {
                    var found = FirstDescendantNamed(top, name);
                    if (found != null)
                    {
                        if (wantPresent)
                            return new StepResult(true,
                                $"appeared after {attempts} poll(s), {sw.ElapsedMilliseconds}ms: '{found.Current.Name}'");
                        last = "still-present";
                    }
                    else
                    {
                        if (!wantPresent)
                            return new StepResult(true,
                                $"disappeared after {attempts} poll(s), {sw.ElapsedMilliseconds}ms");
                        last = "not-present";
                    }
                }
            }
            catch (Exception e) { last = e.Message; }

            if (sw.ElapsedMilliseconds >= timeoutMs)
                return new StepResult(false,
                    $"timeout after {timeoutMs}ms ({attempts} polls): waiting for '{name}' to " +
                    (wantPresent ? "appear" : "disappear") + " — " + last);

            var nap = Math.Min(pollMs, Math.Max(1, timeoutMs - (int)sw.ElapsedMilliseconds));
            System.Threading.Thread.Sleep(nap);
        }
    }

    private static AutomationElement? FirstDescendantNamed(AutomationElement top, string name)
    {
        var all = top.FindAll(TreeScope.Descendants, Condition.TrueCondition);
        foreach (AutomationElement e in all)
        {
            try
            {
                var n = e.Current.Name ?? "";
                if (n.IndexOf(name, StringComparison.OrdinalIgnoreCase) >= 0) return e;
            }
            catch { }
        }
        return null;
    }

}
