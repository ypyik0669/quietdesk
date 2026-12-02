using System;
using System.Collections.Concurrent;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Forms;

namespace PopupQuiet
{
    // This window is invisible. Its message queue owns hotkeys, storage and the capture editor.
    internal sealed class WorkerWindow : Form
    {
        private const int SampleKey = 0x51a1;
        private readonly string directory;
        private readonly RuleStore store;
        private readonly Mutex legacyMutex = new Mutex(false, @"Local\PopupQuiet.Desktop.1");
        private readonly PopupMonitor monitor = new PopupMonitor();
        private readonly System.Windows.Forms.Timer countdown = new System.Windows.Forms.Timer();
        private readonly BlockingCollection<Request> requests = new BlockingCollection<Request>(32);
        private Settings settings;
        private bool ownsMutex, waiting, hotkey;
        private CaptureEditor editor;
        private Process demo;
        private string status = "";
        private int epoch, closing, scanningProvider;
        private long? previousRevision;
        private bool previousDryRun;
        private int previousEpoch, monitorVersion;

        private sealed class Request { public WorkerCommand Command; public int Epoch; public string Error; }

        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool RegisterHotKey(IntPtr hwnd, int id, uint modifiers, uint key);
        [DllImport("user32.dll")]
        private static extern bool UnregisterHotKey(IntPtr hwnd, int id);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern int GetWindowText(IntPtr hwnd, StringBuilder caption, int count);
        [DllImport("kernel32.dll")]
        private static extern IntPtr GetStdHandle(int which);
        [DllImport("kernel32.dll")]
        private static extern bool SetHandleInformation(IntPtr handle, uint mask, uint flags);

        public WorkerWindow(string directory)
        {
            this.directory = Path.GetFullPath(directory);
            store = new RuleStore(this.directory);
            ShowInTaskbar = false;
            countdown.Interval = 5000;
            countdown.Tick += delegate { TakeSample(); };
        }

        public void Start()
        {
            // Creating the HWND on the STA lets the pipe marshal GUI work before the first form opens.
            IntPtr handle = Handle;
            if (Environment.OSVersion.Platform == PlatformID.Win32NT)
            {
                // The practice process has no IPC role and must not keep these handles open.
                foreach (int which in new[] { -10, -11, -12 })
                {
                    IntPtr pipe = GetStdHandle(which);
                    if (pipe != IntPtr.Zero && pipe != new IntPtr(-1)) SetHandleInformation(pipe, 1, 0);
                }
            }
            var read = new Thread(ReadCommands) { IsBackground = true, Name = "QuietDesk pipe input" };
            var dispatch = new Thread(ProcessCommands) { IsBackground = true, Name = "QuietDesk visual scan" };
            dispatch.SetApartmentState(ApartmentState.MTA);
            dispatch.Start();
            read.Start();
        }

        private bool TryLoad()
        {
            if (!ownsMutex)
            {
                try { ownsMutex = legacyMutex.WaitOne(0); }
                catch (AbandonedMutexException) { ownsMutex = true; }
                if (!ownsMutex) { status = "请先从托盘退出旧版轻关，以便接管截图规则。"; return false; }
            }
            if (settings != null) return true;
            bool existing = File.Exists(Path.Combine(directory, "rules.xml")) || File.Exists(Path.Combine(directory, "rules.xml.bak"));
            string note;
            Settings loaded = store.Load(out note);
            if (!existing)
            {
                string legacy = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "PopupQuiet");
                Settings imported = new RuleStore(legacy).Load(out note, false);
                if (imported.Rules.Count > 0)
                {
                    if (!imported.Monitoring) foreach (PopupRule rule in imported.Rules) rule.Enabled = false;
                    loaded.Rules.AddRange(imported.Rules);
                    note = "已导入旧版轻关的 " + imported.Rules.Count + " 条截图规则。";
                }
                store.Save(loaded);
            }
            settings = loaded;
            status = note ?? "";
            return true;
        }

        private void ReadCommands()
        {
            try
            {
                using (var reader = new StreamReader(Console.OpenStandardInput(), new UTF8Encoding(false, true)))
                {
                    string line;
                    while ((line = reader.ReadLine()) != null && Volatile.Read(ref closing) == 0)
                    {
                        var request = new Request();
                        try
                        {
                            request.Command = WorkerCommand.Parse(line);
                            string op = request.Command.Op;
                            if (op == "barrier" || op == "learn" || op == "cancel" || op == "set" || op == "delete")
                                Interlocked.Increment(ref epoch);
                        }
                        catch (Exception e) { request.Error = e.Message; }
                        request.Epoch = Volatile.Read(ref epoch);
                        requests.Add(request);
                    }
                }
            }
            catch (IOException) { }
            catch (DecoderFallbackException) { }
            finally
            {
                // EOF invalidates an in-flight click even if a target provider is slow.
                Interlocked.Exchange(ref closing, 1);
                Interlocked.Increment(ref epoch);
                requests.CompleteAdding();
                try
                {
                    BeginInvoke((Action)delegate
                    {
                        CancelLearning();
                        if (Volatile.Read(ref scanningProvider) != 0) Shutdown();
                    });
                }
                catch (InvalidOperationException) { }
            }
        }

        private void ProcessCommands()
        {
            try
            {
                using (var writer = new StreamWriter(Console.OpenStandardOutput(), new UTF8Encoding(false)) { AutoFlush = true })
                {
                    foreach (var request in requests.GetConsumingEnumerable())
                    {
                        WorkerReply result;
                        try
                        {
                            if (request.Error != null) result = WorkerReply.Failure(request.Error);
                            else if (Volatile.Read(ref closing) != 0 && request.Command.Op != "state")
                                result = request.Command.Op == "scan" ? WorkerReply.NoAction(false) : WorkerReply.Failure("控制端已关闭。");
                            else if (request.Command.Op == "scan") result = Scan(request.Command, request.Epoch);
                            else result = (WorkerReply)Invoke(new Func<WorkerReply>(delegate { return ControlRequest(request.Command); }));
                        }
                        catch (Exception e) { result = WorkerReply.Failure(e.GetBaseException().Message); }
                        writer.WriteLine(result.ToJson());
                    }
                }
            }
            catch (IOException) { }
            finally
            {
                Interlocked.Exchange(ref closing, 1);
                Interlocked.Increment(ref epoch);
                try { BeginInvoke((Action)Shutdown); } catch (InvalidOperationException) { }
            }
        }

        private WorkerReply Scan(WorkerCommand command, int requestedEpoch)
        {
            if (!command.Hwnd.HasValue || command.Hwnd.Value <= 0 || !command.DryRun.HasValue || !command.Revision.HasValue)
                return WorkerReply.Failure("缺少目标窗口、试运行状态或规则版本。");
            bool probe = command.Probe == true, dryRun = command.DryRun.Value;
            if (probe && !dryRun) return WorkerReply.Failure("检查提示是否存在时必须启用只读模式。");
            Func<bool> permit = delegate { return requestedEpoch == Volatile.Read(ref epoch) && Volatile.Read(ref closing) == 0; };
            if (!permit()) return WorkerReply.NoAction(false);
            var rules = (PopupRule[])Invoke(new Func<PopupRule[]>(delegate
            {
                return TryLoad() && !waiting && editor == null ? settings.Rules.Where(r => r.Enabled).ToArray() : new PopupRule[0];
            }));
            if (!probe && (previousRevision != command.Revision || previousEpoch != requestedEpoch || previousDryRun != dryRun))
            {
                previousRevision = command.Revision; previousEpoch = requestedEpoch; previousDryRun = dryRun;
                monitorVersion++;
            }
            bool matched, frameChecked;
            ScanResult hit;
            Interlocked.Exchange(ref scanningProvider, 1);
            try { hit = monitor.Scan(rules, monitorVersion, permit, new IntPtr(command.Hwnd.Value), dryRun, probe, out matched, out frameChecked); }
            finally { Interlocked.Exchange(ref scanningProvider, 0); }
            if (hit == null) return WorkerReply.NoAction(matched, frameChecked);
            PopupRule rule = rules.First(r => r.Id == hit.RuleId);
            return new WorkerReply {
                Matched = matched, FrameChecked = frameChecked, Outcome = hit.Observed ? "observed" : hit.Issued ? "attempted" : "notice",
                RuleId = rule.Id, Name = rule.Name, ProcessName = RuleSummary.ExecutableName(rule.ExePath), Message = hit.Message
            };
        }

        private WorkerReply ControlRequest(WorkerCommand command)
        {
            bool available = TryLoad();
            if (command.Op == "state")
                return new WorkerReply { Available = available, Learning = waiting || editor != null, Message = status,
                    Rules = available ? settings.Rules.Select(RuleSummary.From).ToArray() : new RuleSummary[0] };
            if (command.Op == "barrier") return new WorkerReply();
            if (!available) return WorkerReply.Failure(status);
            switch (command.Op)
            {
                case "learn": return Arm(command.Mode);
                case "cancel":
                    CancelLearning(); status = "已取消截图学习。"; break;
                case "demo":
                    demo = DemoForm.OpenPractice(demo);
                    break;
                case "set": case "delete": return EditRule(command);
                default: return WorkerReply.Failure("未知操作。");
            }
            return new WorkerReply();
        }

        private WorkerReply EditRule(WorkerCommand command)
        {
            int index = settings.Rules.FindIndex(r => r.Id == command.Id);
            if (index < 0) return WorkerReply.Failure("找不到这条截图规则。");
            PopupRule rule = settings.Rules[index];
            bool oldEnabled = rule.Enabled, oldPointer = rule.UsePointerClick;
            if (command.Op == "delete") settings.Rules.RemoveAt(index);
            else
            {
                if (!command.Enabled.HasValue && !command.Pointer.HasValue) return WorkerReply.Failure("缺少要修改的规则选项。");
                if (command.Enabled.HasValue) rule.Enabled = command.Enabled.Value;
                if (command.Pointer.HasValue) rule.UsePointerClick = command.Pointer.Value;
            }
            try { store.Save(settings); }
            catch
            {
                if (command.Op == "delete") settings.Rules.Insert(index, rule);
                else { rule.Enabled = oldEnabled; rule.UsePointerClick = oldPointer; }
                throw;
            }
            return new WorkerReply();
        }

        private WorkerReply Arm(string mode)
        {
            if (waiting || editor != null) return WorkerReply.Failure("已有截图学习正在进行。");
            if (mode != "timer" && mode != "hotkey") return WorkerReply.Failure("未知取样方式。");
            if (mode == "hotkey")
            {
                hotkey = RegisterHotKey(Handle, SampleKey, 0x4003, (uint)Keys.F8);
                if (!hotkey) return WorkerReply.Failure("快捷键被占用。可以使用 5 秒倒计时取样。");
            }
            else countdown.Start();
            waiting = true;
            status = mode == "timer" ? "请在 5 秒内切回目标软件，把鼠标移开关闭按钮。" :
                "切回目标软件，把鼠标移开关闭按钮，按 Ctrl + Alt + F8 取样。";
            return new WorkerReply { Message = status };
        }

        private void ReleaseCaptureMode()
        {
            countdown.Stop();
            if (hotkey) { UnregisterHotKey(Handle, SampleKey); hotkey = false; }
            waiting = false;
        }

        private void CancelLearning()
        {
            ReleaseCaptureMode();
            if (editor != null) { editor.DialogResult = DialogResult.Cancel; editor.Close(); }
        }

        private void TakeSample()
        {
            if (!waiting || Volatile.Read(ref closing) != 0) return;
            ReleaseCaptureMode();
            try
            {
                TargetWindow target = TargetWindow.Foreground();
                if (target == null) { status = "未获取到窗口。请切回目标软件后重新取样。"; return; }
                string process = Path.GetFileNameWithoutExtension(target.ExePath);
                if (process.Equals("msedge", StringComparison.OrdinalIgnoreCase) || process.Equals("chrome", StringComparison.OrdinalIgnoreCase))
                {
                    var caption = new StringBuilder(280);
                    GetWindowText(target.Handle, caption, caption.Capacity);
                    if (caption.ToString().StartsWith("QuietDesk", StringComparison.OrdinalIgnoreCase))
                    { status = "取样时仍在控制面板。请先切到出现会员提示的软件。"; return; }
                }
                using (Bitmap capture = target.Capture())
                {
                    if (capture == null) { status = "窗口画面已变化，请重新取样。"; return; }
                    using (var form = new CaptureEditor(target, capture))
                    {
                        editor = form;
                        status = "正在截图上选择推广标记和关闭按钮。";
                        form.TopMost = true;
                        form.Shown += delegate { form.Activate(); form.TopMost = false; };
                        if (form.ShowDialog() == DialogResult.OK && Volatile.Read(ref closing) == 0)
                        {
                            settings.Rules.Add(form.Result);
                            try { store.Save(settings); }
                            catch { settings.Rules.Remove(form.Result); throw; }
                            status = "已保存截图规则「" + form.Result.Name + "」。";
                        }
                        else status = "已取消截图学习。";
                    }
                }
            }
            catch (Exception e) { status = "取样未完成。 " + e.GetBaseException().Message; }
            finally { editor = null; Interlocked.Increment(ref epoch); }
        }

        protected override void WndProc(ref Message m)
        {
            if (m.Msg == 0x0312 && m.WParam.ToInt32() == SampleKey && waiting) { BeginInvoke((Action)TakeSample); return; }
            base.WndProc(ref m);
        }

        private bool shutdown;
        private void Shutdown()
        {
            if (shutdown) return;
            shutdown = true;
            CancelLearning();
            if (demo != null)
            {
                DemoForm.ClosePractice(demo);
            }
            countdown.Dispose();
            if (ownsMutex) legacyMutex.ReleaseMutex();
            legacyMutex.Dispose();
            Application.ExitThread();
        }
    }
}
