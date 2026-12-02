using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Xml.Serialization;
using PopupQuiet;

internal static class VisualMatcherTests
{
    private static int checks;
    private const int Surface = 0xf4e9d9;
    private static readonly Rectangle Title = new Rectangle(12, 15, 100, 20);
    private static readonly Point Action = new Point(206, 24);

    private static void Assert(string name, bool condition)
    {
        if (!condition) throw new Exception("FAILED: " + name);
        checks++;
        Console.WriteLine("PASS " + name);
    }

    private static bool Rejects(Action action)
    {
        try { action(); }
        catch (ArgumentException) { return true; }
        return false;
    }

    private static void Set(PixelFrame f, int x, int y, int rgb)
    {
        int p = (y * f.Width + x) * 4;
        f.Bgra[p] = (byte)rgb;
        f.Bgra[p + 1] = (byte)(rgb >> 8);
        f.Bgra[p + 2] = (byte)(rgb >> 16);
        f.Bgra[p + 3] = 255;
    }

    private static void Fill(PixelFrame f, int x, int y, int width, int height, int rgb)
    {
        for (int yy = y; yy < y + height; yy++)
            for (int xx = x; xx < x + width; xx++)
                Set(f, xx, yy, rgb);
    }

    private static PixelFrame Frame(int width, int height)
    {
        PixelFrame f = new PixelFrame(width, height, new byte[width * height * 4]);
        Fill(f, 0, 0, width, height, 0xf4f6f8);
        // Rows, icons, toolbars and repeated strokes resemble a desktop file list.
        for (int y = 8; y < height - 7; y += 29)
        {
            for (int x = 10; x < width - 14; x += 37)
            {
                Fill(f, x, y, 9, 1, 0x9baebd);
                Fill(f, x, y + 1, 1, 6, 0x526577);
                Fill(f, x + 4, y + 3, 9, 1, 0x9baebd);
            }
        }
        return f;
    }

    private static readonly string[] Glyphs = {
        "10001110111010110101100011000110001",
        "11111100001000011110100001000011111",
        "11110100011000111110100011000111110",
        "11110100011000111110101001001010001",
        "01110100011001110101110011000101110",
        "00100011000010000100001000010001110"
    };

    private static void Text(PixelFrame f, int x, int y, bool changed)
    {
        int[] glyphs = { 0, 1, 0, 2, 1, 3, changed ? 5 : 4 };
        for (int i = 0; i < glyphs.Length; i++)
        {
            string pixels = Glyphs[glyphs[i]];
            for (int row = 0; row < 7; row++)
                for (int column = 0; column < 5; column++)
                    if (pixels[row * 5 + column] == '1')
                        Fill(f, x + i * 13 + column * 2, y + row * 2, 2, 2, 0x4d3027);
        }
    }

    private static void Panel(PixelFrame f, int x, int y, bool changedLabel, bool differentButton)
    {
        Fill(f, x, y, 225, 87, Surface);
        Text(f, x + 14, y + 18, changedLabel);
        int cx = x + Action.X, cy = y + Action.Y;
        for (int i = -6; i <= 6; i++)
        {
            if (differentButton)
            {
                Set(f, cx, cy + i, 0x45505a);
                Set(f, cx + i, cy, 0x45505a);
            }
            else
            {
                Set(f, cx + i, cy + i, 0x45505a);
                Set(f, cx + i, cy - i, 0x45505a);
            }
        }
    }

    private static Rectangle At(Rectangle r, int x, int y)
    {
        r.Offset(x, y);
        return r;
    }

    private static Point At(Point p, int x, int y)
    {
        p.Offset(x, y);
        return p;
    }

    private static Point Centre(Rectangle r)
    {
        return new Point(r.X + r.Width / 2, r.Y + r.Height / 2);
    }

    private static bool Found(PixelFrame f, VisualSignature s, Point expected)
    {
        Point a, c;
        return VisualMatcher.TryLocate(f, s, out a, out c) && c == expected;
    }

    private static bool Miss(PixelFrame f, VisualSignature s)
    {
        Point a, c;
        return !VisualMatcher.TryLocate(f, s, out a, out c) && a == Point.Empty && c == Point.Empty;
    }

    private static VisualSignature Reload(VisualSignature signature)
    {
        XmlSerializer serializer = new XmlSerializer(typeof(VisualSignature));
        using (MemoryStream memory = new MemoryStream())
        {
            serializer.Serialize(memory, signature);
            memory.Position = 0;
            return (VisualSignature)serializer.Deserialize(memory);
        }
    }

    private static void InvertButton(PixelFrame f, Point c)
    {
        for (int y = c.Y - 9; y <= c.Y + 9; y++)
            for (int x = c.X - 9; x <= c.X + 9; x++)
            {
                int p = (y * f.Width + x) * 4;
                for (int channel = 0; channel < 3; channel++)
                    f.Bgra[p + channel] = (byte)(255 - f.Bgra[p + channel]);
            }
    }

    private static void HoverChecks(VisualSignature signature, Rectangle title, Point close)
    {
        PixelFrame hover = Frame(760, 360);
        Panel(hover, 50, 70, false, false);
        Point centre = Centre(title);
        Assert("hover accepts unchanged button", VisualMatcher.ConfirmHover(hover, signature, centre, close));
        InvertButton(hover, close);
        Assert("hover accepts inverted palette with same X geometry",
            VisualMatcher.ConfirmHover(hover, signature, centre, close) &&
            !VisualMatcher.Confirm(hover, signature, centre, close));
        Assert("hover rejects wrong relative coordinates", !VisualMatcher.ConfirmHover(hover, signature, centre, At(close, 1, 0)));
        Assert("hover rejects stale translated pair", !VisualMatcher.ConfirmHover(hover, signature, At(centre, 5, 0), At(close, 5, 0)));
        Panel(hover, 50, 70, false, true);
        InvertButton(hover, close);
        Assert("hover rejects an equally sized plus replacing the X", !VisualMatcher.ConfirmHover(hover, signature, centre, close));
        Fill(hover, close.X - 9, close.Y - 9, 19, 19, 0x151719);
        Assert("hover rejects blank new surface", !VisualMatcher.ConfirmHover(hover, signature, centre, close));
        for (int y = -7; y <= 7; y++)
            for (int x = -7; x <= 7; x++)
                if (((x + 7) / 2 + (y + 7) / 2) % 2 == 0) Set(hover, close.X + x, close.Y + y, 0xe5e7e9);
        Assert("hover rejects unrelated edge-rich contents", !VisualMatcher.ConfirmHover(hover, signature, centre, close));
    }

    private static void Benchmark(VisualSignature sig, int width, int height)
    {
        PixelFrame f = Frame(width, height);
        Panel(f, width - 255, height - 140, false, false);
        Point expected = At(Action, width - 255, height - 140);
        Found(f, sig, expected);
        double[] durations = new double[8];
        for (int i = 0; i < durations.Length; i++)
        {
            Stopwatch sw = Stopwatch.StartNew();
            if (!Found(f, sig, expected)) throw new Exception("Benchmark target lost");
            sw.Stop();
            durations[i] = sw.Elapsed.TotalMilliseconds;
        }
        Array.Sort(durations);
        Console.WriteLine("Benchmark {0}x{1}, matcher only, median {2:F1} ms (max {3:F1} ms)",
            width, height, (durations[3] + durations[4]) / 2, durations[7]);
    }

    public static int Main()
    {
        PixelFrame sample = Frame(760, 360);
        Panel(sample, 50, 70, false, false);
        Rectangle a = At(Title, 50, 70);
        Point c = At(Action, 50, 70);
        VisualSignature sig = VisualMatcher.Learn(sample, a, c);
        Assert("learn and exact confirmation", VisualMatcher.IsValid(sig) &&
            VisualMatcher.Confirm(sample, sig, Centre(a), c));
        HoverChecks(sig, a, c);
        Assert("persist only sampled patches", sig.AnchorBgr.Length == a.Width * a.Height * 3 &&
            sig.ButtonBgr.Length == 19 * 19 * 3);
        Assert("XML round trip", Found(sample, Reload(sig), c));
        PixelFrame moved = Frame(830, 520);
        Panel(moved, 335, 300, false, false);
        Assert("translated and resized client", Found(moved, sig, At(Action, 335, 300)));
        Assert("stale coordinates", !VisualMatcher.Confirm(moved, sig, Centre(a), c));
        Assert("never dispatch to stale sampled coordinates",
            !VisualMatcher.Confirm(sample, sig, Centre(a), At(c, -1, 0)));
        Assert("no popup", Miss(Frame(760, 360), sig));

        PixelFrame changed = Frame(760, 360);
        Panel(changed, 50, 70, true, false);
        Assert("changed last letter, identical X", Miss(changed, sig));
        Panel(changed, 50, 70, false, true);
        Assert("matching title, X replaced by plus", Miss(changed, sig));
        Assert("post-down recheck allows the button's pressed appearance only",
            VisualMatcher.ConfirmAnchor(changed, sig, Centre(a)) && !VisualMatcher.Confirm(changed, sig, Centre(a), c));
        Panel(changed, 50, 70, false, false);
        Fill(changed, c.X - 7, c.Y - 7, 15, 15, Surface);
        Assert("matching title, X occluded", Miss(changed, sig));
        Panel(changed, 50, 70, false, false);
        Fill(changed, a.Left + 25, a.Top + 6, 15, 11, 0xbeddee);
        Assert("X visible, title occluded", Miss(changed, sig));
        Assert("post-down check rejects obscured mark", !VisualMatcher.ConfirmAnchor(changed, sig, Centre(a)));
        Assert("post-down check rejects forged or stale positions", !VisualMatcher.ConfirmAnchor(changed, sig,
            new Point(int.MinValue, int.MaxValue)) && !VisualMatcher.ConfirmAnchor(moved, sig, Centre(a)));
        Panel(changed, 50, 70, false, false);
        Panel(changed, 470, 204, false, false);
        Assert("two identical pairs refused", Miss(changed, sig));
        Assert("confirm refuses newly appeared duplicate",
            !VisualMatcher.Confirm(changed, sig, Centre(a), c));
        Assert("refuses ambiguous samples when learning",
            Rejects(delegate { VisualMatcher.Learn(changed, a, c); }));
        Panel(changed, 470, 204, true, false);
        Assert("one matched pair amongst similar dialog", Found(changed, sig, c));
        Assert("flat anchor rejected", Rejects(delegate {
            VisualMatcher.Learn(sample, new Rectangle(67, 123, 38, 13), c);
        }));
        Assert("flat button rejected", Rejects(delegate {
            VisualMatcher.Learn(sample, a, new Point(210, 131));
        }));
        Assert("overlapping samples rejected", Rejects(delegate {
            VisualMatcher.Learn(sample, a, Centre(a));
        }));
        Assert("selection outside client", Rejects(delegate {
            VisualMatcher.Learn(sample, new Rectangle(int.MaxValue, 0, 30, 18), c);
        }));
        Assert("bad frame dimensions", Rejects(delegate {
            new PixelFrame(int.MaxValue, int.MaxValue, new byte[4]);
        }));
        VisualSignature invalid = Reload(sig);
        invalid.ProbePixels[0] = int.MaxValue;
        Assert("malformed probe in saved rule", !VisualMatcher.IsValid(invalid) && Miss(sample, invalid));
        invalid = Reload(sig);
        invalid.CloseDx = int.MinValue;
        Assert("malformed offset in saved rule", !VisualMatcher.IsValid(invalid) && Miss(sample, invalid));
        invalid = Reload(sig);
        invalid.AnchorWidth = int.MaxValue;
        Assert("malformed dimensions in saved rule", !VisualMatcher.IsValid(invalid));
        invalid = Reload(sig);
        invalid.AnchorBgr = new byte[invalid.AnchorBgr.Length];
        Assert("blank patch in saved rule", !VisualMatcher.IsValid(invalid));
        Assert("null frames/rules", Miss(null, sig) && Miss(sample, null));
        Assert("window smaller than template", Miss(Frame(30, 16), sig));

        PixelFrame tinted = Frame(760, 360);
        Panel(tinted, 50, 70, false, false);
        for (int i = 0; i < tinted.Bgra.Length; i++)
            if ((i & 3) != 3) tinted.Bgra[i] = (byte)Math.Min(255, tinted.Bgra[i] + 9);
        Assert("modest tint change", Found(tinted, sig, c));
        PixelFrame edge = Frame(360, 240);
        Panel(edge, 25, 62, false, false);
        for (int i = 0; i < 9; i++)
        {
            Set(edge, i, i, 0x222222);
            Set(edge, 8 - i, i, 0x222222);
        }
        Point edgeClick = new Point(2, 2);
        VisualSignature edgeSig = VisualMatcher.Learn(edge, At(Title, 25, 62), edgeClick);
        Assert("clamped button patch left and top of client",
               Found(edge, edgeSig, edgeClick) && edgeSig.HotX == 2 && edgeSig.HotY == 2);
        Benchmark(sig, 1920, 1080);
        Benchmark(sig, 3840, 2160);
        Console.WriteLine("{0} isolated matcher checks passed.", checks);
        return 0;
    }
}
