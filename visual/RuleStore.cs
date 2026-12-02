using System;
using System.Collections.Generic;
using System.IO;
using System.Xml;
using System.Xml.Serialization;

namespace PopupQuiet
{
    public sealed class PopupRule
    {
        public string Id;
        public string Name;
        public string ExePath;
        public string WindowClass;
        public bool Enabled = true;
        public bool UsePointerClick;
        public VisualSignature Signature;
    }

    [XmlRoot("PopupQuiet")]
    public sealed class Settings
    {
        public bool Monitoring = true;
        public List<PopupRule> Rules = new List<PopupRule>();
    }

    internal sealed class RuleStore
    {
        private readonly string path;
        private readonly XmlSerializer serializer = new XmlSerializer(typeof(Settings));
        private bool keepBackupOnNextSave;

        public RuleStore(string directory)
        {
            path = Path.Combine(directory, "rules.xml");
        }

        public Settings Load(out string notice)
        {
            return Load(out notice, true);
        }

        // An import can read and validate a previous installation without writing there.
        public Settings Load(out string notice, bool preserveUnreadable)
        {
            notice = null;
            if (!File.Exists(path) && !File.Exists(path + ".bak")) return new Settings();
            foreach (string candidate in new string[] { path, path + ".bak" })
            {
                if (!File.Exists(candidate)) continue;
                try
                {
                    XmlReaderSettings readerSettings = new XmlReaderSettings();
                    readerSettings.DtdProcessing = DtdProcessing.Prohibit;
                    readerSettings.XmlResolver = null;
                    readerSettings.MaxCharactersInDocument = 64L * 1024 * 1024;
                    Settings data;
                    using (XmlReader reader = XmlReader.Create(candidate, readerSettings))
                        data = (Settings)serializer.Deserialize(reader);
                    if (data.Rules == null) data.Rules = new List<PopupRule>();
                    HashSet<string> ids = new HashSet<string>(StringComparer.Ordinal);
                    int skipped = data.Rules.RemoveAll(delegate(PopupRule rule)
                    {
                        Guid id;
                        return rule == null || !Guid.TryParse(rule.Id, out id) ||
                            String.IsNullOrWhiteSpace(rule.Name) || String.IsNullOrWhiteSpace(rule.ExePath) ||
                            String.IsNullOrWhiteSpace(rule.WindowClass) || !VisualMatcher.IsValid(rule.Signature) ||
                            !ids.Add(rule.Id);
                    });
                    if (candidate != path)
                    {
                        if (preserveUnreadable) PreserveUnreadableFile();
                        keepBackupOnNextSave = true;
                        notice = "已从上一次备份恢复规则。";
                    }
                    if (skipped > 0) notice = "有 " + skipped + " 条规则无法读取，其他规则已载入。";
                    return data;
                }
                catch (Exception ex)
                {
                    if (!(ex is IOException || ex is UnauthorizedAccessException || ex is InvalidOperationException ||
                        ex is XmlException || ex is System.Security.SecurityException)) throw;
                }
            }
            if (preserveUnreadable) PreserveUnreadableFile();
            notice = "规则文件无法读取。本次从空列表启动，可在本地数据目录查看原文件。";
            return new Settings();
        }

        private void PreserveUnreadableFile()
        {
            if (!File.Exists(path)) return;
            string copy = path + ".unreadable-" + DateTime.UtcNow.ToString("yyyyMMddHHmmssfff");
            try { File.Copy(path, copy, false); }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
        }

        public void Save(Settings data)
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path));
            string temp = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
            try
            {
                using (FileStream stream = new FileStream(temp, FileMode.CreateNew, FileAccess.Write, FileShare.None))
                {
                    serializer.Serialize(stream, data);
                    stream.Flush(true);
                }
                if (File.Exists(path)) File.Replace(temp, path, keepBackupOnNextSave ? null : path + ".bak", true);
                else File.Move(temp, path);
                keepBackupOnNextSave = false;
            }
            finally { if (File.Exists(temp)) File.Delete(temp); }
        }
    }
}
