using System;
using System.IO;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Collections.Generic;
using System.Text;

namespace Pcc;

/// <summary>
/// JSON for the observe-stdio protocol only. Requests are flat objects of
/// strings, numbers and booleans, and replies are flat objects of strings,
/// numbers and booleans. System.Web.Extensions' JavaScriptSerializer costs
/// ~450 ms on its first call (reflection/JIT), which is most of a CLI run;
/// this parser is ~5 ms and covers exactly the shapes the protocol uses.
/// </summary>
internal static class ObserveJson
{
    /// <summary>Parse a flat JSON object. Nested values are rejected.</summary>
    public static Dictionary<string, object> ParseObject(string text)
    {
        var map = new Dictionary<string, object>(StringComparer.Ordinal);
        var i = Skip(text, 0);
        if (i >= text.Length || text[i] != '{') throw new FormatException("expected a JSON object");
        i = Skip(text, i + 1);
        if (i < text.Length && text[i] == '}') return map;
        while (true)
        {
            i = Skip(text, i);
            if (i >= text.Length || text[i] != '"') throw new FormatException("expected an object key");
            var key = ReadString(text, ref i);
            i = Skip(text, i);
            if (i >= text.Length || text[i] != ':') throw new FormatException("expected ':'");
            i = Skip(text, i + 1);
            map[key] = ReadValue(text, ref i);
            i = Skip(text, i);
            if (i >= text.Length) throw new FormatException("unterminated JSON object");
            if (text[i] == ',') { i++; continue; }
            if (text[i] == '}') return map;
            throw new FormatException("expected ',' or '}'");
        }
    }

    private static int Skip(string s, int i)
    {
        while (i < s.Length && (s[i] == ' ' || s[i] == '\t' || s[i] == '\r' || s[i] == '\n')) i++;
        return i;
    }

    private static string ReadString(string s, ref int i)
    {
        var sb = new StringBuilder();
        i++; // opening quote
        while (i < s.Length)
        {
            var c = s[i++];
            if (c == '"') return sb.ToString();
            if (c != '\\') { sb.Append(c); continue; }
            if (i >= s.Length) break;
            var e = s[i++];
            switch (e)
            {
                case 'n': sb.Append('\n'); break;
                case 't': sb.Append('\t'); break;
                case 'r': sb.Append('\r'); break;
                case 'b': sb.Append('\b'); break;
                case 'f': sb.Append('\f'); break;
                case 'u':
                    if (i + 4 > s.Length) throw new FormatException("truncated \\u escape");
                    sb.Append((char)Convert.ToInt32(s.Substring(i, 4), 16));
                    i += 4;
                    break;
                default: sb.Append(e); break;
            }
        }
        throw new FormatException("unterminated JSON string");
    }

    private static object ReadValue(string s, ref int i)
    {
        if (i >= s.Length) throw new FormatException("missing JSON value");
        if (s[i] == '"') return ReadString(s, ref i);
        if (s[i] == 't' && Matches(s, i, "true")) { i += 4; return true; }
        if (s[i] == 'f' && Matches(s, i, "false")) { i += 5; return false; }
        if (s[i] == 'n' && Matches(s, i, "null")) { i += 4; return null; }
        var start = i;
        while (i < s.Length && (char.IsDigit(s[i]) || s[i] == '-' || s[i] == '+' || s[i] == '.' || s[i] == 'e' || s[i] == 'E')) i++;
        if (i == start) throw new FormatException("unexpected JSON value");
        return double.Parse(s.Substring(start, i - start), System.Globalization.CultureInfo.InvariantCulture);
    }

    private static bool Matches(string s, int i, string word) =>
        string.CompareOrdinal(s, i, word, 0, word.Length) == 0;

    /// <summary>Quote and escape a string as a JSON string literal.</summary>
    public static string Quote(string value)
    {
        var sb = new StringBuilder(value.Length + 2);
        sb.Append('"');
        foreach (var c in value)
        {
            switch (c)
            {
                case '"': sb.Append("\\\""); break;
                case '\\': sb.Append("\\\\"); break;
                case '\n': sb.Append("\\n"); break;
                case '\r': sb.Append("\\r"); break;
                case '\t': sb.Append("\\t"); break;
                case '\b': sb.Append("\\b"); break;
                case '\f': sb.Append("\\f"); break;
                default:
                    if (c < 0x20) sb.Append("\\u").Append(((int)c).ToString("x4"));
                    else sb.Append(c);
                    break;
            }
        }
        sb.Append('"');
        return sb.ToString();
    }
}

/// <summary>
/// Screenshot and fingerprint service for OpenSky. This mode does not send
/// input, constrain the pointer, or expose the normal pcc command set.
/// Coordinates are physical desktop pixels.
/// </summary>
internal static class PccObserve
{
    private static Rectangle CheckArea(Dictionary<string, object> request)
    {
        var r = new Rectangle(
            Convert.ToInt32(request["x"]), Convert.ToInt32(request["y"]),
            Convert.ToInt32(request["w"]), Convert.ToInt32(request["h"]));
        var width = Native.GetSystemMetrics(0);
        var height = Native.GetSystemMetrics(1);
        if (width <= 0 || height <= 0) throw new InvalidOperationException("No primary display");
        if (r.Width <= 0 || r.Height <= 0 || r.Right > width || r.Bottom > height)
            throw new ArgumentException("Region outside the desktop");
        return r;
    }

    private static Bitmap Capture(Rectangle r)
    {
        var bitmap = new Bitmap(r.Width, r.Height, PixelFormat.Format32bppArgb);
        try
        {
            using (var graphics = Graphics.FromImage(bitmap))
            {
                graphics.CopyFromScreen(r.Left, r.Top, 0, 0, r.Size, CopyPixelOperation.SourceCopy);
            }
            return bitmap;
        }
        catch
        {
            bitmap.Dispose();
            throw;
        }
    }

    private static string Png(Bitmap bitmap)
    {
        using var stream = new MemoryStream();
        bitmap.Save(stream, ImageFormat.Png);
        return Convert.ToBase64String(stream.ToArray());
    }

    // Model input stays the same bounded JPEG format as the original app.
    private static string Preview(Bitmap bitmap)
    {
        var scale = Math.Min(1.0, 1440.0 / Math.Max(bitmap.Width, bitmap.Height));
        var width = Math.Max(1, (int)Math.Round(bitmap.Width * scale));
        var height = Math.Max(1, (int)Math.Round(bitmap.Height * scale));
        using var small = new Bitmap(width, height, PixelFormat.Format24bppRgb);
        using (var graphics = Graphics.FromImage(small))
        {
            graphics.InterpolationMode = InterpolationMode.HighQualityBilinear;
            graphics.DrawImage(bitmap, 0, 0, width, height);
        }
        using var stream = new MemoryStream();
        var encoder = Array.Find(ImageCodecInfo.GetImageEncoders(),
            item => item.FormatID == ImageFormat.Jpeg.Guid);
        using var settings = new EncoderParameters(1);
        settings.Param[0] = new EncoderParameter(System.Drawing.Imaging.Encoder.Quality, 78L);
        small.Save(stream, encoder, settings);
        return Convert.ToBase64String(stream.ToArray());
    }

    // Compare the captured pixels, not encoded PNG bytes or cursor overlays.
    private static string Digest(Bitmap bitmap)
    {
        var rect = new Rectangle(0, 0, bitmap.Width, bitmap.Height);
        var data = bitmap.LockBits(rect, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
        try
        {
            using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
            hash.AppendData(BitConverter.GetBytes(bitmap.Width));
            hash.AppendData(BitConverter.GetBytes(bitmap.Height));
            var row = new byte[data.Stride];
            for (var y = 0; y < bitmap.Height; y++)
            {
                Marshal.Copy(IntPtr.Add(data.Scan0, y * data.Stride), row, 0, row.Length);
                hash.AppendData(row);
            }
            return BitConverter.ToString(hash.GetHashAndReset()).Replace("-", "").ToLowerInvariant();
        }
        finally
        {
            bitmap.UnlockBits(data);
        }
    }

    internal static int Run(TextReader input, TextWriter output)
    {
        // DPI awareness is set once in Main, before any command runs, so
        // bounds() and capture() here report the physical desktop (the same
        // space OpenSky's native driver uses on this machine).
        try
        {
            string line;
            while ((line = input.ReadLine()) != null)
            {
                if (line.Length > 16384) throw new InvalidOperationException("Request too large");
                var request = ObserveJson.ParseObject(line);
                var operation = request.TryGetValue("op", out var op) ? op as string : null;
                if (operation == "bounds")
                {
                    int width = Native.GetSystemMetrics(0), height = Native.GetSystemMetrics(1);
                    output.WriteLine($"{{\"x\":0,\"y\":0,\"width\":{width},\"height\":{height}}}");
                }
                else if (operation == "cursor")
                {
                    if (!Native.GetCursorPos(out var point)) throw new InvalidOperationException("Cannot read cursor");
                    output.WriteLine($"{{\"x\":{point.X},\"y\":{point.Y}}}");
                }
                else if (operation == "foreground")
                {
                    var handle = Native.GetForegroundWindow();
                    Native.GetWindowThreadProcessId(handle, out var pid);
                    output.WriteLine($"{{\"handle\":{handle.ToInt64()},\"pid\":{(long)pid}}}");
                }
                else if (operation == "observe")
                {
                    var area = CheckArea(request);
                    using var bitmap = Capture(area);
                    var preview = request.TryGetValue("preview", out var p) && p is bool b && b;
                    var data = preview ? Preview(bitmap) : Png(bitmap);
                    output.WriteLine($"{{\"width\":{area.Width},\"height\":{area.Height},\"data\":{ObserveJson.Quote(data)}}}");
                }
                else if (operation == "fingerprint")
                {
                    var area = CheckArea(request);
                    using var bitmap = Capture(area);
                    output.WriteLine($"{{\"digest\":{ObserveJson.Quote(Digest(bitmap))}}}");
                }
                else
                {
                    throw new ArgumentException("Unsupported observation");
                }
                output.Flush();
            }
        }
        catch (Exception error)
        {
            output.WriteLine($"{{\"error\":{ObserveJson.Quote(error.Message)}}}");
            output.Flush();
            return 3;
        }
        return 0;
    }
}
