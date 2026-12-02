using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Windows.Forms;

namespace PopupQuiet
{
    internal sealed class CaptureEditor : Form
    {
        private readonly TargetWindow target;
        private readonly Bitmap frame;
        private readonly PreviewCanvas preview;
        private readonly Label instruction;
        private readonly TextBox name = new TextBox();
        private readonly Button save;
        public PopupRule Result { get; private set; }

        public CaptureEditor(TargetWindow target, Bitmap frame)
        {
            this.target = target;
            this.frame = frame;
            Theme.SetForm(this, "截图学习 · QuietDesk", new Size(930, 660));
            FormBorderStyle = FormBorderStyle.Sizable;
            MinimumSize = new Size(640, 450);
            Rectangle screen = Screen.FromPoint(new Point(target.Bounds.Left + target.Bounds.Width / 2,
                target.Bounds.Top + target.Bounds.Height / 2)).WorkingArea;
            Size = new Size(Math.Min(Width, screen.Width), Math.Min(Height, screen.Height));
            StartPosition = FormStartPosition.Manual;
            Location = new Point(screen.Left + (screen.Width - Width) / 2, screen.Top + (screen.Height - Height) / 2);
            TableLayoutPanel layout = new TableLayoutPanel();
            layout.Dock = DockStyle.Fill;
            layout.Padding = new Padding(18, 15, 18, 14);
            layout.RowCount = 5;
            layout.ColumnCount = 1;
            layout.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            layout.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            layout.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
            layout.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            layout.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            Controls.Add(layout);
            instruction = Theme.Label("", 12, true);
            layout.Controls.Add(instruction, 0, 0);
            Label help = Theme.Label("选择固定文字或图案，例如「开通超级会员」。滚轮可放大，按住右键可移动截图。", 9, false);
            help.MaximumSize = new Size(830, 0);
            layout.Controls.Add(help, 0, 1);
            preview = new PreviewCanvas(frame);
            preview.SelectionChanged += delegate { RefreshStep(); };
            layout.Controls.Add(preview, 0, 2);

            FlowLayoutPanel field = Theme.Row();
            field.Padding = new Padding(0, 8, 0, 4);
            Label nameLabel = Theme.Label("规则名称", 9, true);
            nameLabel.Anchor = AnchorStyles.Left;
            nameLabel.Margin = new Padding(0, 3, 10, 3);
            field.Controls.Add(nameLabel);
            name.Width = 295;
            name.MaxLength = 70;
            name.AccessibleName = "规则名称";
            name.BackColor = Theme.Card;
            name.ForeColor = Theme.Ink;
            name.BorderStyle = BorderStyle.FixedSingle;
            name.Text = (Path.GetFileName(target.ExePath).Equals("VisualWorker.exe", StringComparison.OrdinalIgnoreCase) ?
                "练习窗口" : Path.GetFileNameWithoutExtension(target.ExePath)) + " · 会员提示";
            name.TextChanged += delegate { RefreshStep(); };
            field.Controls.Add(name);
            layout.Controls.Add(field, 0, 3);

            TableLayoutPanel bottom = new TableLayoutPanel();
            bottom.Dock = DockStyle.Fill;
            bottom.AutoSize = true;
            bottom.ColumnCount = 2;
            bottom.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
            bottom.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            bottom.Margin = Padding.Empty;
            FlowLayoutPanel left = Theme.Row();
            Button reset = Theme.Button("重新框选", false);
            reset.Click += delegate { preview.ResetSelection(); };
            left.Controls.Add(reset);
            Button fit = Theme.Button("适应窗口", false);
            fit.Click += delegate { preview.Fit(); };
            left.Controls.Add(fit);
            bottom.Controls.Add(left, 0, 0);
            FlowLayoutPanel right = Theme.Row();
            Button cancel = Theme.Button("取消", false);
            cancel.DialogResult = DialogResult.Cancel;
            right.Controls.Add(cancel);
            save = Theme.Button("保存规则", true);
            save.Click += delegate { SaveRule(); };
            right.Controls.Add(save);
            bottom.Controls.Add(right, 1, 0);
            layout.Controls.Add(bottom, 0, 4);
            CancelButton = cancel;
            Shown += delegate { preview.Focus(); };
            RefreshStep();
        }

        private void RefreshStep()
        {
            if (save == null) return;
            instruction.Text = !preview.HasAnchor ? "第一步　拖框圈住这条推广独有的一小段文字或图案" :
                !preview.HasClose ? "第二步　点一下这条推广的「×」或「暂时不用」" :
                "已选好　确认十字标在关闭按钮上，再保存规则";
            save.Enabled = preview.HasAnchor && preview.HasClose && !String.IsNullOrWhiteSpace(name.Text);
        }

        private void SaveRule()
        {
            if (!preview.HasAnchor || !preview.HasClose || String.IsNullOrWhiteSpace(name.Text)) return;
            if (target.IsUnsafeClose(preview.ClosePoint))
            {
                MessageBox.Show(this, "选中的位置可能是主窗口的关闭键。请点推广卡片自己的关闭按钮。", "重新选择", MessageBoxButtons.OK, MessageBoxIcon.Information);
                return;
            }
            try
            {
                PixelFrame pixels = TargetWindow.Pixels(frame);
                VisualSignature signature = VisualMatcher.Learn(pixels, preview.AnchorArea, preview.ClosePoint);
                Result = new PopupRule { Id = Guid.NewGuid().ToString("N"), Name = name.Text.Trim(), ExePath = target.ExePath,
                    WindowClass = target.WindowClass, Signature = signature };
                DialogResult = DialogResult.OK;
            }
            catch (ArgumentException e)
            {
                MessageBox.Show(this, e.Message, "调整取样", MessageBoxButtons.OK, MessageBoxIcon.Information);
            }
        }
    }

    internal sealed class PreviewCanvas : Control
    {
        private readonly Bitmap image;
        private float zoom = 1;
        private PointF origin;
        private bool dragging, panning;
        private Point start, panStart;
        private PointF panOrigin;
        public Rectangle AnchorArea { get; private set; }
        public Point ClosePoint { get; private set; }
        public bool HasAnchor { get; private set; }
        public bool HasClose { get; private set; }
        public event EventHandler SelectionChanged;

        public PreviewCanvas(Bitmap image)
        {
            this.image = image;
            SetStyle(ControlStyles.OptimizedDoubleBuffer | ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint |
                ControlStyles.ResizeRedraw | ControlStyles.Selectable, true);
            Dock = DockStyle.Fill;
            Margin = new Padding(0, 5, 0, 2);
            BackColor = Theme.Stage;
            Cursor = Cursors.Cross;
            TabStop = true;
            AccessibleName = "提示取样截图";
        }

        private float FitScale { get { return Math.Max(0.001f, Math.Min((float)ClientSize.Width / image.Width, (float)ClientSize.Height / image.Height)); } }
        private float ScaleFactor { get { return FitScale * zoom; } }

        public void Fit()
        {
            zoom = 1;
            ClampOrigin();
            Invalidate();
        }

        private void ClampOrigin()
        {
            float w = image.Width * ScaleFactor, h = image.Height * ScaleFactor;
            origin.X = w <= Width ? (Width - w) / 2 : Math.Min(0, Math.Max(Width - w, origin.X));
            origin.Y = h <= Height ? (Height - h) / 2 : Math.Min(0, Math.Max(Height - h, origin.Y));
        }

        protected override void OnResize(EventArgs e)
        {
            base.OnResize(e);
            if (image != null) Fit();
        }

        public void ResetSelection()
        {
            HasAnchor = HasClose = dragging = false;
            AnchorArea = Rectangle.Empty;
            Changed();
        }

        private void Changed()
        {
            Invalidate();
            if (SelectionChanged != null) SelectionChanged(this, EventArgs.Empty);
        }

        private Point Pixel(Point view)
        {
            return new Point((int)Math.Floor((view.X - origin.X) / ScaleFactor),
                (int)Math.Floor((view.Y - origin.Y) / ScaleFactor));
        }

        private Rectangle DragRect(Point p)
        {
            p.X = Math.Max(0, Math.Min(image.Width - 1, p.X));
            p.Y = Math.Max(0, Math.Min(image.Height - 1, p.Y));
            return Rectangle.FromLTRB(Math.Min(start.X, p.X), Math.Min(start.Y, p.Y),
                Math.Max(start.X, p.X) + 1, Math.Max(start.Y, p.Y) + 1);
        }

        protected override void OnMouseDown(MouseEventArgs e)
        {
            base.OnMouseDown(e);
            Focus();
            if (e.Button == MouseButtons.Right)
            {
                panning = true; panStart = e.Location; panOrigin = origin; Capture = true; return;
            }
            if (e.Button != MouseButtons.Left) return;
            Point p = Pixel(e.Location);
            if (p.X < 0 || p.Y < 0 || p.X >= image.Width || p.Y >= image.Height) return;
            if (HasAnchor) { ClosePoint = p; HasClose = true; Changed(); return; }
            start = p; dragging = true; Capture = true; AnchorArea = DragRect(p); Invalidate();
        }

        protected override void OnMouseMove(MouseEventArgs e)
        {
            base.OnMouseMove(e);
            if (panning)
            {
                origin = new PointF(panOrigin.X + e.X - panStart.X, panOrigin.Y + e.Y - panStart.Y);
                ClampOrigin(); Invalidate();
            }
            else if (dragging) { AnchorArea = DragRect(Pixel(e.Location)); Invalidate(); }
        }

        protected override void OnMouseUp(MouseEventArgs e)
        {
            base.OnMouseUp(e);
            if (panning && e.Button == MouseButtons.Right) { panning = false; Capture = false; }
            if (!dragging || e.Button != MouseButtons.Left) return;
            AnchorArea = DragRect(Pixel(e.Location));
            HasAnchor = AnchorArea.Width >= 12 && AnchorArea.Height >= 8;
            dragging = false; Capture = false; Changed();
        }

        protected override void OnMouseWheel(MouseEventArgs e)
        {
            base.OnMouseWheel(e);
            if (dragging || panning) return;
            float oldScale = ScaleFactor;
            zoom = Math.Max(1, Math.Min(Math.Max(5, 3 / FitScale), zoom * (e.Delta > 0 ? 1.35f : 1 / 1.35f)));
            float ratio = ScaleFactor / oldScale;
            origin = new PointF(e.X - (e.X - origin.X) * ratio, e.Y - (e.Y - origin.Y) * ratio);
            ClampOrigin(); Invalidate();
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            base.OnPaint(e);
            float s = ScaleFactor;
            RectangleF canvas = new RectangleF(origin.X, origin.Y, image.Width * s, image.Height * s);
            e.Graphics.InterpolationMode = s >= 1 ? InterpolationMode.NearestNeighbor : InterpolationMode.HighQualityBilinear;
            e.Graphics.PixelOffsetMode = PixelOffsetMode.Half;
            e.Graphics.DrawImage(image, canvas, new RectangleF(0, 0, image.Width, image.Height), GraphicsUnit.Pixel);
            if (HasAnchor || dragging)
            {
                RectangleF r = new RectangleF(origin.X + AnchorArea.X * s, origin.Y + AnchorArea.Y * s,
                    AnchorArea.Width * s, AnchorArea.Height * s);
                using (SolidBrush fill = new SolidBrush(Color.FromArgb(44, 10, 132, 255))) e.Graphics.FillRectangle(fill, r);
                using (Pen edge = new Pen(Color.FromArgb(9, 42, 78), 4)) e.Graphics.DrawRectangle(edge, r.X, r.Y, r.Width, r.Height);
                using (Pen edge = new Pen(Color.FromArgb(96, 181, 255), 2)) e.Graphics.DrawRectangle(edge, r.X, r.Y, r.Width, r.Height);
            }
            if (HasClose)
            {
                float x = origin.X + (ClosePoint.X + 0.5f) * s, y = origin.Y + (ClosePoint.Y + 0.5f) * s;
                foreach (Color c in new Color[] { Color.FromArgb(50, 37, 20), Color.FromArgb(255, 203, 97) })
                using (Pen p = new Pen(c, c.R < 100 ? 4 : 2))
                {
                    e.Graphics.DrawEllipse(p, x - 8, y - 8, 16, 16);
                    e.Graphics.DrawLine(p, x - 12, y, x + 12, y);
                    e.Graphics.DrawLine(p, x, y - 12, x, y + 12);
                }
            }
        }
    }
}
