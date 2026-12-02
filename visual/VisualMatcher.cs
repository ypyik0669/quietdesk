using System;
using System.Drawing;

namespace PopupQuiet
{
    // Pixels are in physical client coordinates, top down, with no row padding.
    public sealed class PixelFrame
    {
        public readonly int Width;
        public readonly int Height;
        public readonly byte[] Bgra;

        public PixelFrame(int width, int height, byte[] bgra)
        {
            if (width <= 0 || height <= 0 || width > 32768 || height > 32768 ||
                bgra == null || (long)width * height * 4 != bgra.Length)
                throw new ArgumentException("窗口图像的尺寸或像素数据无效。");

            Width = width;
            Height = height;
            Bgra = bgra;
        }
    }

    // Persist only the cropped areas. The close offset is relative to the anchor's top-left.
    public sealed class VisualSignature
    {
        public int Version { get; set; }
        public int AnchorWidth { get; set; }
        public int AnchorHeight { get; set; }
        public byte[] AnchorBgr { get; set; }
        public int ButtonWidth { get; set; }
        public int ButtonHeight { get; set; }
        public byte[] ButtonBgr { get; set; }
        public int CloseDx { get; set; }
        public int CloseDy { get; set; }
        public int HotX { get; set; }
        public int HotY { get; set; }
        public int[] ProbePixels { get; set; }
    }

    public static class VisualMatcher
    {
        private const int ButtonSize = 19;
        private const int ProbeCount = 7;
        private const int GateTolerance = 26;
        private const int MaxCandidates = 12000;
        private const int MaxAnchors = 48;
        private const int ComparisonBudget = 12000000;

        public static VisualSignature Learn(PixelFrame frame, Rectangle anchor, Point close)
        {
            if (frame == null)
                throw new ArgumentNullException("frame");
            if (!ValidAnchorSize(anchor.Width, anchor.Height))
                throw new ArgumentException("请框住一小段清楚的标题或图案，范围须在 12×8 到 512×192 像素之间，面积不超过 49152 像素。");
            if (anchor.X < 0 || anchor.Y < 0 || (long)anchor.X + anchor.Width > frame.Width ||
                (long)anchor.Y + anchor.Height > frame.Height || close.X < 0 || close.Y < 0 ||
                close.X >= frame.Width || close.Y >= frame.Height)
                throw new ArgumentException("标题和关闭按钮都必须完整出现在当前窗口里。");

            int bw = Math.Min(ButtonSize, frame.Width);
            int bh = Math.Min(ButtonSize, frame.Height);
            int bx = Math.Min(frame.Width - bw, Math.Max(0, close.X - ButtonSize / 2));
            int by = Math.Min(frame.Height - bh, Math.Max(0, close.Y - ButtonSize / 2));
            Rectangle button = new Rectangle(bx, by, bw, bh);
            if (anchor.IntersectsWith(button))
                throw new ArgumentException("请把标题和关闭按钮分别标记在两个位置。标题选框应避开关闭按钮。");

            byte[] anchorBgr = Crop(frame, anchor);
            byte[] buttonBgr = Crop(frame, button);
            if (!HasDetail(anchorBgr, anchor.Width, anchor.Height))
                throw new ArgumentException("这块标记缺少清楚的特征。请框一段固定的推广标题或图标，避开纯色背景、边框和倒计时。");
            if (!HasDetail(buttonBgr, bw, bh))
                throw new ArgumentException("这个位置看不清关闭标记。请点在叉号或“关闭”文字的笔画附近。");

            VisualSignature rule = new VisualSignature();
            rule.Version = 1;
            rule.AnchorWidth = anchor.Width;
            rule.AnchorHeight = anchor.Height;
            rule.AnchorBgr = anchorBgr;
            rule.ButtonWidth = bw;
            rule.ButtonHeight = bh;
            rule.ButtonBgr = buttonBgr;
            rule.CloseDx = close.X - anchor.X;
            rule.CloseDy = close.Y - anchor.Y;
            rule.HotX = close.X - bx;
            rule.HotY = close.Y - by;
            rule.ProbePixels = ChooseProbes(frame, anchorBgr, anchor.Width, anchor.Height);

            Point foundAnchor, foundClose;
            if (!TryLocate(frame, rule, out foundAnchor, out foundClose) || foundClose != close)
                throw new ArgumentException("这组标记在当前窗口里无法唯一定位。请重新框选更有辨识度的推广文字，并点在关闭按钮中央。");
            return rule;
        }

        public static bool IsValid(VisualSignature signature)
        {
            if (signature == null || signature.Version != 1 ||
                !ValidAnchorSize(signature.AnchorWidth, signature.AnchorHeight) ||
                signature.ButtonWidth < 8 || signature.ButtonWidth > ButtonSize ||
                signature.ButtonHeight < 8 || signature.ButtonHeight > ButtonSize ||
                signature.AnchorBgr == null || signature.ButtonBgr == null ||
                signature.AnchorBgr.Length != signature.AnchorWidth * signature.AnchorHeight * 3 ||
                signature.ButtonBgr.Length != signature.ButtonWidth * signature.ButtonHeight * 3 ||
                signature.HotX < 0 || signature.HotX >= signature.ButtonWidth ||
                signature.HotY < 0 || signature.HotY >= signature.ButtonHeight ||
                signature.CloseDx < -32768 || signature.CloseDx > 32768 ||
                signature.CloseDy < -32768 || signature.CloseDy > 32768 ||
                signature.ProbePixels == null || signature.ProbePixels.Length != ProbeCount)
                return false;

            Rectangle anchor = new Rectangle(0, 0, signature.AnchorWidth, signature.AnchorHeight);
            Rectangle button = new Rectangle(signature.CloseDx - signature.HotX,
                signature.CloseDy - signature.HotY, signature.ButtonWidth, signature.ButtonHeight);
            if (anchor.IntersectsWith(button))
                return false;

            for (int i = 0; i < signature.ProbePixels.Length; i++)
            {
                int p = signature.ProbePixels[i];
                if (p < 0 || p >= signature.AnchorWidth * signature.AnchorHeight)
                    return false;
                for (int j = 0; j < i; j++)
                    if (signature.ProbePixels[j] == p)
                        return false;
            }
            return HasDetail(signature.AnchorBgr, signature.AnchorWidth, signature.AnchorHeight) &&
                   HasDetail(signature.ButtonBgr, signature.ButtonWidth, signature.ButtonHeight);
        }

        public static bool TryLocate(PixelFrame frame, VisualSignature signature,
            out Point anchorCenter, out Point close)
        {
            anchorCenter = Point.Empty;
            close = Point.Empty;
            if (frame == null || !IsValid(signature))
                return false;

            int aw = signature.AnchorWidth, ah = signature.AnchorHeight;
            int bw = signature.ButtonWidth, bh = signature.ButtonHeight;
            int buttonDx = signature.CloseDx - signature.HotX;
            int buttonDy = signature.CloseDy - signature.HotY;
            int x0 = Math.Max(0, -buttonDx), y0 = Math.Max(0, -buttonDy);
            int x1 = Math.Min(frame.Width - aw, frame.Width - bw - buttonDx);
            int y1 = Math.Min(frame.Height - ah, frame.Height - bh - buttonDy);
            if (x0 > x1 || y0 > y1)
                return false;

            int stride = frame.Width * 4;
            Gate[] gates = new Gate[ProbeCount];
            for (int i = 0; i < gates.Length; i++)
            {
                int p = signature.ProbePixels[i];
                int offset = (p / aw) * stride + (p % aw) * 4;
                gates[i] = new Gate(offset, signature.AnchorBgr, p * 3);
            }
            Gate first = gates[0];
            byte[] pixels = frame.Bgra;
            int candidateCount = 0, anchorCount = 0, bestScore = int.MaxValue;
            int comparisonBudget = ComparisonBudget;
            Point firstPair = Point.Empty, best = Point.Empty;
            for (int y = y0; y <= y1; y++)
            {
                int row = y * stride;
                int end = row + x1 * 4 + first.Offset;
                for (int p = row + x0 * 4 + first.Offset; p <= end; p += 4)
                {
                    // The rarest informative colour is checked directly in the inner loop.
                    if ((uint)(pixels[p] - first.BlueMin) > GateTolerance * 2 ||
                        (uint)(pixels[p + 1] - first.GreenMin) > GateTolerance * 2 ||
                        (uint)(pixels[p + 2] - first.RedMin) > GateTolerance * 2)
                        continue;
                    int origin = p - first.Offset;
                    int gate = 1;
                    for (; gate < gates.Length; gate++)
                        if (!gates[gate].Matches(pixels, origin))
                            break;
                    if (gate != gates.Length)
                        continue;
                    // Repetitive textures can otherwise trigger an unbounded amount of comparison work.
                    comparisonBudget -= aw * ah;
                    if (++candidateCount > MaxCandidates || comparisonBudget < 0)
                        return false;
                    int aScore;
                    if (!MatchPatch(pixels, stride, origin, signature.AnchorBgr, aw, ah, out aScore))
                        continue;
                    if (++anchorCount > MaxAnchors)
                        return false;
                    int bScore;
                    int buttonOrigin = origin + buttonDy * stride + buttonDx * 4;
                    if (!MatchPatch(pixels, stride, buttonOrigin, signature.ButtonBgr, bw, bh, out bScore))
                        continue;

                    Point candidate = new Point((origin - row) / 4, y);
                    if (bestScore != int.MaxValue &&
                        (Math.Abs(candidate.X - firstPair.X) > 1 || Math.Abs(candidate.Y - firstPair.Y) > 1))
                        return false;
                    if (bestScore == int.MaxValue)
                        firstPair = candidate;
                    int score = aScore + bScore;
                    if (score < bestScore)
                    {
                        best = candidate;
                        bestScore = score;
                    }
                }
            }
            if (bestScore == int.MaxValue)
                return false;
            anchorCenter = new Point(best.X + aw / 2, best.Y + ah / 2);
            close = new Point(best.X + signature.CloseDx, best.Y + signature.CloseDy);
            return true;
        }

        public static bool Confirm(PixelFrame frame, VisualSignature signature,
            Point anchorCenter, Point close)
        {
            Point currentAnchor, currentClose;
            return TryLocate(frame, signature, out currentAnchor, out currentClose) &&
                   currentAnchor == anchorCenter && currentClose == close;
        }

        // Used only after button-down: a pressed button can legitimately change its
        // appearance. A new dispatch always requires both crops and global uniqueness.
        public static bool ConfirmAnchor(PixelFrame frame, VisualSignature signature, Point anchorCenter)
        {
            if (frame == null || !IsValid(signature))
                return false;
            int width = signature.AnchorWidth, height = signature.AnchorHeight;
            long x = (long)anchorCenter.X - width / 2, y = (long)anchorCenter.Y - height / 2;
            if (x < 0 || y < 0 || x + width > frame.Width || y + height > frame.Height)
                return false;
            int origin = (int)((y * frame.Width + x) * 4);
            int score;
            return MatchPatch(frame.Bgra, frame.Width * 4, origin, signature.AnchorBgr, width, height, out score);
        }

        // A pointer hover can recolour an otherwise identical close glyph. This is a
        // local recheck only after a complete, unique match immediately before moving.
        public static bool ConfirmHover(PixelFrame frame, VisualSignature signature, Point anchorCenter, Point close)
        {
            if (signature == null ||
                (long)anchorCenter.X - signature.AnchorWidth / 2 + signature.CloseDx != close.X ||
                (long)anchorCenter.Y - signature.AnchorHeight / 2 + signature.CloseDy != close.Y ||
                !ConfirmAnchor(frame, signature, anchorCenter))
                return false;
            long x = (long)close.X - signature.HotX, y = (long)close.Y - signature.HotY;
            int width = signature.ButtonWidth, height = signature.ButtonHeight, stride = frame.Width * 4;
            if (x < 0 || y < 0 || x + width > frame.Width || y + height > frame.Height)
                return false;
            int origin = (int)((y * frame.Width + x) * 4), score;
            if (MatchPatch(frame.Bgra, stride, origin, signature.ButtonBgr, width, height, out score))
                return true;

            // Compare contours near the selected glyph, where an outer button border
            // cannot substitute for the symbol. Edge polarity can flip on hover.
            Rectangle glyph = Rectangle.FromLTRB(Math.Max(0, signature.HotX - 7), Math.Max(0, signature.HotY - 7),
                Math.Min(width, signature.HotX + 8), Math.Min(height, signature.HotY + 8));
            return SameHoverEdges(frame.Bgra, stride, origin, signature.ButtonBgr, width, glyph, 1, 0) &&
                   SameHoverEdges(frame.Bgra, stride, origin, signature.ButtonBgr, width, glyph, 0, 1);
        }

        private static bool SameHoverEdges(byte[] screen, int stride, int origin, byte[] patch,
            int width, Rectangle glyph, int dx, int dy)
        {
            int pairs = (glyph.Width - dx) * (glyph.Height - dy);
            if (pairs < 8) return false;
            byte[] reference = new byte[pairs], current = new byte[pairs];
            int learnedPeak = 0, observedPeak = 0, index = 0;
            int screenStep = dy * stride + dx * 4, patchStep = (dy * width + dx) * 3;
            for (int y = glyph.Top; y < glyph.Bottom - dy; y++)
                for (int x = glyph.Left; x < glyph.Right - dx; x++, index++)
                {
                    int p = origin + y * stride + x * 4, q = (y * width + x) * 3;
                    int learned = Difference(patch, q, patch, q + patchStep);
                    int observed = Difference(screen, p, screen, p + screenStep);
                    reference[index] = (byte)learned;
                    current[index] = (byte)observed;
                    learnedPeak = Math.Max(learnedPeak, learned);
                    observedPeak = Math.Max(observedPeak, observed);
                }
            if (learnedPeak < 35 || observedPeak < 28) return false;
            int learnedStrong = Math.Max(24, learnedPeak / 3), observedStrong = Math.Max(21, observedPeak / 3);
            int learnedSoft = Math.Max(14, learnedStrong * 2 / 3), observedSoft = Math.Max(13, observedStrong * 2 / 3);
            int learnedCount = 0, observedCount = 0, retained = 0, explained = 0;
            for (int i = 0; i < pairs; i++)
            {
                if (reference[i] >= learnedStrong)
                {
                    learnedCount++;
                    if (current[i] >= observedSoft) retained++;
                }
                if (current[i] >= observedStrong)
                {
                    observedCount++;
                    if (reference[i] >= learnedSoft) explained++;
                }
            }
            // Two-sided agreement also rejects new strokes, rather than merely
            // checking that a fragment of the taught shape remains.
            return learnedCount >= 6 && observedCount >= 6 &&
                   retained * 100 >= learnedCount * 91 && explained * 100 >= observedCount * 91;
        }

        private static bool ValidAnchorSize(int width, int height)
        {
            return width >= 12 && width <= 512 && height >= 8 && height <= 192 &&
                   width * height <= 49152;
        }

        private static byte[] Crop(PixelFrame frame, Rectangle area)
        {
            byte[] patch = new byte[area.Width * area.Height * 3];
            int destination = 0;
            for (int y = area.Top; y < area.Bottom; y++)
            {
                int p = (y * frame.Width + area.Left) * 4;
                for (int x = 0; x < area.Width; x++, p += 4)
                {
                    patch[destination++] = frame.Bgra[p];
                    patch[destination++] = frame.Bgra[p + 1];
                    patch[destination++] = frame.Bgra[p + 2];
                }
            }
            return patch;
        }

        private static bool HasDetail(byte[] bgr, int width, int height)
        {
            int horizontal = 0, vertical = 0;
            for (int y = 1; y < height; y++)
            {
                for (int x = 1; x < width; x++)
                {
                    int p = (y * width + x) * 3;
                    if (Difference(bgr, p, bgr, p - 3) > 24)
                        horizontal++;
                    if (Difference(bgr, p, bgr, p - width * 3) > 24)
                        vertical++;
                    if (horizontal >= 7 && vertical >= 7)
                        return true;
                }
            }
            return false;
        }

        private static int Difference(byte[] a, int p, byte[] b, int q)
        {
            return Math.Max(Math.Abs(a[p] - b[q]), Math.Max(
                Math.Abs(a[p + 1] - b[q + 1]), Math.Abs(a[p + 2] - b[q + 2])));
        }

        private static int ColourBin(byte[] pixels, int i)
        {
            return ((pixels[i] >> 4) << 8) | (pixels[i + 1] & 240) | (pixels[i + 2] >> 4);
        }

        private static int[] ChooseProbes(PixelFrame frame, byte[] patch, int width, int height)
        {
            int[] global = new int[4096], local = new int[4096];
            int step = Math.Max(1, (int)Math.Sqrt((double)frame.Width * frame.Height / 110000));
            int sampled = 0, count = width * height;
            for (int y = 0; y < frame.Height; y += step)
                for (int x = 0; x < frame.Width; x += step)
                {
                    global[ColourBin(frame.Bgra, (y * frame.Width + x) * 4)]++;
                    sampled++;
                }
            for (int p = 0; p < patch.Length; p += 3)
                local[ColourBin(patch, p)]++;
            int[] rarity = new int[4096];
            for (int c = 0; c < rarity.Length; c++)
            {
                if (local[c] == 0)
                    continue;
                rarity[c] = (int)(7 * Math.Log((sampled + 1.0) / (global[c] + 1.0)) +
                    2 * Math.Log((count + 1.0) / (local[c] + 1.0)));
                // A single antialiased outlier is rarely a stable first probe.
                if (local[c] < 3)
                    rarity[c] -= 34;
            }
            int[] baseScore = new int[count];
            for (int i = 0; i < count; i++)
            {
                int x = i % width, y = i / width, p = i * 3;
                int left = Math.Max(0, x - 2), right = Math.Min(width - 1, x + 2);
                int up = Math.Max(0, y - 2), down = Math.Min(height - 1, y + 2);
                int contrast = Math.Max(Difference(patch, p, patch, (y * width + left) * 3),
                    Difference(patch, p, patch, (y * width + right) * 3));
                contrast = Math.Max(contrast, Difference(patch, p, patch, (up * width + x) * 3));
                contrast = Math.Max(contrast, Difference(patch, p, patch, (down * width + x) * 3));
                baseScore[i] = rarity[ColourBin(patch, p)] + Math.Min(contrast, 120) / 4;
            }
            int[] probes = new int[ProbeCount];
            for (int k = 0; k < probes.Length; k++)
            {
                int best = -1, highest = int.MinValue;
                for (int i = 0; i < count; i++)
                {
                    int nearest = int.MaxValue, colourNovelty = 150;
                    for (int j = 0; j < k; j++)
                    {
                        int chosen = probes[j];
                        int dx = (i % width) - (chosen % width);
                        int dy = (i / width) - (chosen / width);
                        nearest = Math.Min(nearest, dx * dx + dy * dy);
                        colourNovelty = Math.Min(colourNovelty, Difference(patch, i * 3, patch, chosen * 3));
                    }
                    if (nearest == 0)
                        continue;
                    int score = baseScore[i] + Math.Min(nearest, 144) / 4 + colourNovelty / 3;
                    if (score > highest)
                    {
                        highest = score;
                        best = i;
                    }
                }
                probes[k] = best;
            }
            return probes;
        }

        private struct Gate
        {
            public readonly int Offset, BlueMin, GreenMin, RedMin;

            public Gate(int offset, byte[] patch, int p)
            {
                Offset = offset;
                BlueMin = patch[p] - GateTolerance;
                GreenMin = patch[p + 1] - GateTolerance;
                RedMin = patch[p + 2] - GateTolerance;
            }

            public bool Matches(byte[] pixels, int origin)
            {
                int p = origin + Offset;
                return (uint)(pixels[p] - BlueMin) <= GateTolerance * 2 &&
                       (uint)(pixels[p + 1] - GreenMin) <= GateTolerance * 2 &&
                       (uint)(pixels[p + 2] - RedMin) <= GateTolerance * 2;
            }
        }

        // Check local changes as well as average error. A changed character in a long
        // white strip must not disappear into an otherwise low average difference.
        private static bool MatchPatch(byte[] screen, int stride, int origin, byte[] patch,
            int width, int height, out int score)
        {
            score = 0;
            int largeDifferences = 0;
            int allowance = Math.Max(2, width * height / 110);
            for (int y0 = 0; y0 < height; y0 += 8)
            {
                int y1 = Math.Min(y0 + 8, height);
                for (int x0 = 0; x0 < width; x0 += 8)
                {
                    int x1 = Math.Min(x0 + 8, width), tileBad = 0;
                    int tileAllowance = Math.Max(1, ((x1 - x0) * (y1 - y0)) / 16);
                    for (int y = y0; y < y1; y++)
                    {
                        int p = origin + y * stride + x0 * 4;
                        int q = (y * width + x0) * 3;
                        for (int x = x0; x < x1; x++, p += 4, q += 3)
                        {
                            int difference = Difference(screen, p, patch, q);
                            score += difference;
                            if (difference > 42)
                            {
                                if (++tileBad > tileAllowance || ++largeDifferences > allowance)
                                    return false;
                            }
                        }
                    }
                }
            }
            return score <= width * height * 15;
        }
    }
}
