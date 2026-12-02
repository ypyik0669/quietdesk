using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;

namespace PopupQuiet
{
    // This executable only runs in the default Windows Sandbox account. The child
    // creates the only fixture window; every harness message validates its PID.
    internal static class WindowsAcceptance
    {
        internal const int FixtureMessage = 0x8031;
        internal enum Op { NativeOffer = 1, Decoy, DrawnOffer, MoveForm, ClickCount, IsShowing,
            ChangeOnPress, UnwantedReleases, ChangesOnPress }
        internal static readonly Rectangle Title = new Rectangle(66, 90, 167, 35);
        internal static readonly Point CloseMark = new Point(424, 104);

        [DllImport("user32.dll", SetLastError = true)]
        private static extern IntPtr SendMessageTimeout(IntPtr h, uint message, IntPtr w,
            IntPtr l, uint flags, uint timeout, out IntPtr result);
        [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out int id);
        [DllImport("user32.dll")] private static extern bool SetForegroundWindow(IntPtr window);

        [STAThread]
        private static int Main(string[] args)
        {
            if (!String.Equals(Environment.UserName, "WDAGUtilityAccount", StringComparison.OrdinalIgnoreCase))
            {
                Console.Error.WriteLine("Run Start-SandboxTests.ps1 to use the isolated Windows Sandbox desktop.");
                return 2;
            }
            if (args.Length == 1 && args[0] == "--fixture")
            {
                Application.EnableVisualStyles();
                Application.SetCompatibleTextRenderingDefault(false);
                using (var form = new FixtureForm()) Application.Run(form);
                return 0;
            }
            if (args.Length != 1 || args[0] != "--acceptance") return 2;
            int exitCode = 1;
            var tester = new Thread(delegate()
            {
                try { Run(); Console.WriteLine("PASS: all isolated Windows checks completed."); exitCode = 0; }
                catch (Exception error) { Console.Error.WriteLine("FAIL: " + error); }
            });
            tester.SetApartmentState(ApartmentState.MTA); // Match the application's scanner thread.
            tester.Start();
            tester.Join();
            return exitCode;
        }

        private static void Require(bool condition, string detail)
        {
            if (!condition) throw new InvalidOperationException(detail);
        }

        private static bool Until(Func<bool> predicate, int milliseconds)
        {
            var deadline = Stopwatch.StartNew();
            do { if (predicate()) return true; Thread.Sleep(80); } while (deadline.ElapsedMilliseconds < milliseconds);
            return false;
        }

        private static int Tell(Process fixture, Op command)
        {
            int owner;
            IntPtr h = fixture.MainWindowHandle, result;
            Require(h != IntPtr.Zero && GetWindowThreadProcessId(h, out owner) != 0 && owner == fixture.Id,
                "The fixture no longer owns its window.");
            Require(SendMessageTimeout(h, FixtureMessage, new IntPtr((int)command), IntPtr.Zero,
                2, 1500, out result) != IntPtr.Zero, "Fixture did not handle " + command);
            return result.ToInt32();
        }

        private static TargetWindow FixtureTarget(Process fixture)
        {
            TargetWindow t = TargetWindow.Foreground();
            Require(t != null && t.Handle == fixture.MainWindowHandle && t.ProcessId == fixture.Id,
                "The foreground window is not the fixture.");
            return t;
        }

        private static PixelFrame Snapshot(TargetWindow target)
        {
            using (Bitmap bitmap = target.Capture())
            {
                Require(bitmap != null, "No foreground fixture screenshot.");
                return TargetWindow.Pixels(bitmap);
            }
        }

        private static PopupRule Learn(TargetWindow target)
        {
            return new PopupRule { Id = Guid.NewGuid().ToString("N"), Name = "Training prompt", ExePath = target.ExePath,
                WindowClass = target.WindowClass, Signature = VisualMatcher.Learn(Snapshot(target), Title, CloseMark) };
        }

        private static ScanResult RunMonitor(Process fixture, PopupMonitor monitor, PopupRule rule, int expectedClicks)
        {
            ScanResult result = null;
            Require(Until(delegate
            {
                FixtureTarget(fixture);
                result = monitor.Scan(new PopupRule[] { rule }, 1, delegate { return true; });
                return result != null && result.Issued;
            }, 9000), "Monitor did not issue a matching action.");
            Require(Until(delegate { return Tell(fixture, Op.ClickCount) == expectedClicks &&
                Tell(fixture, Op.IsShowing) == 0; }, 3200), "Monitor issued an action but the fixture did not dismiss the prompt.");
            return result;
        }

        private static void Run()
        {
            var start = new ProcessStartInfo(Assembly.GetExecutingAssembly().Location, "--fixture");
            start.UseShellExecute = false;
            start.CreateNoWindow = true;
            using (Process fixture = Process.Start(start))
            {
                try
                {
                    Require(Until(delegate { fixture.Refresh(); return fixture.MainWindowHandle != IntPtr.Zero; }, 10000),
                        "Fixture window failed to open.");
                    SetForegroundWindow(fixture.MainWindowHandle);
                    Require(Until(delegate { var t = TargetWindow.Foreground(); return t != null && t.ProcessId == fixture.Id; }, 8000),
                        "Fixture failed to take foreground focus inside Windows Sandbox.");
                    Thread.Sleep(500);
                    TargetWindow target = FixtureTarget(fixture);
                    PopupRule rule = Learn(target);
                    var monitor = new PopupMonitor();
                    Point marker, close;
                    Require(VisualMatcher.TryLocate(Snapshot(target), rule.Signature, out marker, out close) && close == CloseMark,
                        "Could not relocate the learned marker and close button.");
                    string method;
                    Require(!target.TryDismiss(marker, close, delegate { return false; }, out method) &&
                        Tell(fixture, Op.ClickCount) == 0, "Dismiss ignored its final confirmation guard.");
                    Console.WriteLine("PASS: learned from actual foreground pixels; final veto produced no click.");

                    Tell(fixture, Op.MoveForm);
                    Require(!target.StillForeground() && !target.TryDismiss(marker, close, delegate { return true; }, out method),
                        "Stale window geometry was accepted.");
                    Thread.Sleep(180);
                    target = FixtureTarget(fixture);
                    string path = rule.ExePath;
                    rule.ExePath = Path.Combine(Path.GetDirectoryName(path), "OtherApplication.exe");
                    Require(monitor.Scan(new PopupRule[] { rule }, 1, delegate { return true; }) == null &&
                        Tell(fixture, Op.ClickCount) == 0, "A rule for another executable was applied.");
                    rule.ExePath = path;
                    Console.WriteLine("PASS: moved window and nonmatching executable were skipped.");

                    Tell(fixture, Op.Decoy);
                    Thread.Sleep(200);
                    Require(!VisualMatcher.TryLocate(Snapshot(target), rule.Signature, out marker, out close),
                        "Same X with a different prompt still matched.");
                    Require(monitor.Scan(new PopupRule[] { rule }, 1, delegate { return true; }) == null &&
                        Tell(fixture, Op.ClickCount) == 0 && Tell(fixture, Op.IsShowing) == 1,
                        "The different prompt was dismissed.");
                    Console.WriteLine("PASS: a different prompt with the identical close button stayed open.");

                    Tell(fixture, Op.NativeOffer);
                    Thread.Sleep(200);
                    ScanResult native = RunMonitor(fixture, monitor, rule, 1);
                    Console.WriteLine("PASS: native button dismissed only the learned in-app prompt. " + native.Message);
                    Require(monitor.Scan(new PopupRule[] { rule }, 1, delegate { return true; }) == null &&
                        Tell(fixture, Op.ClickCount) == 1, "Action repeated after the prompt was dismissed.");

                    Tell(fixture, Op.DrawnOffer);
                    Thread.Sleep(200);
                    PopupRule drawn = Learn(FixtureTarget(fixture));
                    ScanResult painted = RunMonitor(fixture, monitor, drawn, 2);
                    Console.WriteLine("PASS: a custom-painted in-app X dismissed its prompt. " + painted.Message);

                    Tell(fixture, Op.DrawnOffer);
                    Thread.Sleep(200);
                    target = FixtureTarget(fixture);
                    PopupRule pointerRule = Learn(target);
                    pointerRule.UsePointerClick = true;
                    Point resting = new Point(target.Bounds.Left + 16, target.Bounds.Top + 16);
                    Cursor.Position = resting;
                    Thread.Sleep(1100);
                    RunMonitor(fixture, monitor, pointerRule, 3);
                    Require(Until(delegate { return Cursor.Position == resting; }, 2000),
                        "Opt-in pointer mode did not restore the cursor after dismissal.");
                    Console.WriteLine("PASS: opt-in cursor click dismissed the prompt and restored the original pointer position.");

                    // This panel swaps its contents in MouseDown, retaining the very same HWND.
                    // The recorded marker must still be present before sending MouseUp to it.
                    Tell(fixture, Op.ChangeOnPress);
                    Thread.Sleep(200);
                    PopupRule transition = Learn(FixtureTarget(fixture));
                    Require(Until(delegate { var action = monitor.Scan(new PopupRule[] { transition }, 1,
                        delegate { return true; }); return action != null && action.Issued; }, 9000),
                        "No action was issued on the changing panel.");
                    Require(Tell(fixture, Op.ChangesOnPress) == 1 && Tell(fixture, Op.UnwantedReleases) == 0 &&
                        Tell(fixture, Op.ClickCount) == 3, "A release reached the replacement screen.");
                    Console.WriteLine("PASS: screen changed on mouse-down; no release was sent to its replacement.");
                }
                finally
                {
                    if (!fixture.HasExited)
                    {
                        fixture.CloseMainWindow();
                        if (!fixture.WaitForExit(1500)) fixture.Kill();
                    }
                }
            }
        }
    }

    internal sealed class FixtureForm : Form
    {
        private readonly Panel card = new Panel();
        private readonly Button button = new Button();
        private readonly Font titleFont = new Font("Segoe UI", 17, FontStyle.Bold, GraphicsUnit.Pixel);
        private int clicks;
        private int changesOnPress, unwantedReleases;
        private WindowsAcceptance.Op state;

        internal FixtureForm()
        {
            AutoScaleMode = AutoScaleMode.None;
            StartPosition = FormStartPosition.Manual;
            Location = new Point(40, 50);
            ClientSize = new Size(525, 300);
            Text = "PopupQuiet isolated fixture";
            BackColor = Color.FromArgb(211, 221, 227);
            card.Bounds = new Rectangle(40, 64, 425, 154);
            card.BackColor = Color.White;
            card.Paint += PaintCard;
            card.MouseDown += delegate(object sender, MouseEventArgs e)
            {
                if (state != WindowsAcceptance.Op.ChangeOnPress || e.Button != MouseButtons.Left ||
                    !button.Bounds.Contains(e.Location)) return;
                changesOnPress++;
                state = WindowsAcceptance.Op.Decoy;
                card.Refresh();
            };
            card.MouseUp += delegate(object sender, MouseEventArgs e)
            {
                if (state == WindowsAcceptance.Op.Decoy && changesOnPress > 0) unwantedReleases++;
                if (state == WindowsAcceptance.Op.DrawnOffer && e.Button == MouseButtons.Left &&
                    button.Bounds.Contains(e.Location)) Dismiss();
            };
            button.SetBounds(362, 22, 44, 36);
            button.Text = "×";
            button.AccessibleName = "关闭";
            button.Font = titleFont;
            button.TabStop = false;
            button.Click += delegate { Dismiss(); };
            card.Controls.Add(button);
            Controls.Add(card);
            ShowState(WindowsAcceptance.Op.NativeOffer);
        }

        private void ShowState(WindowsAcceptance.Op next)
        {
            state = next;
            card.Show();
            button.Visible = next != WindowsAcceptance.Op.DrawnOffer && next != WindowsAcceptance.Op.ChangeOnPress;
            card.Refresh();
        }

        private void Dismiss() { clicks++; card.Hide(); }

        private void PaintCard(object sender, PaintEventArgs e)
        {
            bool offer = state != WindowsAcceptance.Op.Decoy;
            Rectangle title = WindowsAcceptance.Title;
            title.Offset(-card.Left, -card.Top);
            TextRenderer.DrawText(e.Graphics, offer ? "MEMBERSHIP OFFER" : "DELETE LOCAL FILES", titleFont,
                title, offer ? Color.Navy : Color.Maroon, Color.White,
                TextFormatFlags.Left | TextFormatFlags.VerticalCenter | TextFormatFlags.SingleLine | TextFormatFlags.NoPadding);
            if (button.Visible) return;
            int x = WindowsAcceptance.CloseMark.X - card.Left, y = WindowsAcceptance.CloseMark.Y - card.Top;
            using (var pen = new Pen(Color.FromArgb(25, 45, 65), 3))
            {
                e.Graphics.DrawLine(pen, x - 6, y - 6, x + 6, y + 6);
                e.Graphics.DrawLine(pen, x + 6, y - 6, x - 6, y + 6);
            }
        }

        protected override void WndProc(ref Message m)
        {
            if (m.Msg != WindowsAcceptance.FixtureMessage) { base.WndProc(ref m); return; }
            var command = (WindowsAcceptance.Op)m.WParam.ToInt32();
            switch (command)
            {
                case WindowsAcceptance.Op.ClickCount: m.Result = new IntPtr(clicks); return;
                case WindowsAcceptance.Op.IsShowing: m.Result = new IntPtr(card.Visible ? 1 : 0); return;
                case WindowsAcceptance.Op.ChangesOnPress: m.Result = new IntPtr(changesOnPress); return;
                case WindowsAcceptance.Op.UnwantedReleases: m.Result = new IntPtr(unwantedReleases); return;
                case WindowsAcceptance.Op.MoveForm: Location = new Point(Left + 11, Top + 9); break;
                case WindowsAcceptance.Op.NativeOffer:
                case WindowsAcceptance.Op.Decoy:
                case WindowsAcceptance.Op.ChangeOnPress:
                case WindowsAcceptance.Op.DrawnOffer: ShowState(command); break;
                default: return;
            }
            m.Result = new IntPtr(1);
        }

        protected override void Dispose(bool disposing)
        {
            base.Dispose(disposing);
            if (disposing) titleFont.Dispose();
        }
    }
}
