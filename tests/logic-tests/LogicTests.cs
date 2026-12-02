using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Threading;
using System.Xml;
using PopupQuiet;

// This adapter exists only in the isolated logic-test assembly. Monitor.cs resolves
// these types in its own namespace. The real Desktop.cs is deliberately excluded:
// there is no desktop capture, UIA action, mouse movement or OS input in this test.
namespace PopupQuiet
{
    internal sealed class Bitmap : IDisposable
    {
        internal PixelFrame Frame;
        internal Action Disposed;
        public void Dispose() { Disposed(); }
    }

    internal sealed class TargetWindow
    {
        internal static TargetWindow Active;
        internal string ExePath = @"C:\Program Files\示例\Pan.exe";
        internal string WindowClass = "Fixture.Pan";
        internal IntPtr Handle = new IntPtr(221);
        internal Rectangle Bounds = new Rectangle(-600, 30, 340, 170);
        internal PixelFrame Frame;
        internal bool Visible = true, Covered, UnsafeButton, UsePressAndRelease;
        internal int Captures, Disposed, Confirmations, Dispatches, Releases, CancelledReleases;
        internal int OrdinaryCalls, PointerCalls;
        internal string Problem;
        internal Point LastClose;
        internal Action<int> BeforeCapture;
        internal Action BeforeConfirmation, AfterPress, AfterPointerMove;

        public static TargetWindow Foreground() { return Active; }
        public static PixelFrame Pixels(Bitmap image) { return image.Frame; }
        public bool StillForeground() { return Active == this && Visible; }
        public bool OwnsPoint(Point p) { return StillForeground() && !Covered && Bounds.Contains(p); }
        public bool IsUnsafeClose(Point close) { return UnsafeButton; }

        public Bitmap Capture()
        {
            Captures++;
            if (BeforeCapture != null) BeforeCapture(Captures);
            if (Frame == null) return null;
            return new Bitmap { Frame = Frame, Disposed = delegate { Disposed++; } };
        }

        public bool TryDismiss(Point anchor, Point close, Func<bool> reconfirm,
            Func<bool> confirmAfterPress, out string method)
        {
            OrdinaryCalls++;
            if (!BeginAttempt(reconfirm, out method)) return false;
            LastClose = close;
            Dispatches++;
            if (UsePressAndRelease)
            {
                if (AfterPress != null) AfterPress();
                if (StillForeground() && confirmAfterPress()) Releases++;
                else CancelledReleases++;
            }
            return true;
        }

        public bool TryPointerDismiss(Point anchor, Point close, Func<bool> reconfirm,
            Func<bool> confirmHover, out string method)
        {
            PointerCalls++;
            if (!BeginAttempt(reconfirm, out method)) return false;
            if (AfterPointerMove != null) AfterPointerMove();
            if (!StillForeground() || !confirmHover())
            {
                method = "悬停后关闭图案或提示已变化";
                return false;
            }
            LastClose = close;
            Dispatches++;
            Releases++;
            return true;
        }

        private bool BeginAttempt(Func<bool> reconfirm, out string method)
        {
            method = "窗口或鼠标状态已变化";
            Confirmations++;
            if (Problem != null) { method = Problem; return false; }
            if (BeforeConfirmation != null) BeforeConfirmation();
            if (!StillForeground() || !reconfirm()) return false;
            method = "simulated input transport";
            return true;
        }
    }
}

internal static class LogicTests
{
    private static int checks, failures;
    private static readonly Point Click = new Point(201, 45);
    private static readonly Rectangle Title = new Rectangle(44, 46, 60, 21);

    private static void Check(string name, bool result)
    {
        checks++;
        if (!result) failures++;
        Console.WriteLine((result ? "PASS " : "FAIL ") + name);
    }

    private static void Set(PixelFrame frame, int x, int y, byte value)
    {
        int p = (y * frame.Width + x) * 4;
        frame.Bgra[p] = value;
        frame.Bgra[p + 1] = value;
        frame.Bgra[p + 2] = value;
        frame.Bgra[p + 3] = 255;
    }

    private static PixelFrame MakeFrame(bool visible)
    {
        PixelFrame frame = new PixelFrame(340, 170, new byte[340 * 170 * 4]);
        for (int y = 0; y < frame.Height; y++)
            for (int x = 0; x < frame.Width; x++)
                Set(frame, x, y, 246);
        if (!visible) return frame;
        for (int letter = 0; letter < 5; letter++)
            for (int y = 0; y < 13; y++)
                for (int x = 0; x < 7; x++)
                    if ((x == 0 || x == 6 || y == 0 || y == 6 + (letter & 1)) && x + y > letter)
                        Set(frame, Title.X + 4 + letter * 10 + x, Title.Y + 4 + y, 43);
        for (int d = -6; d <= 6; d++)
        {
            Set(frame, Click.X + d, Click.Y + d, 55);
            Set(frame, Click.X + d, Click.Y - d, 55);
        }
        return frame;
    }

    private static PopupRule Rule(VisualSignature signature)
    {
        return new PopupRule {
            Id = Guid.NewGuid().ToString("N"), Name = "网盘 · 开通会员 ×",
            ExePath = @"c:\program files\示例\pan.exe", WindowClass = "Fixture.Pan",
            Enabled = true, Signature = signature
        };
    }

    private sealed class Session
    {
        internal readonly PopupMonitor Monitor = new PopupMonitor();
        internal readonly Settings Settings = new Settings();
        internal readonly TargetWindow Target;
        internal int Revision;

        internal Session(PixelFrame frame, VisualSignature signature)
        {
            Target = new TargetWindow { Frame = frame };
            TargetWindow.Active = Target;
            Settings.Rules.Add(Rule(signature));
        }

        internal ScanResult Tick()
        {
            // Match the MainWindow.ScanTick contract (enabled rules and version fence).
            if (!Settings.Monitoring) return null;
            int snapshot = Revision;
            PopupRule[] enabled = Settings.Rules.Where(r => r.Enabled).ToArray();
            return Monitor.Scan(enabled, snapshot, delegate { return Revision == snapshot; });
        }
    }

    private static void TestMonitor(PixelFrame visible, PixelFrame blank, VisualSignature signature)
    {
        Session session = new Session(visible, signature);
        TargetWindow t = session.Target;
        ScanResult first = session.Tick();
        Check("normal rule dispatch after fresh visual confirmation",
            first != null && first.Issued && first.RuleId == session.Settings.Rules[0].Id && t.Dispatches == 1 &&
            t.Captures == 2 && t.Confirmations == 1 && t.LastClose == Click);
        for (int i = 0; i < 5; i++) session.Tick();
        Check("persistent prompt attempted once", t.Dispatches == 1 && t.Confirmations == 1);
        Thread.Sleep(4100);
        ScanResult still = session.Tick();
        Check("persistent prompt reports still visible once without a second action",
            still != null && !still.Issued && still.Message.Contains("仍然可见") && session.Tick() == null && t.Dispatches == 1);
        t.Frame = blank; session.Tick();
        t.Frame = visible; session.Tick();
        Check("one missing frame does not rearm", t.Dispatches == 1);
        t.Frame = blank; t.Covered = true;
        for (int i = 0; i < 4; i++) session.Tick();
        t.Frame = visible; t.Covered = false; session.Tick();
        Check("covered window does not rearm the visible prompt", t.Dispatches == 1);
        t.Frame = blank; session.Tick(); session.Tick();
        t.Frame = visible; session.Tick();
        Check("reappearing prompt after two exposed absent frames", t.Dispatches == 2);
        Check("all synthetic captures disposed", t.Captures == t.Disposed);

        session = new Session(visible, signature);
        t = session.Target;
        string path = t.ExePath;
        t.ExePath = @"C:\tmp\Pan.exe";
        Check("different program with same basename never captured", session.Tick() == null && t.Captures == 0);
        t.ExePath = path;
        t.WindowClass = "Fixture.Other";
        Check("same process, different window class never captured", session.Tick() == null && t.Captures == 0);
        t.WindowClass = "Fixture.Pan";
        TargetWindow.Active = null;
        Check("no foreground target", session.Tick() == null && t.Captures == 0);
        TargetWindow.Active = t;
        t.UnsafeButton = true;
        Check("titlebar-risk guard", session.Tick() == null && t.Dispatches == 0 && t.Confirmations == 0);
        t.UnsafeButton = false;
        t.Frame = null;
        Check("unavailable capture", session.Tick() == null && t.Dispatches == 0);
        t.Frame = visible;
        session.Settings.Monitoring = false;
        int before = t.Captures;
        Check("global pause", session.Tick() == null && t.Captures == before);
        session.Settings.Monitoring = true;
        session.Settings.Rules[0].Enabled = false;
        session.Revision++;
        Check("disabled rule not seen by monitor", session.Tick() == null && t.Captures == before);
        session.Settings.Rules[0].Enabled = true;
        session.Revision++;
        Check("reactivating rule takes effect", session.Tick() != null && t.Dispatches == 1);

        session = new Session(visible, signature);
        t = session.Target;
        t.BeforeConfirmation = delegate { session.Revision++; };
        Check("cancel between initial recognition and dispatch", session.Tick() == null &&
            t.Confirmations == 1 && t.Dispatches == 0 && t.Captures == 1);
        t.BeforeConfirmation = null;
        Check("next configuration generation can match", session.Tick() != null && t.Dispatches == 1);

        session = new Session(visible, signature);
        t = session.Target;
        t.BeforeCapture = delegate(int n) { if (n == 2) session.Revision++; };
        Check("cancel during fresh screenshot discards pending action", session.Tick() == null &&
            t.Captures == 2 && t.Disposed == 2 && t.Dispatches == 0);
        session = new Session(visible, signature);
        t = session.Target;
        t.BeforeCapture = delegate(int n) { if (n == 2) t.Frame = blank; };
        Check("popup vanished before dispatch", session.Tick() == null && t.Dispatches == 0);
        before = t.Confirmations;
        t.Frame = visible; t.BeforeCapture = null;
        session.Tick();
        Check("failed dispatch cooldown", t.Confirmations == before);

        session = new Session(visible, signature);
        t = session.Target;
        t.Problem = "目标程序的权限级别阻止了点击";
        ScanResult problem = session.Tick();
        Check("transport diagnostic is not a delivered operation", problem != null && !problem.Issued &&
            problem.Message.Contains(t.Problem) && t.Dispatches == 0 && session.Tick() == null);
        Check("refusal by normal transport never escalates to pointer input", t.OrdinaryCalls == 1 && t.PointerCalls == 0);

        session = new Session(visible, signature);
        t = session.Target;
        PixelFrame pressed = MakeFrame(true);
        for (int y = Click.Y - 6; y <= Click.Y + 6; y++)
            for (int x = Click.X - 6; x <= Click.X + 6; x++)
                Set(pressed, x, y, 27);
        t.UsePressAndRelease = true;
        t.AfterPress = delegate { t.Frame = pressed; };
        Check("post-press marker survives painted button state",
            session.Tick().Issued && t.Captures == 3 && t.Dispatches == 1 && t.Releases == 1 && t.CancelledReleases == 0);
        session = new Session(visible, signature);
        t = session.Target; t.UsePressAndRelease = true;
        t.AfterPress = delegate { t.Frame = blank; };
        Check("post-press disappearance suppresses release into revealed content",
            session.Tick().Issued && t.Dispatches == 1 && t.Releases == 0 && t.CancelledReleases == 1);
        session = new Session(visible, signature);
        t = session.Target; t.UsePressAndRelease = true;
        t.AfterPress = delegate { session.Revision++; };
        Check("post-press user cancellation suppresses release",
            session.Tick().Issued && t.Releases == 0 && t.CancelledReleases == 1 && t.Captures == 2);
    }

    private static void TestPerRulePointerOption(PixelFrame visible, PixelFrame blank, VisualSignature signature)
    {
        Session session = new Session(visible, signature);
        TargetWindow target = session.Target;
        PopupRule unrelated = Rule(signature);
        unrelated.UsePointerClick = true;
        unrelated.ExePath = @"C:\Other\Pan.exe";
        session.Settings.Rules.Insert(0, unrelated);
        ScanResult hit = session.Tick();
        Check("opt-in on another program does not change matching rule's default transport",
            hit != null && hit.Issued && target.OrdinaryCalls == 1 && target.PointerCalls == 0);
        session = new Session(visible, signature);
        target = session.Target;
        PopupRule selected = session.Settings.Rules[0];
        selected.UsePointerClick = true;
        hit = session.Tick();
        Check("explicit pointer option selects only that transport after fresh confirmation",
            hit != null && hit.Issued && hit.RuleId == selected.Id && target.OrdinaryCalls == 0 &&
            target.PointerCalls == 1 && target.Dispatches == 1 && target.Releases == 1 && target.Captures == 3);
        session.Tick();
        Check("pointer compatibility shares once-per-episode behavior", target.PointerCalls == 1 && target.Dispatches == 1);
        session = new Session(blank, signature);
        target = session.Target;
        session.Settings.Rules[0].UsePointerClick = true;
        Check("pointer opt-in still requires both visual regions",
            session.Tick() == null && target.PointerCalls == 0 && target.Dispatches == 0);
        target.Frame = visible;
        target.UnsafeButton = true;
        Check("pointer opt-in cannot bypass protected window controls",
            session.Tick() == null && target.PointerCalls == 0 && target.Dispatches == 0);
        target.UnsafeButton = false;
        target.BeforeConfirmation = delegate { session.Revision++; };
        Check("pending pointer match cancels when settings change before press", session.Tick() == null &&
            target.PointerCalls == 1 && target.Dispatches == 0 && target.Releases == 0);
        session = new Session(visible, signature);
        target = session.Target;
        session.Settings.Rules[0].UsePointerClick = true;
        target.BeforeCapture = delegate(int count) { if (count == 2) target.Frame = blank; };
        Check("pointer opt-in cancels when first visual match is stale", session.Tick() == null &&
            target.PointerCalls == 1 && target.Dispatches == 0 && target.Releases == 0);
        session = new Session(visible, signature);
        target = session.Target;
        session.Settings.Rules[0].UsePointerClick = true;
        target.AfterPointerMove = delegate { target.Frame = blank; };
        hit = session.Tick();
        Check("disappearance during pointer hover cancels before input", hit != null && !hit.Issued &&
            target.PointerCalls == 1 && target.Dispatches == 0 && target.Releases == 0);
        session = new Session(visible, signature);
        target = session.Target;
        session.Settings.Rules[0].UsePointerClick = true;
        target.AfterPointerMove = delegate
        {
            PixelFrame hover = MakeFrame(true);
            for (int y = Click.Y - 9; y <= Click.Y + 9; y++)
                for (int x = Click.X - 9; x <= Click.X + 9; x++)
                    Set(hover, x, y, (byte)(255 - hover.Bgra[(y * hover.Width + x) * 4]));
            target.Frame = hover;
        };
        hit = session.Tick();
        Check("pointer mode accepts a recoloured X at hover", hit != null && hit.Issued &&
            target.Dispatches == 1 && target.Captures == 3);
        session = new Session(visible, signature);
        target = session.Target;
        session.Settings.Rules[0].UsePointerClick = true;
        target.AfterPointerMove = delegate
        {
            PixelFrame newAction = MakeFrame(true);
            for (int y = Click.Y - 9; y <= Click.Y + 9; y++)
                for (int x = Click.X - 9; x <= Click.X + 9; x++)
                    Set(newAction, x, y, (byte)(x == Click.X || y == Click.Y ? 230 : 33));
            target.Frame = newAction;
        };
        hit = session.Tick();
        Check("pointer mode rejects a different action exposed by hovering even with the same title",
            hit != null && !hit.Issued && target.Dispatches == 0 && target.Captures == 3);
    }

    private static void TestStore(string root, VisualSignature signature)
    {
        string dir = Path.Combine(root, "网盘 规则");
        string path = Path.Combine(dir, "rules.xml");
        RuleStore store = new RuleStore(dir);
        string notice;
        Settings data = store.Load(out notice);
        Check("first-run empty state", data.Monitoring && data.Rules.Count == 0 && notice == null);
        data.Monitoring = false;
        data.Rules.Add(Rule(signature));
        data.Rules[0].Enabled = false;
        store.Save(data);
        string original = File.ReadAllText(path);
        data = new RuleStore(dir).Load(out notice);
        Check("real XML restart preserves Unicode rule, action and pause state", !data.Monitoring &&
            !data.Rules[0].Enabled && data.Rules[0].Name == "网盘 · 开通会员 ×" &&
            data.Rules[0].ExePath.Contains("示例") && VisualMatcher.IsValid(data.Rules[0].Signature));
        data.Rules[0].Name = "第二次保存";
        store.Save(data);
        string second = File.ReadAllText(path);
        Check("replacing primary retains its exact preceding content as backup",
            File.ReadAllText(path + ".bak") == original && second != original);
        data.Rules[0].Name = "第三次保存";
        store.Save(data);
        Check("later saves rotate valid backup and remove temporary files",
            File.ReadAllText(path + ".bak") == second && Directory.GetFiles(dir, "*.tmp").Length == 0);
        File.WriteAllText(path, "<damaged>");
        data = store.Load(out notice);
        Check("damaged main file recovers last good stored rule", data.Rules.Count == 1 &&
            data.Rules[0].Name == "第二次保存" && !String.IsNullOrWhiteSpace(notice));
        string[] preserved = Directory.GetFiles(dir, "*.unreadable-*");
        Check("unreadable primary bytes preserved", preserved.Length == 1 && File.ReadAllText(preserved[0]) == "<damaged>");
        data.Rules[0].Name = "恢复后再保存";
        store.Save(data);
        File.WriteAllText(path, "<damaged-again>");
        data = new RuleStore(dir).Load(out notice);
        Check("a second recovery after saving still finds a healthy backup",
            data.Rules.Count == 1 && data.Rules[0].Name == "第二次保存");

        string partialDir = Path.Combine(root, "partial");
        store = new RuleStore(partialDir);
        data = new Settings();
        PopupRule healthy = Rule(signature);
        data.Rules.Add(healthy);
        data.Rules.Add(healthy);
        PopupRule invalid = Rule(signature); invalid.Id = "?"; data.Rules.Add(invalid);
        store.Save(data);
        data = store.Load(out notice);
        Check("invalid or duplicate records do not hide healthy rule",
            data.Rules.Count == 1 && data.Rules[0].Id == healthy.Id && !String.IsNullOrEmpty(notice));

        string flagsDir = Path.Combine(root, "compatibility-option");
        store = new RuleStore(flagsDir);
        data = new Settings();
        PopupRule enabled = Rule(signature);
        enabled.UsePointerClick = true;
        data.Rules.Add(enabled);
        data.Rules.Add(Rule(signature));
        store.Save(data);
        data = new RuleStore(flagsDir).Load(out notice);
        Check("compatibility preference persists individually", data.Rules.Count == 2 &&
            data.Rules[0].UsePointerClick && !data.Rules[1].UsePointerClick);
        string flagPath = Path.Combine(flagsDir, "rules.xml");
        XmlDocument legacy = new XmlDocument();
        legacy.XmlResolver = null;
        legacy.Load(flagPath);
        foreach (XmlNode node in legacy.SelectNodes("//UsePointerClick"))
            node.ParentNode.RemoveChild(node);
        legacy.Save(flagPath);
        data = new RuleStore(flagsDir).Load(out notice);
        Check("existing XML with no compatibility field defaults every rule to normal transport", notice == null &&
            data.Rules.Count == 2 && data.Rules.All(r => !r.UsePointerClick) && data.Rules[0].Id == enabled.Id);

        string blocked = Path.Combine(root, "failed-replace");
        store = new RuleStore(blocked);
        data = new Settings(); data.Rules.Add(Rule(signature)); store.Save(data);
        string live = Path.Combine(blocked, "rules.xml");
        string saved = File.ReadAllText(live);
        Directory.CreateDirectory(live + ".bak");
        data.Rules[0].Name = "一次失败的写入";
        bool failed = false;
        try { store.Save(data); }
        catch (IOException) { failed = true; }
        catch (UnauthorizedAccessException) { failed = true; }
        Check("failed replacement retains old primary and cleans temp",
            failed && File.ReadAllText(live) == saved && Directory.GetFiles(blocked, "*.tmp").Length == 0);
    }

    private static void TestAtomicReader(string root, VisualSignature signature)
    {
        string dir = Path.Combine(root, "atomics");
        string path = Path.Combine(dir, "rules.xml");
        RuleStore store = new RuleStore(dir);
        Settings data = new Settings();
        data.Rules.Add(Rule(signature)); store.Save(data);
        int finished = 0, reads = 0, errors = 0;
        using (ManualResetEvent firstRead = new ManualResetEvent(false))
        {
            Thread reader = new Thread(delegate()
            {
                do
                {
                    try
                    {
                        using (FileStream stream = new FileStream(path, FileMode.Open, FileAccess.Read,
                            FileShare.ReadWrite | FileShare.Delete))
                        {
                            XmlDocument xml = new XmlDocument();
                            xml.XmlResolver = null;
                            xml.Load(stream);
                            if (xml.DocumentElement.Name != "PopupQuiet" || xml.SelectSingleNode("//Signature/AnchorBgr") == null)
                                errors++;
                        }
                        reads++;
                    }
                    catch (Exception) { errors++; }
                    firstRead.Set();
                } while (Volatile.Read(ref finished) == 0);
            });
            reader.IsBackground = true;
            reader.Start();
            firstRead.WaitOne();
            try
            {
                for (int i = 0; i < 18; i++)
                {
                    data.Rules[0].Name = "保存 " + i;
                    store.Save(data);
                    Thread.Yield();
                }
            }
            finally { Volatile.Write(ref finished, 1); reader.Join(); }
        }
        Check("concurrent reader observes only complete XML replacements", reads > 0 && errors == 0);
    }

    public static int Main()
    {
        PixelFrame visible = MakeFrame(true), blank = MakeFrame(false);
        VisualSignature signature = VisualMatcher.Learn(visible, Title, Click);
        TestMonitor(visible, blank, signature);
        TestPerRulePointerOption(visible, blank, signature);
        string root = Path.Combine(AppDomain.CurrentDomain.BaseDirectory,
            "logic-sandbox-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        try { TestStore(root, signature); TestAtomicReader(root, signature); }
        finally { Directory.Delete(root, true); }
        Console.WriteLine("{0} integration checks, {1} failed. Desktop capture/input replaced with an in-memory adapter.", checks, failures);
        return failures == 0 ? 0 : 1;
    }
}
