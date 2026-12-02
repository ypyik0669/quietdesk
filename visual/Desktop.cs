using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Automation;
using System.Windows.Forms;
using UiaPoint = System.Windows.Point;
using UiaRect = System.Windows.Rect;

namespace PopupQuiet
{
    // Geometry is always expressed in physical pixels. Bounds excludes the native title bar.
    public sealed class TargetWindow
    {
        public IntPtr Handle;
        public string ExePath, WindowClass;
        public Rectangle Bounds;
        public int ProcessId;

        private bool protectCaptionCorner;
        private Rectangle captionButtons;
        private double dpiScale = 1.0;
        private const long MaxPixels = 24L * 1024 * 1024;
        private static readonly int[] HeldKeys = { 1, 2, 4, 5, 6, 0x10, 0x11, 0x12, 0x5B, 0x5C };
        private static readonly HashSet<string> DismissLabels = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        {
            "×", "✕", "✖", "✗", "Ｘ", "x", "close", "dismiss", "cancel", "skip", "not now", "maybe later",
            "close dialog", "close popup", "no thanks", "no, thanks", "remind me later", "later",
            "关闭", "關閉", "关闭弹窗", "关闭提示", "关闭广告", "关闭活动", "取消", "跳过", "暂不", "稍后", "稍后再说",
            "以后再说", "以后再说吧", "暂不开通", "暂不升级", "暂不购买", "暂时不用", "暂时不要", "暂不需要",
            "暂不考虑", "稍后提醒", "下次再说", "下次再看", "不用了", "不，谢谢", "我知道了", "知道了", "不再提示", "不再提醒"
        };
        private static readonly HashSet<string> DismissIds = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        {
            "close", "dismiss", "btnClose", "btnCancel", "buttonClose", "closeButton", "closeBtn", "dismissButton",
            "close-button", "close_button", "popup-close", "dialog-close"
        };

        public static TargetWindow Foreground()
        {
            IntPtr hwnd = Win.GetForegroundWindow();
            if (hwnd == IntPtr.Zero || hwnd == Win.GetDesktopWindow() || hwnd == Win.GetShellWindow() ||
                !Win.IsWindowVisible(hwnd) || !Win.IsWindowEnabled(hwnd) || Win.IsIconic(hwnd)) return null;
            int pid;
            if (Win.GetWindowThreadProcessId(hwnd, out pid) == 0 || pid == Win.GetCurrentProcessId()) return null;
            StringBuilder className = new StringBuilder(256);
            if (Win.GetClassName(hwnd, className, className.Capacity) == 0) return null;
            string cls = className.ToString();
            if (cls == "Progman" || cls == "WorkerW" || cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd") return null;
            Rectangle bounds;
            if (!ReadBounds(hwnd, out bounds) || bounds.Width < 16 || bounds.Height < 16 ||
                (long)bounds.Width * bounds.Height > MaxPixels) return null;
            string exePath = ProcessPath(pid);
            if (String.IsNullOrEmpty(exePath)) return null;

            TargetWindow target = new TargetWindow();
            target.Handle = hwnd;
            target.ProcessId = pid;
            target.ExePath = exePath;
            target.WindowClass = StableClass(cls);
            target.Bounds = bounds;
            try { target.dpiScale = Math.Max(1.0, Win.GetDpiForWindow(hwnd) / 96.0); }
            catch (EntryPointNotFoundException) { }
            // Borderless main windows can draw their own app-closing X in their client area.
            Win.RECT outer;
            bool hasOuter = Win.GetWindowRect(hwnd, out outer);
            target.protectCaptionCorner = Win.GetWindow(hwnd, 4 /* GW_OWNER */) == IntPtr.Zero &&
                (!hasOuter || bounds.Top - outer.Top < 20 * target.dpiScale);
            Win.RECT buttons;
            if (hasOuter && Win.DwmGetWindowAttribute(hwnd, 5 /* DWMWA_CAPTION_BUTTON_BOUNDS */, out buttons, 16) == 0 &&
                buttons.Right > buttons.Left && buttons.Bottom > buttons.Top)
                target.captionButtons = Rectangle.FromLTRB(outer.Left + buttons.Left - bounds.Left, outer.Top + buttons.Top - bounds.Top,
                    outer.Left + buttons.Right - bounds.Left, outer.Top + buttons.Bottom - bounds.Top);
            return target.StillForeground() ? target : null;
        }

        private static string StableClass(string cls)
        {
            if (cls.StartsWith("WindowsForms", StringComparison.Ordinal))
            {
                int runtimeSuffix = cls.IndexOf(".app.", StringComparison.Ordinal);
                if (runtimeSuffix >= 0) return cls.Substring(0, runtimeSuffix);
            }
            if (cls.StartsWith("HwndWrapper[", StringComparison.Ordinal)) return "HwndWrapper";
            return cls;
        }

        private static string ProcessPath(int pid)
        {
            IntPtr process = Win.OpenProcess(0x1000 /* PROCESS_QUERY_LIMITED_INFORMATION */, false, pid);
            if (process == IntPtr.Zero) return null;
            try
            {
                int count = 1024;
                StringBuilder path = new StringBuilder(count);
                if (Win.QueryFullProcessImageName(process, 0, path, ref count)) return path.ToString();
                if (Marshal.GetLastWin32Error() != 122) return null;
                count = 32768;
                path = new StringBuilder(count);
                return Win.QueryFullProcessImageName(process, 0, path, ref count) ? path.ToString() : null;
            }
            finally { Win.CloseHandle(process); }
        }

        private static bool ReadBounds(IntPtr hwnd, out Rectangle bounds)
        {
            bounds = Rectangle.Empty;
            Win.RECT client;
            if (!Win.GetClientRect(hwnd, out client)) return false;
            Win.POINT a = new Win.POINT(client.Left, client.Top);
            Win.POINT b = new Win.POINT(client.Right, client.Bottom);
            if (!Win.ClientToScreen(hwnd, ref a) || !Win.ClientToScreen(hwnd, ref b)) return false;
            bounds = Rectangle.FromLTRB(Math.Min(a.X, b.X), Math.Min(a.Y, b.Y), Math.Max(a.X, b.X), Math.Max(a.Y, b.Y));
            return bounds.Width > 0 && bounds.Height > 0;
        }

        public bool StillForeground()
        {
            int pid;
            Rectangle bounds;
            return Handle != IntPtr.Zero && Win.GetForegroundWindow() == Handle && Win.IsWindowVisible(Handle) &&
                Win.IsWindowEnabled(Handle) && !Win.IsIconic(Handle) && Win.GetWindowThreadProcessId(Handle, out pid) != 0 &&
                pid == ProcessId && ReadBounds(Handle, out bounds) && bounds == Bounds;
        }

        private bool IsTargetChild(IntPtr hwnd)
        {
            int pid;
            if (hwnd == IntPtr.Zero || Win.GetWindowThreadProcessId(Handle, out pid) == 0 || pid != ProcessId) return false;
            // A WebView's renderer child can have a different PID. An owned or overlapping
            // top-level window is never a true WS_CHILD descendant of this exact foreground root.
            return hwnd == Handle || (Win.IsChild(Handle, hwnd) && Win.GetAncestor(hwnd, 2 /* GA_ROOT */) == Handle);
        }

        private IntPtr WindowAt(Point screen)
        {
            if (!Bounds.Contains(screen)) return IntPtr.Zero;
            IntPtr child = Win.WindowFromPoint(new Win.POINT(screen.X, screen.Y));
            return IsTargetChild(child) ? child : IntPtr.Zero;
        }

        public bool OwnsPoint(Point screen) { return WindowAt(screen) != IntPtr.Zero; }

        public bool IsUnsafeClose(Point client)
        {
            if (client.X < 0 || client.Y < 0 || client.X >= Bounds.Width || client.Y >= Bounds.Height) return true;
            return captionButtons.Contains(client) || (protectCaptionCorner && client.Y < Math.Ceiling(40 * dpiScale) &&
                client.X >= Bounds.Width - Math.Ceiling(145 * dpiScale));
        }

        public Bitmap Capture()
        {
            if (!StillForeground()) return null;
            Bitmap image = null;
            try
            {
                // Capture one virtual-screen section per physical monitor. Off-screen gaps stay black.
                image = new Bitmap(Bounds.Width, Bounds.Height, PixelFormat.Format32bppRgb);
                using (Graphics graphics = Graphics.FromImage(image))
                {
                    graphics.Clear(Color.Black);
                    IntPtr source = Win.GetDC(IntPtr.Zero);
                    if (source == IntPtr.Zero) return null;
                    try
                    {
                        IntPtr dest = graphics.GetHdc();
                        try
                        {
                            bool visible = false;
                            foreach (Screen monitor in Screen.AllScreens)
                            {
                                Rectangle section = Rectangle.Intersect(Bounds, monitor.Bounds);
                                if (section.Width <= 0 || section.Height <= 0) continue;
                                visible = true;
                                // SRCCOPY | CAPTUREBLT includes visible layered popup surfaces.
                                if (!Win.BitBlt(dest, section.X - Bounds.X, section.Y - Bounds.Y, section.Width,
                                    section.Height, source, section.X, section.Y, 0x40CC0020)) return null;
                            }
                            if (!visible) return null;
                        }
                        finally { graphics.ReleaseHdc(dest); }
                    }
                    finally { Win.ReleaseDC(IntPtr.Zero, source); }
                }
                if (!StillForeground()) return null;
                Bitmap result = image;
                image = null;
                return result;
            }
            catch (ExternalException) { return null; }
            finally { if (image != null) image.Dispose(); }
        }

        public static PixelFrame Pixels(Bitmap image)
        {
            if (image == null) throw new ArgumentNullException("image");
            int width = image.Width, height = image.Height, rowBytes = checked(width * 4);
            byte[] bytes = new byte[checked(height * rowBytes)];
            PixelFormat format = image.PixelFormat == PixelFormat.Format32bppRgb ? PixelFormat.Format32bppRgb : PixelFormat.Format32bppArgb;
            BitmapData data = image.LockBits(new Rectangle(0, 0, width, height), ImageLockMode.ReadOnly, format);
            try
            {
                if (data.Stride == rowBytes) Marshal.Copy(data.Scan0, bytes, 0, bytes.Length);
                else
                    for (int y = 0; y < height; y++)
                        Marshal.Copy(IntPtr.Add(data.Scan0, y * data.Stride), bytes, y * rowBytes, rowBytes);
            }
            finally { image.UnlockBits(data); }
            return new PixelFrame(width, height, bytes);
        }

        private static bool LastInputTime(out uint time)
        {
            Win.LASTINPUT input = new Win.LASTINPUT();
            input.Size = (uint)Marshal.SizeOf(typeof(Win.LASTINPUT));
            bool read = Win.GetLastInputInfo(ref input);
            time = input.Time;
            return read;
        }

        private static bool UserIsBusy(IntPtr expectedCapture, uint minimumIdle = 250)
        {
            foreach (int key in HeldKeys) if (Win.GetAsyncKeyState(key) < 0) return true;
            Win.GUIINFO gui = new Win.GUIINFO();
            gui.Size = (uint)Marshal.SizeOf(typeof(Win.GUIINFO));
            if (!Win.GetGUIThreadInfo(0, ref gui) || (gui.Capture != IntPtr.Zero && gui.Capture != expectedCapture) ||
                (gui.Flags & 0x1e) != 0) return true;
            uint last;
            return !LastInputTime(out last) || unchecked((uint)Environment.TickCount - last) < minimumIdle;
        }

        private static bool PackedPoint(Point point, out IntPtr packed)
        {
            packed = IntPtr.Zero;
            if (point.X < Int16.MinValue || point.Y < Int16.MinValue || point.X > Int16.MaxValue || point.Y > Int16.MaxValue)
                return false;
            packed = new IntPtr(unchecked(((point.Y & 0xffff) << 16) | (point.X & 0xffff)));
            return true;
        }

        private static bool Send(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam, out IntPtr result)
        {
            return Win.SendMessageTimeout(hwnd, msg, wparam, lparam, 0x23 /* BLOCK | ABORTIFHUNG | ERRORONEXIT */,
                180, out result) != IntPtr.Zero;
        }

        // A manually constructed mouse message must contain coordinates in the receiving
        // HWND's DPI space, including when the target is a bitmap-scaled legacy program.
        private static bool MessagePoint(IntPtr hwnd, Point screen, bool clientRelative, out IntPtr packed)
        {
            packed = IntPtr.Zero;
            Win.POINT logical = new Win.POINT(screen.X, screen.Y);
            if (!Win.PhysicalToLogicalPointForPerMonitorDPI(hwnd, ref logical)) return false;
            if (!clientRelative) return PackedPoint(new Point(logical.X, logical.Y), out packed);
            IntPtr previous = IntPtr.Zero;
            try
            {
                try
                {
                    previous = Win.SetThreadDpiAwarenessContext(Win.GetWindowDpiAwarenessContext(hwnd));
                    if (previous == IntPtr.Zero) return false;
                }
                catch (EntryPointNotFoundException)
                {
                    // Early Windows 10 has no mixed-mode awareness API. A strict identity
                    // transform allows ordinary same-DPI windows to continue working.
                    if (logical.X != screen.X || logical.Y != screen.Y) return false;
                }
                Win.MapWindowPoints(IntPtr.Zero, hwnd, ref logical, 1);
                Win.RECT rectangle;
                return Win.GetClientRect(hwnd, out rectangle) && logical.X >= rectangle.Left && logical.X < rectangle.Right &&
                    logical.Y >= rectangle.Top && logical.Y < rectangle.Bottom && PackedPoint(new Point(logical.X, logical.Y), out packed);
            }
            finally { if (previous != IntPtr.Zero) Win.SetThreadDpiAwarenessContext(previous); }
        }

        private static bool ClientHit(IntPtr hwnd, Point screen)
        {
            IntPtr position, result;
            return MessagePoint(hwnd, screen, false, out position) &&
                Send(hwnd, 0x84 /* WM_NCHITTEST */, IntPtr.Zero, position, out result) && result == new IntPtr(1 /* HTCLIENT */);
        }

        private bool Ready(Point anchor, Point close, out IntPtr receiver)
        {
            receiver = IntPtr.Zero;
            if (!StillForeground() || UserIsBusy(IntPtr.Zero) || !OwnsPoint(anchor)) return false;
            receiver = WindowAt(close);
            return receiver != IntPtr.Zero && Win.IsWindowEnabled(receiver) && ClientHit(Handle, close) &&
                (receiver == Handle || ClientHit(receiver, close));
        }

        private bool SameSurface(Point anchor, Point close, IntPtr receiver, IntPtr allowedCapture, uint idle)
        {
            return StillForeground() && !UserIsBusy(allowedCapture, idle) && OwnsPoint(anchor) &&
                WindowAt(close) == receiver && Win.IsWindowEnabled(receiver);
        }

        private enum UiaResult { Visual, Invoke, Changed, Protected }

        private static bool SmallCommand(ControlType type)
        {
            return type == ControlType.Button || type == ControlType.Hyperlink || type == ControlType.SplitButton ||
                type == ControlType.CheckBox || type == ControlType.RadioButton || type == ControlType.MenuItem ||
                type == ControlType.ComboBox || type == ControlType.Edit;
        }

        // A virtual Invoke must belong to the same local popup group as the trained marker.
        // If a provider only exposes a single app canvas, use the window's ordinary hit handling.
        private UiaResult InspectAction(Point anchor, Point close, out InvokePattern invoke, out AutomationElement initialHit)
        {
            invoke = null;
            initialHit = null;
            try
            {
                UiaPoint p = new UiaPoint(close.X, close.Y);
                UiaPoint a = new UiaPoint(anchor.X, anchor.Y);
                initialHit = AutomationElement.FromPoint(p);
                if (initialHit == null) return UiaResult.Visual;
                List<AutomationElement> groups = new List<AutomationElement>();
                bool sawCommand = false, reachedTarget = false, hostedProvider = false;
                AutomationElement command = null;
                AutomationElement node = initialHit;
                for (int depth = 0; node != null && depth < 32; depth++)
                {
                    AutomationElement.AutomationElementInformation info = node.Current;
                    bool root = info.NativeWindowHandle == unchecked((int)Handle.ToInt64());
                    if (info.NativeWindowHandle != 0 && !root)
                    {
                        IntPtr native = IntPtr.Size == 4 ? new IntPtr(info.NativeWindowHandle) :
                            new IntPtr((long)(uint)info.NativeWindowHandle);
                        if (!IsTargetChild(native)) return depth == 0 ? UiaResult.Protected : UiaResult.Visual;
                    }
                    if (info.ProcessId != ProcessId) hostedProvider = true;
                    ControlType type = info.ControlType;
                    if (type == ControlType.TitleBar) return UiaResult.Protected;
                    UiaRect box = info.BoundingRectangle;
                    if (!sawCommand && SmallCommand(type))
                    {
                        sawCommand = true;
                        if (!info.IsEnabled || info.IsOffscreen || !box.Contains(p)) return UiaResult.Protected;
                        string label = (info.Name ?? "").Replace("&", "").Trim();
                        bool known = DismissLabels.Contains(label) || (label.Length == 0 && DismissIds.Contains(info.AutomationId ?? ""));
                        if (!known && (label.Length != 0 || (type != ControlType.Button && type != ControlType.Hyperlink)))
                            return UiaResult.Protected;
                        if (known && (type == ControlType.Button || type == ControlType.Hyperlink) &&
                            box.Width <= 280 * dpiScale && box.Height <= 100 * dpiScale) command = node;
                    }
                    else if (command != null && box.Contains(p) && box.Contains(a) &&
                        (root ? Win.GetWindow(Handle, 4) != IntPtr.Zero :
                         box.Width * box.Height <= Bounds.Width * (double)Bounds.Height * 0.92))
                        groups.Add(node);
                    if (root) { reachedTarget = true; break; }
                    node = TreeWalker.RawViewWalker.GetParent(node);
                }
                if (hostedProvider || command == null || !reachedTarget || groups.Count == 0) return UiaResult.Visual;
                node = AutomationElement.FromPoint(a);
                for (int depth = 0; node != null && depth < 32; depth++)
                {
                    AutomationElement.AutomationElementInformation info = node.Current;
                    if (info.ProcessId != ProcessId || info.ControlType == ControlType.TitleBar) break;
                    foreach (AutomationElement group in groups)
                    {
                        if (!group.Equals(node)) continue;
                        object pattern;
                        if (!command.TryGetCurrentPattern(InvokePattern.Pattern, out pattern)) return UiaResult.Visual;
                        invoke = pattern as InvokePattern;
                        return invoke == null ? UiaResult.Visual : UiaResult.Invoke;
                    }
                    if (info.NativeWindowHandle == unchecked((int)Handle.ToInt64())) break;
                    node = TreeWalker.RawViewWalker.GetParent(node);
                }
            }
            catch (ElementNotAvailableException) { return UiaResult.Changed; }
            catch (UnauthorizedAccessException) { return UiaResult.Protected; }
            catch (ExternalException) { return UiaResult.Visual; }
            catch (InvalidOperationException) { return UiaResult.Changed; }
            return UiaResult.Visual;
        }

        // True means we issued one action; the caller observes disappearance independently.
        public bool TryDismiss(Point clientAnchor, Point clientClose, Func<bool> confirmVisual, out string method)
        {
            return TryDismiss(clientAnchor, clientClose, confirmVisual, confirmVisual, out method);
        }

        public bool TryDismiss(Point clientAnchor, Point clientClose, Func<bool> confirmVisual,
            Func<bool> confirmAfterPress, out string method)
        {
            method = "窗口或鼠标状态已变化";
            if (confirmVisual == null || confirmAfterPress == null || IsUnsafeClose(clientClose) || clientAnchor == clientClose) return false;
            Point anchor = new Point(Bounds.Left + clientAnchor.X, Bounds.Top + clientAnchor.Y);
            Point close = new Point(Bounds.Left + clientClose.X, Bounds.Top + clientClose.Y);
            IntPtr receiver;
            if (!Ready(anchor, close, out receiver)) return false;
            InvokePattern invoke;
            AutomationElement hit;
            UiaResult action = InspectAction(anchor, close, out invoke, out hit);
            if (action == UiaResult.Protected) { method = "当前位置属于其他控件或窗口标题栏"; return false; }
            if (action == UiaResult.Changed) return false;

            if (action == UiaResult.Invoke)
            {
                try
                {
                    if (!hit.Equals(AutomationElement.FromPoint(new UiaPoint(close.X, close.Y)))) return false;
                }
                catch (ElementNotAvailableException) { return false; }
                catch (InvalidOperationException) { return false; }
                catch (ExternalException) { return false; }
            }
            IntPtr checkedReceiver;
            if (!Ready(anchor, close, out checkedReceiver) || receiver != checkedReceiver || !confirmVisual() ||
                !SameSurface(anchor, close, receiver, IntPtr.Zero, 0)) return false;
            if (action == UiaResult.Invoke)
            {
                method = "已调用关闭按钮";
                try { invoke.Invoke(); }
                catch (ElementNotAvailableException) { method = "已尝试调用关闭按钮"; }
                catch (InvalidOperationException) { method = "已尝试调用关闭按钮"; }
                catch (ExternalException) { method = "已尝试调用关闭按钮"; }
                return true;
            }

            IntPtr packed, result;
            if (!MessagePoint(receiver, close, true, out packed)) return false;

            // Both messages are addressed to this specific HWND; the user's pointer never moves.
            if (!Send(receiver, 0x0201 /* WM_LBUTTONDOWN */, new IntPtr(1), packed, out result))
            {
                if (Marshal.GetLastWin32Error() == 5) { method = "目标程序的权限级别阻止了点击"; return false; }
                CancelMouse(receiver);
                method = "已尝试定点点击";
                return true;
            }
            // Some surfaces dismiss on press. Do not deliver the matching release to newly
            // exposed content. A pressed button may change colour, so recheck the marker.
            bool released = false;
            try
            {
                IntPtr releasePoint;
                if (SameSurface(anchor, close, receiver, receiver, 0) && confirmAfterPress() &&
                    SameSurface(anchor, close, receiver, receiver, 0) &&
                    MessagePoint(receiver, close, true, out releasePoint) && releasePoint == packed)
                    released = Send(receiver, 0x0202 /* WM_LBUTTONUP */, IntPtr.Zero, packed, out result);
            }
            catch (Exception err)
            {
                // A press was already delivered. Keep the episode latched even if a
                // capture provider failed while checking whether a release was appropriate.
                method = "按下后无法复核画面。 " + err.Message;
                return true;
            }
            finally { if (!released) CancelMouse(receiver); }
            method = released ? "已向关闭位置发送点击" : "按下后界面改变，已结束本次操作";
            return true;
        }

        private static bool CursorSample(out Point point, out uint lastInput)
        {
            Win.POINT native;
            bool read = Win.GetPhysicalCursorPos(out native);
            point = new Point(native.X, native.Y);
            return LastInputTime(out lastInput) && read;
        }

        private static bool PointerUnchanged(Point expected, uint expectedInput)
        {
            Point current;
            uint time;
            return CursorSample(out current, out time) && current == expected && time == expectedInput;
        }

        // Some window systems report a pointer command a few milliseconds after its API
        // returns, using the processing tick. Admit only the expected number of receipts
        // during this short dispatch interval. Freeze the resulting baseline thereafter.
        private static bool AcknowledgePointerInput(Point expected, uint previous, uint dispatchTick,
            bool buttonPair, out uint baseline)
        {
            const int receiptWindowMs = 18;
            baseline = previous;
            int changes = 0;
            Stopwatch elapsed = Stopwatch.StartNew();
            do
            {
                Point position;
                uint input;
                if (!CursorSample(out position, out input) || position != expected) return false;
                foreach (int key in HeldKeys)
                    if ((!buttonPair || key != 1) && Win.GetAsyncKeyState(key) < 0) return false;
                if (input != baseline)
                {
                    // A positioning command can be reported immediately and then stamped
                    // again when the native window system acknowledges that very move.
                    // A second closely spaced receipt also covers the queued down/up pair.
                    if (unchecked(input - dispatchTick) > receiptWindowMs || ++changes > 2 ||
                        (changes == 2 && unchecked(input - baseline) > 8)) return false;
                    baseline = input;
                }
                if (elapsed.ElapsedMilliseconds >= receiptWindowMs) break;
                Thread.Sleep(1);
            } while (true);
            return true;
        }

        private static Win.INPUT MouseButton(uint flags, uint time)
        {
            Win.INPUT input = new Win.INPUT();
            input.Mouse.Flags = flags;
            input.Mouse.Time = time;
            return input;
        }

        // This path is selected only by a per-rule opt-in. Keep the real pointer untouched
        // until the user is idle and a second complete image independently matches.
        public bool TryPointerDismiss(Point clientAnchor, Point clientClose, Func<bool> confirmVisual,
            Func<bool> confirmHover, out string method)
        {
            method = "窗口或鼠标状态已变化";
            if (confirmVisual == null || confirmHover == null || IsUnsafeClose(clientClose) || clientAnchor == clientClose) return false;
            Point anchor = new Point(Bounds.Left + clientAnchor.X, Bounds.Top + clientAnchor.Y);
            Point close = new Point(Bounds.Left + clientClose.X, Bounds.Top + clientClose.Y);
            IntPtr receiver;
            if (!Ready(anchor, close, out receiver) || UserIsBusy(IntPtr.Zero, 1000)) return false;
            InvokePattern unused;
            AutomationElement rawBefore, rawAfter;
            UiaResult before = InspectAction(anchor, close, out unused, out rawBefore);
            if (before == UiaResult.Protected) { method = "当前位置属于其他控件或窗口标题栏"; return false; }
            if (before == UiaResult.Changed) return false;
            Point original;
            uint previousInput;
            if (!CursorSample(out original, out previousInput) || !confirmVisual() ||
                !SameSurface(anchor, close, receiver, IntPtr.Zero, 1000) || !PointerUnchanged(original, previousInput)) return false;

            bool moved = original != close;
            uint placedInput = previousInput;
            if (moved)
            {
                uint moveTick = unchecked((uint)Environment.TickCount);
                if (!Win.SetPhysicalCursorPos(close.X, close.Y) ||
                    !AcknowledgePointerInput(close, previousInput, moveTick, false, out placedInput)) return false;
            }
            uint restoreInput = placedInput;
            bool sentClick = false, canRestore = moved;
            try
            {
                // Allow the application to paint its hover state before deciding to click.
                if (moved) Thread.Sleep(90);
                if (!PointerUnchanged(close, placedInput) || !SameSurface(anchor, close, receiver, IntPtr.Zero, 0) ||
                    !ClientHit(Handle, close) || (receiver != Handle && !ClientHit(receiver, close))) return false;
                UiaResult after = InspectAction(anchor, close, out unused, out rawAfter);
                if (after == UiaResult.Protected) { method = "悬停后出现了其他控件"; return false; }
                if (after == UiaResult.Changed || !Object.Equals(rawBefore, rawAfter)) return false;
                // The same marker, offset and close glyph must survive hovering. A newly
                // revealed menu or action at that position cannot borrow the original match.
                if (!confirmHover()) { method = "悬停后关闭图案或提示已变化"; return false; }
                if (!SameSurface(anchor, close, receiver, IntPtr.Zero, 0) || !PointerUnchanged(close, placedInput)) return false;

                uint stamp = unchecked((uint)Environment.TickCount);
                if (stamp == 0) stamp = 1;
                Win.INPUT up = MouseButton(0x0004 /* LEFTUP */, stamp);
                Win.INPUT[] pair = { MouseButton(0x0002 /* LEFTDOWN */, stamp), up };
                int size = Marshal.SizeOf(typeof(Win.INPUT));
                // SendInput inserts this pair serially without interleaving hardware input.
                uint sent = Win.SendInput(2, pair, size);
                if (sent == 0) { method = "Windows 未接受兼容点击"; return false; }
                sentClick = true;
                if (sent == 1)
                {
                    // Never repeat down. Cancel this target's pressed state before balancing
                    // the global button if Windows accepted only the first event.
                    CancelMouse(receiver);
                    if (Win.SendInput(1, new Win.INPUT[] { up }, size) == 0)
                    {
                        method = "Windows 只接受了按下事件，未确认释放";
                        return true;
                    }
                    method = "已取消不完整的兼容点击";
                }
                else method = "已发送兼容鼠标点击";
                if (moved)
                    canRestore = AcknowledgePointerInput(close, placedInput, stamp, true, out restoreInput);
                return true;
            }
            finally
            {
                // A physical move, wheel/keyboard activity, a drag or a foreground switch
                // means the user now owns the pointer. The receipt interval has ended.
                // Controls may consult GetCursorPos while processing the queued mouse-up.
                if (canRestore && sentClick) Thread.Sleep(75);
                if (canRestore && StillForeground() && !UserIsBusy(IntPtr.Zero, 0) && PointerUnchanged(close, restoreInput))
                    Win.SetPhysicalCursorPos(original.X, original.Y);
            }
        }

        private void CancelMouse(IntPtr receiver)
        {
            IntPtr ignored;
            if (IsTargetChild(receiver)) Send(receiver, 0x001F /* WM_CANCELMODE */, IntPtr.Zero, IntPtr.Zero, out ignored);
        }

        private static class Win
        {
            [StructLayout(LayoutKind.Sequential)] internal struct POINT
            {
                internal int X, Y;
                internal POINT(int x, int y) { X = x; Y = y; }
            }
            [StructLayout(LayoutKind.Sequential)] internal struct RECT { internal int Left, Top, Right, Bottom; }
            [StructLayout(LayoutKind.Sequential)] internal struct LASTINPUT { internal uint Size, Time; }
            // MOUSEINPUT is the largest member of the native INPUT union on x86 and x64.
            [StructLayout(LayoutKind.Sequential)] internal struct INPUT { internal uint Type; internal MOUSEINPUT Mouse; }
            [StructLayout(LayoutKind.Sequential)] internal struct MOUSEINPUT
            {
                internal int Dx, Dy;
                internal uint Data, Flags, Time;
                internal UIntPtr Extra;
            }
            [StructLayout(LayoutKind.Sequential)] internal struct GUIINFO
            {
                internal uint Size, Flags;
                internal IntPtr Active, Focus, Capture, MenuOwner, MoveSize, Caret;
                internal RECT CaretRect;
            }
            [DllImport("kernel32")] internal static extern int GetCurrentProcessId();
            [DllImport("kernel32", SetLastError = true)] internal static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
            [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
            internal static extern bool QueryFullProcessImageName(IntPtr process, uint flags, StringBuilder path, ref int size);
            [DllImport("kernel32")] internal static extern bool CloseHandle(IntPtr handle);
            [DllImport("user32")] internal static extern IntPtr GetForegroundWindow();
            [DllImport("user32")] internal static extern IntPtr GetDesktopWindow();
            [DllImport("user32")] internal static extern IntPtr GetShellWindow();
            [DllImport("user32")] internal static extern IntPtr GetWindow(IntPtr hwnd, uint command);
            [DllImport("user32")] internal static extern bool IsWindowVisible(IntPtr hwnd);
            [DllImport("user32")] internal static extern bool IsChild(IntPtr parent, IntPtr child);
            [DllImport("user32")] internal static extern bool IsWindowEnabled(IntPtr hwnd);
            [DllImport("user32")] internal static extern bool IsIconic(IntPtr hwnd);
            [DllImport("user32")] internal static extern uint GetWindowThreadProcessId(IntPtr hwnd, out int pid);
            [DllImport("user32", CharSet = CharSet.Unicode)] internal static extern int GetClassName(IntPtr hwnd, StringBuilder name, int count);
            [DllImport("user32")] internal static extern bool GetClientRect(IntPtr hwnd, out RECT rect);
            [DllImport("user32")] internal static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
            [DllImport("user32")] internal static extern bool ClientToScreen(IntPtr hwnd, ref POINT point);
            [DllImport("user32")] internal static extern int MapWindowPoints(IntPtr from, IntPtr to, ref POINT point, uint count);
            [DllImport("user32")] internal static extern bool PhysicalToLogicalPointForPerMonitorDPI(IntPtr hwnd, ref POINT point);
            [DllImport("user32")] internal static extern IntPtr GetWindowDpiAwarenessContext(IntPtr hwnd);
            [DllImport("user32")] internal static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
            [DllImport("user32")] internal static extern uint GetDpiForWindow(IntPtr hwnd);
            [DllImport("dwmapi")] internal static extern int DwmGetWindowAttribute(IntPtr hwnd, uint attribute, out RECT value, uint bytes);
            [DllImport("user32")] internal static extern IntPtr GetAncestor(IntPtr hwnd, uint flag);
            [DllImport("user32")] internal static extern IntPtr WindowFromPoint(POINT point);
            [DllImport("user32")] internal static extern short GetAsyncKeyState(int key);
            [DllImport("user32")] internal static extern bool GetGUIThreadInfo(uint thread, ref GUIINFO info);
            [DllImport("user32")] internal static extern bool GetLastInputInfo(ref LASTINPUT info);
            [DllImport("user32")] internal static extern bool GetPhysicalCursorPos(out POINT point);
            [DllImport("user32")] internal static extern bool SetPhysicalCursorPos(int x, int y);
            [DllImport("user32", SetLastError = true)] internal static extern uint SendInput(uint count, [In] INPUT[] events, int size);
            [DllImport("user32")] internal static extern IntPtr GetDC(IntPtr hwnd);
            [DllImport("user32")] internal static extern int ReleaseDC(IntPtr hwnd, IntPtr dc);
            [DllImport("gdi32")] internal static extern bool BitBlt(IntPtr dest, int x, int y, int w, int h, IntPtr source, int sx, int sy, uint operation);
            [DllImport("user32", EntryPoint = "SendMessageTimeoutW", ExactSpelling = true, SetLastError = true)]
            internal static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam, uint flags, uint timeout, out IntPtr result);
        }
    }
}
