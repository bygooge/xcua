// PccShot — window capture for pcc.
//
// Two paths:
//   PrintWindow(PW_RENDERFULLCONTENT) renders the window's own content, so it
//     works when the window is covered by another one (verified on this machine:
//     an occluded explorer window came back with its real contents, while
//     CopyFromScreen returned the covering window's pixels).
//   CopyFromScreen reads the actual screen pixels; the only option for a
//     region that is not a whole window.
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

namespace Pcc;

public sealed class PccShot
{
    public sealed class Rect { public int Left, Top, Width, Height; }

    [DllImport("user32.dll")]
    private static extern int GetSystemMetrics(int nIndex);

    [DllImport("user32.dll", SetLastError = true)]
    private static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);

    [DllImport("user32.dll", SetLastError = true)]
    private static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint nFlags);

    [DllImport("user32.dll")]
    private static extern bool IsWindow(IntPtr hWnd);

    [StructLayout(LayoutKind.Sequential)]
    private struct RECT { public int Left, Top, Right, Bottom; }

    /// <summary>PW_RENDERFULLCONTENT: render DirectComposition/DirectX content too.</summary>
    private const uint PW_RENDERFULLCONTENT = 0x00000002;

    public static Rect FullScreen()
    {
        return new Rect
        {
            Left = 0, Top = 0,
            Width = GetSystemMetrics(0),   // SM_CXSCREEN
            Height = GetSystemMetrics(1),  // SM_CYSCREEN
        };
    }

    /// <summary>Window bounds in physical screen pixels.</summary>
    public static Rect WindowRect(long handle)
    {
        RECT r;
        if (!GetWindowRect((IntPtr)handle, out r))
            throw new InvalidOperationException("GetWindowRect failed; the window may be gone");
        return new Rect { Left = r.Left, Top = r.Top, Width = r.Right - r.Left, Height = r.Bottom - r.Top };
    }

    /// <summary>
    /// Capture one window through PrintWindow. Works while covered.
    /// Falls back to CopyFromScreen only when PrintWindow itself fails.
    /// </summary>
    public static string CaptureWindow(long handle, string path, out int width, out int height)
    {
        var rect = WindowRect(handle);
        if (rect.Width <= 0 || rect.Height <= 0)
            throw new InvalidOperationException($"window has an empty rect ({rect.Width}x{rect.Height})");
        width = rect.Width;
        height = rect.Height;

        using var bmp = new Bitmap(rect.Width, rect.Height, PixelFormat.Format32bppArgb);
        var printed = false;
        using (var g = Graphics.FromImage(bmp))
        {
            var hdc = g.GetHdc();
            try
            {
                printed = PrintWindow((IntPtr)handle, hdc, PW_RENDERFULLCONTENT);
            }
            finally
            {
                g.ReleaseHdc(hdc);
            }
        }

        if (!printed)
        {
            using (var g = Graphics.FromImage(bmp))
            {
                g.CopyFromScreen(rect.Left, rect.Top, 0, 0, new Size(rect.Width, rect.Height));
            }
        }

        bmp.Save(path, ImageFormat.Png);
        return printed ? "printwindow" : "copyfromscreen (PrintWindow failed)";
    }

    /// <summary>Capture an explicit screen rectangle (screen pixels).</summary>
    public static string CaptureRect(Rect rect, string path)
    {
        if (rect.Width <= 0 || rect.Height <= 0)
            throw new InvalidOperationException($"empty rect ({rect.Width}x{rect.Height})");
        using var bmp = new Bitmap(rect.Width, rect.Height, PixelFormat.Format32bppArgb);
        using (var g = Graphics.FromImage(bmp))
        {
            g.CopyFromScreen(rect.Left, rect.Top, 0, 0, new Size(rect.Width, rect.Height));
        }
        bmp.Save(path, ImageFormat.Png);
        return "copyfromscreen";
    }

    /// <summary>Capture the region a window occupies as seen on screen.</summary>
    public static string CaptureScreenRegion(Rect rect, string path) => CaptureRect(rect, path);
}
