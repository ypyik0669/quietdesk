using System;
using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;

namespace PopupQuiet
{
    internal sealed class DemoForm : Form
    {
        private readonly DemoSurface surface;
        [DllImport("user32.dll")]
        private static extern bool SetForegroundWindow(IntPtr hwnd);
        [DllImport("user32.dll")]
        private static extern bool IsIconic(IntPtr hwnd);
        [DllImport("user32.dll")]
        private static extern bool ShowWindowAsync(IntPtr hwnd, int command);

        public static Process OpenPractice(Process existing)
        {
            if (existing != null && !existing.HasExited)
            {
                try
                {
                    existing.Refresh();
                    existing.StandardInput.WriteLine("show-offer");
                    existing.StandardInput.Flush();
                    IntPtr hwnd = existing.MainWindowHandle;
                    if (hwnd != IntPtr.Zero && Environment.OSVersion.Platform == PlatformID.Win32NT)
                    {
                        if (IsIconic(hwnd)) ShowWindowAsync(hwnd, 9 /* SW_RESTORE */);
                        SetForegroundWindow(hwnd);
                    }
                    return existing;
                }
                catch (IOException) { }
                catch (InvalidOperationException) { if (!existing.HasExited) throw; }
            }
            var next = Process.Start(new ProcessStartInfo(Application.ExecutablePath, "--demo --owned")
                { UseShellExecute = false, CreateNoWindow = true, RedirectStandardInput = true });
            if (existing != null) ClosePractice(existing);
            return next;
        }

        public static void ClosePractice(Process practice)
        {
            try { practice.StandardInput.Close(); }
            catch (IOException) { }
            catch (InvalidOperationException) { }
            try { if (!practice.HasExited) practice.CloseMainWindow(); }
            catch (InvalidOperationException) { }
            catch (Win32Exception) { }
            practice.Dispose();
        }

        public static void RunForOwner()
        {
            using (var form = new DemoForm())
            {
                IntPtr handle = form.Handle;
                // Only this instance's worker owns the write end. Windows closes it
                // on worker exit, including a crash or a disconnected parent.
                var watch = new Thread(delegate()
                {
                    try
                    {
                        using (var input = new StreamReader(Console.OpenStandardInput()))
                        {
                            string command;
                            while ((command = input.ReadLine()) != null)
                                if (command == "show-offer")
                                    form.BeginInvoke((Action)delegate { form.surface.ShowCard(true); form.Activate(); });
                        }
                    }
                    catch (IOException) { }
                    catch (InvalidOperationException) { }
                    try { form.BeginInvoke((Action)form.Close); } catch (InvalidOperationException) { }
                }) { IsBackground = true, Name = "QuietDesk practice owner" };
                watch.Start();
                Application.Run(form);
            }
        }

        public DemoForm()
        {
            Theme.SetForm(this, "练习窗口 · QuietDesk", new Size(720, 480));
            MinimumSize = new Size(570, 405);
            StartPosition = FormStartPosition.CenterScreen;
            TableLayoutPanel body = new TableLayoutPanel();
            body.Dock = DockStyle.Fill; body.Padding = new Padding(16);
            body.ColumnCount = 1; body.RowCount = 3;
            body.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            body.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            body.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
            Controls.Add(body);
            body.Controls.Add(Theme.Label("练习窗口", 16, true), 0, 0);
            surface = new DemoSurface();
            FlowLayoutPanel bar = Theme.Row();
            bar.Padding = new Padding(0, 2, 0, 8);
            Button promotion = Theme.Button("显示会员提示", false);
            promotion.Click += delegate { surface.ShowCard(true); };
            Button ordinary = Theme.Button("显示普通提示", false);
            ordinary.Click += delegate { surface.ShowCard(false); };
            bar.Controls.Add(promotion); bar.Controls.Add(ordinary);
            body.Controls.Add(bar, 0, 1);
            body.Controls.Add(surface, 0, 2);
        }
    }

    internal sealed class DemoSurface : Control
    {
        private bool shown = true, isPromotion = true, pressed;
        private float dpi = 1;

        public DemoSurface()
        {
            Dock = DockStyle.Fill;
            Margin = Padding.Empty;
            BackColor = Theme.Stage;
            AccessibleName = "练习文件列表";
            SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer |
                ControlStyles.ResizeRedraw, true);
        }

        public void ShowCard(bool promotion)
        {
            isPromotion = promotion; shown = true; pressed = false; Invalidate();
        }

        private RectangleF Card()
        {
            return new RectangleF((Width / dpi - 314) / 2, (Height / dpi - 172) / 2, 314, 172);
        }

        private static RectangleF Cross(RectangleF card)
        {
            return new RectangleF(card.Right - 34, card.Top + 11, 23, 23);
        }

        private static RectangleF DismissButton(RectangleF card)
        {
            return new RectangleF(card.Left + 24, card.Bottom - 51, 106, 31);
        }

        private static void TextAt(Graphics g, string text, float size, FontStyle style, Color color, float x, float y)
        {
            using (Font font = new Font("Microsoft YaHei UI", size, style, GraphicsUnit.Pixel))
            using (SolidBrush brush = new SolidBrush(color))
                g.DrawString(text, font, brush, x, y, StringFormat.GenericTypographic);
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            base.OnPaint(e);
            Graphics g = e.Graphics;
            dpi = Math.Max(1, g.DpiX / 96f);
            g.ScaleTransform(dpi, dpi);
            g.SmoothingMode = SmoothingMode.AntiAlias;
            float width = Width / dpi, height = Height / dpi;
            TextAt(g, "我的文件", 19, FontStyle.Bold, Theme.Ink, 22, 20);
            string[] names = { "旅行照片", "会议记录", "周末计划.txt" };
            for (int i = 0; i < names.Length; i++)
            {
                float y = 77 + i * 44;
                using (SolidBrush brush = new SolidBrush(Color.FromArgb(51, 82, 115)))
                    g.FillRectangle(brush, 25, y, 20, 16);
                TextAt(g, names[i], 14, FontStyle.Regular, Theme.Muted, 58, y - 1);
                using (Pen border = new Pen(Theme.Line)) g.DrawLine(border, 22, y + 28, width - 22, y + 28);
            }
            if (!shown) return;
            using (SolidBrush veil = new SolidBrush(Color.FromArgb(128, 12, 13, 18))) g.FillRectangle(veil, 0, 0, width, height);
            RectangleF card = Card(), cross = Cross(card), button = DismissButton(card);
            using (SolidBrush shadow = new SolidBrush(Color.FromArgb(42, 18, 34, 33)))
                g.FillRectangle(shadow, card.X + 2, card.Y + 4, card.Width, card.Height);
            using (SolidBrush fill = new SolidBrush(Theme.Card)) g.FillRectangle(fill, card);
            using (SolidBrush stripe = new SolidBrush(Theme.Accent)) g.FillRectangle(stripe, card.X, card.Y, card.Width, 4);
            TextAt(g, isPromotion ? "开通超级会员" : "文件同步完成", 23, FontStyle.Bold, Theme.Ink, card.X + 24, card.Y + 34);
            TextAt(g, isPromotion ? "升级会员可获得更多存储空间。" : "所选文件已经同步到此设备。", 14, FontStyle.Regular, Theme.Muted, card.X + 25, card.Y + 80);
            using (SolidBrush fill = new SolidBrush(Color.FromArgb(61, 78, 101))) g.FillRectangle(fill, button);
            TextAt(g, isPromotion ? "暂时不用" : "我知道了", 14, FontStyle.Regular, Theme.Ink, button.X + 22, button.Y + 6);
            using (Pen p = new Pen(Theme.Muted, 2))
            {
                g.DrawLine(p, cross.X + 6, cross.Y + 6, cross.Right - 6, cross.Bottom - 6);
                g.DrawLine(p, cross.Right - 6, cross.Y + 6, cross.X + 6, cross.Bottom - 6);
            }
        }

        private bool InDismissButton(Point p)
        {
            PointF logical = new PointF(p.X / dpi, p.Y / dpi);
            return shown && (Cross(Card()).Contains(logical) || DismissButton(Card()).Contains(logical));
        }

        protected override void OnMouseDown(MouseEventArgs e)
        {
            base.OnMouseDown(e);
            pressed = e.Button == MouseButtons.Left && InDismissButton(e.Location);
        }

        protected override void OnMouseUp(MouseEventArgs e)
        {
            base.OnMouseUp(e);
            if (pressed && e.Button == MouseButtons.Left && InDismissButton(e.Location)) shown = false;
            pressed = false; Invalidate();
        }
    }
}
