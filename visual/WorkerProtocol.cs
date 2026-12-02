using System;
using System.IO;
using System.Runtime.Serialization;
using System.Runtime.Serialization.Json;
using System.Text;

namespace PopupQuiet
{
    [DataContract]
    internal sealed class WorkerCommand
    {
        [DataMember(Name = "op")] public string Op { get; set; }
        [DataMember(Name = "mode")] public string Mode { get; set; }
        [DataMember(Name = "id")] public string Id { get; set; }
        [DataMember(Name = "enabled")] public bool? Enabled { get; set; }
        [DataMember(Name = "pointer")] public bool? Pointer { get; set; }
        [DataMember(Name = "hwnd")] public long? Hwnd { get; set; }
        [DataMember(Name = "dryRun")] public bool? DryRun { get; set; }
        [DataMember(Name = "probe")] public bool? Probe { get; set; }
        [DataMember(Name = "revision")] public long? Revision { get; set; }

        public static WorkerCommand Parse(string line)
        {
            if (line.Length > 16384) throw new ArgumentException("请求过长。");
            var serializer = new DataContractJsonSerializer(typeof(WorkerCommand));
            using (var bytes = new MemoryStream(Encoding.UTF8.GetBytes(line)))
            {
                var value = (WorkerCommand)serializer.ReadObject(bytes);
                if (value == null || String.IsNullOrEmpty(value.Op)) throw new ArgumentException("缺少操作名称。");
                return value;
            }
        }
    }

    [DataContract]
    internal sealed class RuleSummary
    {
        [DataMember(Name = "id")] public string Id;
        [DataMember(Name = "name")] public string Name;
        [DataMember(Name = "appName")] public string AppName;
        [DataMember(Name = "processName")] public string ProcessName;
        [DataMember(Name = "windowClass")] public string WindowClass;
        [DataMember(Name = "enabled")] public bool Enabled;
        [DataMember(Name = "pointer")] public bool Pointer;

        public static string ExecutableName(string path)
        {
            return path.Substring(Math.Max(path.LastIndexOf('/'), path.LastIndexOf('\\')) + 1);
        }

        public static RuleSummary From(PopupRule rule)
        {
            string exe = ExecutableName(rule.ExePath);
            string app = Path.GetFileNameWithoutExtension(exe);
            switch (app.ToLowerInvariant())
            {
                case "baidunetdisk": case "baidunetdiskhost": app = "百度网盘"; break;
                case "wps": case "wpscenter": case "wpscloudsvr": case "ksolaunch": case "wpsnotify": app = "WPS Office"; break;
                case "thunder": case "thunderplatform": case "xlliveupdate": app = "迅雷"; break;
                case "qqmusic": case "qq": case "qqbrowser": app = "腾讯系客户端"; break;
                case "cloudmusic": app = "网易云音乐"; break;
                case "sogoucloud": case "sogouinput": case "sgtool": app = "搜狗输入法"; break;
                case "visualworker": app = "练习窗口"; break;
            }
            return new RuleSummary { Id = rule.Id, Name = rule.Name, AppName = app, ProcessName = exe,
                WindowClass = rule.WindowClass, Enabled = rule.Enabled, Pointer = rule.UsePointerClick };
        }
    }

    [DataContract]
    internal sealed class WorkerReply
    {
        [DataMember(Name = "ok")] public bool Ok = true;
        [DataMember(Name = "error", EmitDefaultValue = false)] public string Error;
        [DataMember(Name = "available", EmitDefaultValue = false)] public bool? Available;
        [DataMember(Name = "learning", EmitDefaultValue = false)] public bool? Learning;
        [DataMember(Name = "message", EmitDefaultValue = false)] public string Message;
        [DataMember(Name = "rules", EmitDefaultValue = false)] public RuleSummary[] Rules;
        [DataMember(Name = "matched", EmitDefaultValue = false)] public bool? Matched;
        [DataMember(Name = "checked", EmitDefaultValue = false)] public bool? FrameChecked;
        [DataMember(Name = "outcome", EmitDefaultValue = false)] public string Outcome;
        [DataMember(Name = "ruleId", EmitDefaultValue = false)] public string RuleId;
        [DataMember(Name = "name", EmitDefaultValue = false)] public string Name;
        [DataMember(Name = "processName", EmitDefaultValue = false)] public string ProcessName;

        public static WorkerReply Failure(string error) { return new WorkerReply { Ok = false, Error = error }; }
        public static WorkerReply NoAction(bool matched, bool frameChecked = false)
        {
            return new WorkerReply { Outcome = "none", Matched = matched, FrameChecked = frameChecked };
        }

        public string ToJson()
        {
            using (var bytes = new MemoryStream())
            {
                new DataContractJsonSerializer(typeof(WorkerReply)).WriteObject(bytes, this);
                return Encoding.UTF8.GetString(bytes.ToArray());
            }
        }
    }
}
