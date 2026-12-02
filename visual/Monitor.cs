using System;
using System.Collections.Generic;
using System.Drawing;
using System.Linq;

namespace PopupQuiet
{
    internal sealed class ScanResult
    {
        public string RuleId;
        public string Message;
        public bool Issued;
        public bool Observed;
    }

    internal sealed class PopupMonitor
    {
        private sealed class Episode
        {
            public IntPtr Window;
            public Point Anchor;
            public Point Close;
            public int MissingFrames;
            public bool Attempted;
            public bool StillVisibleReported;
            public string LastProblem;
            public DateTime CheckAfter;
            public DateTime RetryAfter;
        }

        // Only the single scanning worker accesses this dictionary.
        private readonly Dictionary<string, Episode> episodes = new Dictionary<string, Episode>();
        private int generation = -1;

        public ScanResult Scan(PopupRule[] rules, int settingsVersion, Func<bool> permitted)
        {
            bool matched, frameChecked;
            return Scan(rules, settingsVersion, permitted, IntPtr.Zero, false, false, out matched, out frameChecked);
        }

        public ScanResult Scan(PopupRule[] rules, int settingsVersion, Func<bool> permitted,
            IntPtr expectedWindow, bool dryRun, bool probe, out bool matched, out bool frameChecked)
        {
            matched = false;
            frameChecked = false;
            if (!probe && settingsVersion != generation) { episodes.Clear(); generation = settingsVersion; }
            if (rules.Length == 0 || !permitted()) return null;
            TargetWindow target = TargetWindow.Foreground();
            if (target == null || (expectedWindow != IntPtr.Zero && target.Handle != expectedWindow)) return null;
            List<PopupRule> relevant = new List<PopupRule>();
            foreach (PopupRule rule in rules)
                if (rule.Enabled && String.Equals(rule.ExePath, target.ExePath, StringComparison.OrdinalIgnoreCase) &&
                    String.Equals(rule.WindowClass, target.WindowClass, StringComparison.Ordinal))
                    relevant.Add(rule);
            if (relevant.Count == 0 || !permitted()) return null;
            PixelFrame pixels;
            using (Bitmap capture = target.Capture())
            {
                if (capture == null) return null;
                pixels = TargetWindow.Pixels(capture);
            }
            // A host recovering from a lost reply needs evidence the card has disappeared.
            // Reading its presence must not consume or re-arm an observation or click.
            if (probe)
            {
                foreach (PopupRule rule in relevant)
                {
                    Point anchor, close;
                    if (!permitted()) return null;
                    if (VisualMatcher.TryLocate(pixels, rule.Signature, out anchor, out close))
                    {
                        matched = true;
                        break;
                    }
                }
                frameChecked = permitted() && target.StillForeground();
                matched = matched && frameChecked;
                return null;
            }
            var claimedButtons = new List<Rectangle>();
            ScanResult notice = null;
            // Check previously acted-on rules first. Two learned titles can refer to the
            // same ×, including slightly different points inside its saved button crop.
            foreach (PopupRule rule in relevant.OrderByDescending(r => WasAttempted(r, target.Handle)))
            {
                if (!permitted()) { matched = false; return null; }
                Episode episode;
                if (!episodes.TryGetValue(rule.Id, out episode) || episode.Window != target.Handle)
                {
                    episode = new Episode();
                    episode.Window = target.Handle;
                    episodes[rule.Id] = episode;
                }
                Point anchor, close;
                if (!VisualMatcher.TryLocate(pixels, rule.Signature, out anchor, out close))
                {
                    episode.LastProblem = null;
                    if (episode.Attempted && target.StillForeground() &&
                        target.OwnsPoint(ToScreen(target, episode.Anchor)) && target.OwnsPoint(ToScreen(target, episode.Close)))
                    {
                        if (++episode.MissingFrames >= 2) episode.Attempted = false;
                    }
                    continue;
                }
                if (!permitted() || !target.StillForeground()) { matched = false; return null; }
                matched = true;
                episode.MissingFrames = 0;
                if (episode.Attempted)
                {
                    episode.Anchor = anchor;
                    episode.Close = close;
                    claimedButtons.Add(new Rectangle(close.X - rule.Signature.HotX, close.Y - rule.Signature.HotY,
                        rule.Signature.ButtonWidth, rule.Signature.ButtonHeight));
                    if (!dryRun && !episode.StillVisibleReported && DateTime.UtcNow >= episode.CheckAfter)
                    {
                        episode.StillVisibleReported = true;
                        notice = new ScanResult { RuleId = rule.Id, Message = rule.UsePointerClick ?
                            "已尝试点击，提示仍然可见。可重新学习卡片里的其他关闭按钮。" :
                            "提示仍然可见。可以在这条截图规则的详情中开启「兼容鼠标点击」。" };
                    }
                    continue;
                }
                if (claimedButtons.Any(button => button.Contains(close)) ||
                    DateTime.UtcNow < episode.RetryAfter || target.IsUnsafeClose(close)) continue;
                if (dryRun)
                {
                    if (!target.OwnsPoint(ToScreen(target, anchor)) || !target.OwnsPoint(ToScreen(target, close)) ||
                        !permitted()) continue;
                    episode.Attempted = true;
                    episode.Anchor = anchor;
                    episode.Close = close;
                    frameChecked = true;
                    return new ScanResult { RuleId = rule.Id, Observed = true, Message = "试运行命中截图规则，已保留提示。" };
                }
                string method;
                Func<bool> confirmPair = delegate
                {
                    if (!permitted()) return false;
                    using (Bitmap fresh = target.Capture())
                    {
                        return fresh != null && VisualMatcher.Confirm(TargetWindow.Pixels(fresh), rule.Signature, anchor, close) &&
                            permitted();
                    }
                };
                Func<bool> confirmAfterPointerMoveOrPress = delegate
                {
                    if (!permitted()) return false;
                    using (Bitmap fresh = target.Capture())
                    {
                        if (fresh == null) return false;
                        PixelFrame latest = TargetWindow.Pixels(fresh);
                        bool stillMatches = rule.UsePointerClick ?
                            VisualMatcher.ConfirmHover(latest, rule.Signature, anchor, close) :
                            VisualMatcher.ConfirmAnchor(latest, rule.Signature, anchor);
                        return stillMatches && permitted();
                    }
                };
                bool acted = rule.UsePointerClick ?
                    target.TryPointerDismiss(anchor, close, confirmPair, confirmAfterPointerMoveOrPress, out method) :
                    target.TryDismiss(anchor, close, confirmPair, confirmAfterPointerMoveOrPress, out method);
                if (!acted)
                {
                    episode.RetryAfter = DateTime.UtcNow.AddSeconds(2);
                    if (method != "窗口或鼠标状态已变化" && !String.IsNullOrEmpty(method) && method != episode.LastProblem)
                    {
                        episode.LastProblem = method;
                        notice = new ScanResult { RuleId = rule.Id, Message = method + "。" };
                    }
                    continue;
                }
                episode.Attempted = true;
                episode.StillVisibleReported = false;
                episode.LastProblem = null;
                episode.CheckAfter = DateTime.UtcNow.AddSeconds(4);
                episode.Anchor = anchor;
                episode.Close = close;
                frameChecked = true;
                return new ScanResult { RuleId = rule.Id, Message = method, Issued = true };
            }
            frameChecked = permitted() && target.StillForeground();
            if (!frameChecked) { matched = false; return null; }
            return notice;
        }

        private bool WasAttempted(PopupRule rule, IntPtr window)
        {
            Episode episode;
            return episodes.TryGetValue(rule.Id, out episode) && episode.Window == window && episode.Attempted;
        }

        private static Point ToScreen(TargetWindow target, Point p)
        {
            return new Point(target.Bounds.Left + p.X, target.Bounds.Top + p.Y);
        }
    }
}
