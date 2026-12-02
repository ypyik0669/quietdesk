using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Windows.Forms;

[assembly: AssemblyTitle("QuietDesk 截图组件")]
[assembly: AssemblyProduct("QuietDesk")]
[assembly: AssemblyDescription("识别并关闭你选过的软件内提示")]
[assembly: AssemblyVersion("1.1.0.0")]
[assembly: AssemblyFileVersion("1.1.0.0")]
[assembly: System.Runtime.Versioning.TargetFramework(".NETFramework,Version=v4.8", FrameworkDisplayName=".NET Framework 4.8")]

namespace PopupQuiet
{
    internal static class Program
    {
        [STAThread]
        private static void Main(string[] args)
        {
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            if (args.Length == 1 && args[0] == "--demo")
            {
                Application.Run(new DemoForm());
                return;
            }
            if (args.Length == 2 && args[0] == "--demo" && args[1] == "--owned")
            {
                DemoForm.RunForOwner();
                return;
            }
            if (args.Length == 2 && args[0] == "--worker")
            {
                using (var service = new WorkerWindow(args[1]))
                {
                    service.Start();
                    Application.Run();
                }
            }
        }
    }

    internal static class Theme
    {
        public static readonly Color Ink = Color.FromArgb(245, 245, 247);
        public static readonly Color Muted = Color.FromArgb(184, 185, 193);
        public static readonly Color Accent = Color.FromArgb(10, 132, 255);
        public static readonly Color Paper = Color.FromArgb(39, 41, 47);
        public static readonly Color Card = Color.FromArgb(53, 55, 61);
        public static readonly Color Stage = Color.FromArgb(20, 22, 28);
        public static readonly Color Line = Color.FromArgb(79, 81, 90);
        private static readonly string FontName = FindFont();
        [DllImport("dwmapi.dll")]
        private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attribute, ref int value, int size);

        private static string FindFont()
        {
            foreach (var name in new[] { "Microsoft YaHei UI", "Microsoft YaHei", "DengXian", "Noto Sans CJK SC", "WenQuanYi Micro Hei" })
            {
                try
                {
                    using (var family = new FontFamily(name))
                        if (String.Equals(family.GetName(1033), name, StringComparison.OrdinalIgnoreCase)) return name;
                }
                catch (ArgumentException) { }
            }
            return SystemFonts.MessageBoxFont.Name;
        }

        public static Font TextFont(float size, FontStyle style)
        {
            return new Font(FontName, size, style, GraphicsUnit.Point);
        }

        public static void SetForm(Form form, string title, Size client)
        {
            form.AutoScaleDimensions = new SizeF(96, 96);
            form.AutoScaleMode = AutoScaleMode.Dpi;
            form.Text = title;
            form.Font = TextFont(9, FontStyle.Regular);
            form.BackColor = Paper;
            form.ForeColor = Ink;
            form.ClientSize = client;
            form.StartPosition = FormStartPosition.CenterScreen;
            form.Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath) ?? SystemIcons.Application;
            form.HandleCreated += delegate
            {
                if (Environment.OSVersion.Platform != PlatformID.Win32NT) return;
                int dark = 1;
                try { if (DwmSetWindowAttribute(form.Handle, 20, ref dark, 4) != 0) DwmSetWindowAttribute(form.Handle, 19, ref dark, 4); }
                catch (DllNotFoundException) { }
                catch (EntryPointNotFoundException) { }
            };
        }

        public static Button Button(string text, bool primary)
        {
            Button b = new RoundedButton(primary);
            b.Text = text;
            b.AutoSize = true;
            b.AutoSizeMode = AutoSizeMode.GrowAndShrink;
            b.Margin = new Padding(0, 3, 8, 3);
            b.Padding = new Padding(10, 4, 10, 4);
            b.FlatStyle = FlatStyle.Flat;
            b.FlatAppearance.BorderColor = primary ? Accent : Line;
            b.BackColor = primary ? Accent : Card;
            b.ForeColor = Ink;
            b.UseVisualStyleBackColor = false;
            b.Cursor = Cursors.Hand;
            return b;
        }

        private sealed class RoundedButton : Button
        {
            private readonly bool primary;
            private bool hover, pressed;
            public RoundedButton(bool primary) { this.primary = primary; DoubleBuffered = true; }
            protected override void OnMouseEnter(EventArgs e) { base.OnMouseEnter(e); hover = true; Invalidate(); }
            protected override void OnMouseLeave(EventArgs e) { base.OnMouseLeave(e); hover = false; pressed = false; Invalidate(); }
            protected override void OnMouseDown(MouseEventArgs e) { base.OnMouseDown(e); pressed = true; Invalidate(); }
            protected override void OnMouseUp(MouseEventArgs e) { base.OnMouseUp(e); pressed = false; Invalidate(); }
            protected override void OnPaint(PaintEventArgs e)
            {
                e.Graphics.Clear(Parent != null ? Parent.BackColor : Paper);
                e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
                float d = Math.Min(Math.Max(8, e.Graphics.DpiX / 96f * 14), Math.Min(Width - 2, Height - 2));
                if (d < 2) return;
                float w = Width - 1.5f, h = Height - 1.5f;
                using (var path = new GraphicsPath())
                {
                    path.AddArc(.75f, .75f, d, d, 180, 90); path.AddArc(w - d, .75f, d, d, 270, 90);
                    path.AddArc(w - d, h - d, d, d, 0, 90); path.AddArc(.75f, h - d, d, d, 90, 90); path.CloseFigure();
                    Color fill = !Enabled ? Card : pressed ? Color.FromArgb(48, 69, 94) :
                        primary ? (hover ? Color.FromArgb(44, 145, 255) : Accent) : (hover ? Color.FromArgb(74, 76, 85) : Card);
                    using (var brush = new SolidBrush(fill)) e.Graphics.FillPath(brush, path);
                    using (var pen = new Pen(Focused && ShowFocusCues ? Color.White : primary && Enabled ? Color.FromArgb(75, 153, 240) : Line))
                        e.Graphics.DrawPath(pen, path);
                }
                TextRenderer.DrawText(e.Graphics, Text, Font, ClientRectangle, Enabled ? Ink : Color.FromArgb(154, 156, 164),
                    TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter | TextFormatFlags.NoPadding);
            }
        }

        public static Label Label(string text, float size, bool bold)
        {
            Label l = new Label();
            l.Text = text;
            l.AutoSize = true;
            l.Font = TextFont(size, bold ? FontStyle.Bold : FontStyle.Regular);
            l.ForeColor = bold ? Ink : Muted;
            l.Margin = new Padding(0, 2, 0, 4);
            return l;
        }

        public static FlowLayoutPanel Row()
        {
            FlowLayoutPanel flow = new FlowLayoutPanel();
            flow.Dock = DockStyle.Fill;
            flow.AutoSize = true;
            flow.AutoSizeMode = AutoSizeMode.GrowAndShrink;
            flow.WrapContents = false;
            flow.Margin = Padding.Empty;
            return flow;
        }
    }
}
