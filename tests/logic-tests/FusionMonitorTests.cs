using System;
using System.Drawing;
using System.Reflection;
using PopupQuiet;

// Compiles alongside the existing LogicTests in-memory desktop adapter.
internal static class FusionMonitorTests
{
    private static int checks;
    private static readonly Func<bool> Allowed = () => true;

    private static void Check(bool ok, string message)
    {
        if (!ok) throw new Exception(message);
        checks++;
        Console.WriteLine("PASS " + message);
    }

    private static T Fixture<T>(string name, object arg)
    {
        return (T)typeof(LogicTests).GetMethod(name, BindingFlags.NonPublic | BindingFlags.Static).Invoke(null, new[] { arg });
    }

    public static int Main()
    {
        var image = Fixture<PixelFrame>("MakeFrame", true);
        var blank = Fixture<PixelFrame>("MakeFrame", false);
        var title = new Rectangle(44, 46, 60, 21);
        var point = new Point(201, 45);
        var rule = Fixture<PopupRule>("Rule", VisualMatcher.Learn(image, title, point));
        var duplicate = Fixture<PopupRule>("Rule", VisualMatcher.Learn(image, title, new Point(point.X + 2, point.Y + 2)));
        var pair = new [] {rule, duplicate};
        var target = new TargetWindow { Frame = image };
        TargetWindow.Active = target;
        var monitor = new PopupMonitor();
        bool matched, inspected;
        var hit = monitor.Scan(pair, 3, Allowed, new IntPtr(999), true, false, out matched, out inspected);
        Check(hit == null && !matched && !inspected && target.Captures == 0, "wrong foreground handle never captures or claims the window");
        hit = monitor.Scan(pair, 3, Allowed, target.Handle, true, true, out matched, out inspected);
        Check(hit == null && matched && inspected && target.Dispatches == 0, "read-only probe recognizes without dispatching or consuming a hit");
        hit = monitor.Scan(pair, 3, Allowed, target.Handle, true, false, out matched, out inspected);
        Check(hit != null && hit.Observed && !hit.Issued && matched && inspected && target.Confirmations == 0, "first real dry-run observation occurs exactly once and uses no action transport");
        hit = monitor.Scan(new[] { duplicate, rule }, 3, Allowed, target.Handle, true, false, out matched, out inspected);
        Check(hit == null && matched && inspected && target.Confirmations == 0, "reordered duplicate selecting a nearby pixel cannot double-log the same card");
        hit = monitor.Scan(pair, 4, Allowed, target.Handle, false, false, out matched, out inspected);
        Check(hit != null && hit.Issued && matched && inspected && target.Dispatches == 1, "transition from dry run to active dispatches once");
        target.Frame = blank;
        for (int n=0;n<3;n++)
        {
            hit = monitor.Scan(pair, 500+n, Allowed, target.Handle, true, true, out matched, out inspected);
            Check(hit == null && !matched && inspected, "probe reports confirmed absence on a readable frame " + n);
        }
        target.Frame = image;
        hit = monitor.Scan(new[] { duplicate, rule }, 4, Allowed, target.Handle, false, false, out matched, out inspected);
        Check(hit == null && matched && inspected && target.Dispatches == 1, "probes of absent frames and foreign revisions never rearm real actions");
        target.Frame = null;
        hit = monitor.Scan(pair, 4, Allowed, target.Handle, true, true, out matched, out inspected);
        Check(hit == null && !matched && !inspected, "unavailable frame is not evidence of disappearance");
        target.Frame = image;
        target.BeforeCapture = ignored => target.Visible = false;
        hit = monitor.Scan(pair, 4, Allowed, target.Handle, true, true, out matched, out inspected);
        Check(hit == null && !matched && !inspected, "foreground change before probe completes is never confirmed");
        target.BeforeCapture = null; target.Visible = true;
        hit = monitor.Scan(pair, 4, () => false, target.Handle, true, true, out matched, out inspected);
        Check(hit == null && !matched && !inspected, "cancelled read-only probe cannot release a prior claim");
        target.Frame = blank;
        for (int n=0;n<2;n++) monitor.Scan(pair, 4, Allowed, target.Handle, false, false, out matched, out inspected);
        target.Frame = image;
        hit = monitor.Scan(pair, 4, Allowed, target.Handle, false, false, out matched, out inspected);
        Check(hit != null && hit.Issued && matched && target.Dispatches == 2, "a fresh appearance after two real clear frames can act again");
        target.UnsafeButton = true;
        hit = monitor.Scan(pair, 5, Allowed, target.Handle, false, false, out matched, out inspected);
        Check(hit == null && matched && inspected && target.Dispatches == 2, "recognized but protected close point is claimed without dispatch");
        target.UnsafeButton = false; target.Covered = true;
        hit = monitor.Scan(pair, 6, Allowed, target.Handle, true, false, out matched, out inspected);
        Check(hit == null && matched && inspected && target.Dispatches == 2, "covered pair cannot generate an observed event or action");
        Console.WriteLine(checks + " visual arbitration checks passed");
        return 0;
    }
}
