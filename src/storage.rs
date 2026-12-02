use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::Local;

use crate::engine::{normalize_process_name, process_matches, validate_rule, CircuitBreaker};
use crate::model::{
    AppConfig, AuditEvent, AuditOutcome, EngineStatus, InspectorSnapshot, Rule, RulePack,
    RuleSource, Subscription,
};

const BUILTIN_RULES_JSON: &str = include_str!("../rules/builtin_rules.json");
const MAX_AUDIT_LOGS: usize = 300;

pub struct AppState {
    pub data_dir: PathBuf,
    pub config: AppConfig,
    pub builtin_rules: Vec<Rule>,
    pub user_rules: Vec<Rule>,
    pub subscription_rules: HashMap<String, Vec<Rule>>,
    pub audit_logs: VecDeque<AuditEvent>,
    pub next_audit_id: u64,
    pub breaker: CircuitBreaker,
    pub last_snapshot: Option<InspectorSnapshot>,
    pub picker_active: bool,
    pub simulation_mode: bool,
    pub today_key: String,
    pub dismissed_today: u64,
    pub visual_attempts_today: u64,
    pub automatic_attempts_today: u64,
    pub dry_run_today: u64,
    pub safety_skips_today: u64,
}

impl AppState {
    pub fn load(portable_flag: bool, simulation_mode: bool) -> Self {
        Self::load_from(resolve_data_dir(portable_flag), simulation_mode)
    }

    fn load_from(data_dir: PathBuf, simulation_mode: bool) -> Self {
        let _ = fs::create_dir_all(&data_dir);

        let builtin_pack: RulePack = serde_json::from_str(BUILTIN_RULES_JSON)
            .expect("embedded builtin_rules.json must be valid JSON");

        let stored_config: Option<serde_json::Value> = read_json(&data_dir.join("config.json"));
        let migrate_exclusions = stored_config.as_ref().is_some_and(|v| v.get("autoDetect").is_none());
        let config: AppConfig = stored_config.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        let user_rules: Vec<Rule> = read_json(&data_dir.join("user_rules.json")).unwrap_or_default();
        let subscription_rules: HashMap<String, Vec<Rule>> =
            read_json(&data_dir.join("subscriptions_cache.json")).unwrap_or_default();

        let mut state = Self {
            data_dir,
            config,
            builtin_rules: builtin_pack.rules,
            user_rules,
            subscription_rules,
            audit_logs: VecDeque::with_capacity(MAX_AUDIT_LOGS),
            next_audit_id: 1,
            breaker: CircuitBreaker::default(),
            last_snapshot: None,
            picker_active: false,
            simulation_mode,
            today_key: current_day_key(),
            dismissed_today: 0,
            visual_attempts_today: 0,
            automatic_attempts_today: 0,
            dry_run_today: 0,
            safety_skips_today: 0,
        };

        if migrate_exclusions {
            state.preserve_disabled_apps();
        }
        state.save_config();
        state
    }

    // Preserve whole-app pauses made by older versions when enabling first-encounter detection.
    fn preserve_disabled_apps(&mut self) {
        let rules = self.effective_rules();
        for rule in rules.iter().filter(|r| !r.enabled) {
            for process in &rule.match_criteria.process_names {
                if !rules.iter().any(|r| r.enabled && process_matches(&r.match_criteria.process_names, process)) {
                    let _ = self.update_auto_exclusion(process, true);
                }
            }
        }
    }

    pub fn auto_allowed(&self, process: &str) -> bool {
        self.config.enabled && self.config.auto_detect && !process.is_empty()
            && !process_matches(&self.config.auto_excluded_processes, process)
    }

    fn update_auto_exclusion(&mut self, process: &str, exclude: bool) -> Result<(), String> {
        let mut name = normalize_process_name(process);
        if name.is_empty() || name == ".exe" || name.len() > 255 ||
            name.chars().any(|c| c.is_control() || r#"<>:"|?*"#.contains(c)) {
            return Err("请输入应用进程名，例如 BaiduNetdisk.exe".into());
        }
        if !name.ends_with(".exe") { name.push_str(".exe"); }
        self.config.auto_excluded_processes.retain(|entry|
            !process_matches(std::slice::from_ref(entry), &name));
        if exclude { self.config.auto_excluded_processes.push(name); }
        Ok(())
    }

    pub fn set_auto_excluded(&mut self, process: &str, exclude: bool) -> Result<(), String> {
        self.update_auto_exclusion(process, exclude)?;
        self.save_config();
        Ok(())
    }

    pub fn effective_rules(&self) -> Vec<Rule> {
        let mut by_id: HashMap<String, Rule> = HashMap::new();

        for r in &self.builtin_rules {
            let mut cloned = r.clone();
            if self.config.disabled_builtin_rule_ids.contains(&cloned.id) {
                cloned.enabled = false;
            }
            by_id.insert(cloned.id.clone(), cloned);
        }

        for sub in &self.config.subscriptions {
            if !sub.enabled {
                continue;
            }
            if let Some(rules) = self.subscription_rules.get(&sub.id) {
                for r in rules {
                    let mut cloned = r.clone();
                    cloned.source = RuleSource::Subscription {
                        subscription_id: sub.id.clone(),
                        pack_name: sub.name.clone(),
                    };
                    if self.config.disabled_builtin_rule_ids.contains(&cloned.id) {
                        cloned.enabled = false;
                    }
                    by_id.insert(cloned.id.clone(), cloned);
                }
            }
        }

        for r in &self.user_rules {
            by_id.insert(r.id.clone(), r.clone());
        }

        let mut list: Vec<Rule> = by_id.into_values().collect();
        list.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
        list
    }

    pub fn upsert_user_rule(&mut self, mut rule: Rule) -> Result<Rule, String> {
        validate_rule(&rule)?;
        rule.source = RuleSource::User;
        if let Some(existing) = self.user_rules.iter_mut().find(|r| r.id == rule.id) {
            *existing = rule.clone();
        } else {
            self.user_rules.push(rule.clone());
        }
        self.breaker.reset_rule(&rule.id);
        self.save_user_rules();
        Ok(rule)
    }

    pub fn delete_user_rule(&mut self, rule_id: &str) -> bool {
        let before = self.user_rules.len();
        self.user_rules.retain(|r| r.id != rule_id);
        let removed = self.user_rules.len() != before;
        if removed {
            self.breaker.reset_rule(rule_id);
            self.save_user_rules();
        }
        removed
    }

    pub fn set_rule_enabled(&mut self, rule_id: &str, enabled: bool) -> bool {
        if let Some(r) = self.user_rules.iter_mut().find(|r| r.id == rule_id) {
            r.enabled = enabled;
            if enabled {
                self.breaker.reset_rule(rule_id);
            }
            self.save_user_rules();
            return true;
        }

        let exists_elsewhere = self.builtin_rules.iter().any(|r| r.id == rule_id)
            || self
                .subscription_rules
                .values()
                .any(|list| list.iter().any(|r| r.id == rule_id));

        if exists_elsewhere {
            if enabled {
                self.config
                    .disabled_builtin_rule_ids
                    .retain(|id| id != rule_id);
                self.breaker.reset_rule(rule_id);
            } else if !self
                .config
                .disabled_builtin_rule_ids
                .iter()
                .any(|id| id == rule_id)
            {
                self.config
                    .disabled_builtin_rule_ids
                    .push(rule_id.to_string());
            }
            self.save_config();
            return true;
        }

        false
    }

    pub fn set_app_enabled(&mut self, app_name: &str, enabled: bool) -> usize {
        let matching: Vec<Rule> = self
            .effective_rules()
            .into_iter()
            .filter(|r| {
                let name = if r.app_name.trim().is_empty() {
                    "其他"
                } else {
                    r.app_name.trim()
                };
                name == app_name
            })
            .collect();
        let mut changed = 0;
        for rule in matching {
            for process in &rule.match_criteria.process_names {
                let _ = self.update_auto_exclusion(process, !enabled);
            }
            if self.set_rule_enabled(&rule.id, enabled) {
                changed += 1;
            }
        }
        if changed > 0 { self.save_config(); }
        changed
    }

    pub fn import_rule_pack(&mut self, json_text: &str) -> Result<usize, String> {
        let pack: RulePack =
            serde_json::from_str(json_text).map_err(|e| format!("JSON 格式解析失败: {}", e))?;
        let mut count = 0;
        for mut rule in pack.rules {
            validate_rule(&rule)?;
            rule.source = RuleSource::User;
            if let Some(existing) = self.user_rules.iter_mut().find(|r| r.id == rule.id) {
                *existing = rule;
            } else {
                self.user_rules.push(rule);
            }
            count += 1;
        }
        self.save_user_rules();
        Ok(count)
    }

    pub fn export_user_pack(&self) -> RulePack {
        RulePack {
            schema_version: 1,
            pack_id: "quietdesk-user-export".into(),
            pack_name: "QuietDesk 导出规则集".into(),
            description: "可分享给朋友导入或托管到 GitHub Raw 作为订阅源".into(),
            updated_at: Local::now().format("%Y-%m-%d").to_string(),
            rules: self.effective_rules(),
        }
    }

    pub fn apply_subscription_pack(
        &mut self,
        sub_id: &str,
        json_text: &str,
    ) -> Result<usize, String> {
        if !self.config.subscriptions.iter().any(|sub| sub.id == sub_id) {
            return Err("订阅已移除".into());
        }
        let pack: RulePack =
            serde_json::from_str(json_text).map_err(|e| format!("订阅 JSON 格式无效: {}", e))?;
        let mut valid_rules = Vec::new();
        for rule in pack.rules {
            if validate_rule(&rule).is_ok() {
                valid_rules.push(rule);
            }
        }
        let count = valid_rules.len();
        self.subscription_rules
            .insert(sub_id.to_string(), valid_rules);

        if let Some(sub) = self.config.subscriptions.iter_mut().find(|s| s.id == sub_id) {
            sub.rule_count = count;
            sub.last_synced_at = Some(Local::now().format("%Y-%m-%d %H:%M:%S").to_string());
            sub.last_error = None;
            if sub.name.trim().is_empty() && !pack.pack_name.trim().is_empty() {
                sub.name = pack.pack_name;
            }
        }
        self.save_config();
        self.save_subscriptions_cache();
        Ok(count)
    }

    pub fn set_subscription_error(&mut self, sub_id: &str, err: String) {
        if let Some(sub) = self.config.subscriptions.iter_mut().find(|s| s.id == sub_id) {
            sub.last_error = Some(err);
        }
        self.save_config();
    }

    pub fn add_subscription(&mut self, name: String, url: String) -> Result<Subscription, String> {
        let trimmed = url.trim().to_string();
        if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
            return Err("订阅链接必须以 https:// 或 http:// 开头".into());
        }
        let id = format!("sub-{}", Local::now().timestamp_millis());
        let sub = Subscription {
            id: id.clone(),
            name: if name.trim().is_empty() {
                "自定义规则订阅".into()
            } else {
                name.trim().to_string()
            },
            url: trimmed,
            enabled: true,
            last_synced_at: None,
            rule_count: 0,
            last_error: None,
        };
        self.config.subscriptions.push(sub.clone());
        self.save_config();
        Ok(sub)
    }

    pub fn delete_subscription(&mut self, sub_id: &str) -> bool {
        let before = self.config.subscriptions.len();
        self.config.subscriptions.retain(|s| s.id != sub_id);
        self.subscription_rules.remove(sub_id);
        let removed = self.config.subscriptions.len() != before;
        if removed {
            self.save_config();
            self.save_subscriptions_cache();
        }
        removed
    }

    pub fn record_audit(
        &mut self,
        rule_id: String,
        rule_name: String,
        process_name: String,
        window_title: String,
        window_class: String,
        action_used: String,
        outcome: AuditOutcome,
        detail: String,
    ) {
        self.check_day();

        match outcome {
            AuditOutcome::Dismissed => self.dismissed_today += 1,
            AuditOutcome::Attempted if matches!(rule_id.as_str(), "auto:uia" | "auto:ocr" | "auto:popup") => self.automatic_attempts_today += 1,
            AuditOutcome::Attempted => self.visual_attempts_today += 1,
            AuditOutcome::DryRunMatched => self.dry_run_today += 1,
            AuditOutcome::SkippedSafetyGuard => self.safety_skips_today += 1,
            _ => {}
        }

        let event = AuditEvent {
            id: self.next_audit_id,
            timestamp: Local::now().format("%H:%M:%S").to_string(),
            rule_id,
            rule_name,
            process_name,
            window_title,
            window_class,
            action_used,
            outcome,
            detail,
        };
        self.next_audit_id += 1;
        if self.audit_logs.len() >= MAX_AUDIT_LOGS {
            self.audit_logs.pop_back();
        }
        self.audit_logs.push_front(event);
    }

    fn check_day(&mut self) {
        let day = current_day_key();
        if day != self.today_key {
            self.today_key = day;
            self.dismissed_today = 0;
            self.visual_attempts_today = 0;
            self.automatic_attempts_today = 0;
            self.dry_run_today = 0;
            self.safety_skips_today = 0;
        }
    }

    pub fn status(&mut self, now_ms: u64) -> EngineStatus {
        self.check_day();
        let rules = self.effective_rules();
        let enabled_rules = rules.iter().filter(|r| r.enabled).count();
        let platform = if cfg!(windows) {
            "windows".into()
        } else if cfg!(target_os = "macos") {
            "macos-simulator".into()
        } else {
            "linux-simulator".into()
        };

        EngineStatus {
            platform,
            simulation_mode: self.simulation_mode,
            enabled: self.config.enabled,
            dry_run: self.config.dry_run,
            auto_start: self.config.auto_start,
            picker_active: self.picker_active,
            total_rules: rules.len(),
            enabled_rules,
            dismissed_today: self.dismissed_today,
            visual_attempts_today: self.visual_attempts_today,
            automatic_attempts_today: self.automatic_attempts_today,
            #[cfg(windows)]
            ocr_available: crate::platform::ocr::bundle_available(),
            #[cfg(not(windows))]
            ocr_available: false,
            dry_run_today: self.dry_run_today,
            safety_skips_today: self.safety_skips_today,
            circuit_broken_rules: self.breaker.active_tripped_rules(now_ms),
            data_dir: self.data_dir.display().to_string(),
        }
    }

    pub fn save_config(&self) {
        write_json(&self.data_dir.join("config.json"), &self.config);
    }

    pub fn save_user_rules(&self) {
        write_json(&self.data_dir.join("user_rules.json"), &self.user_rules);
    }

    pub fn save_subscriptions_cache(&self) {
        write_json(
            &self.data_dir.join("subscriptions_cache.json"),
            &self.subscription_rules,
        );
    }
}

fn current_day_key() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

fn resolve_data_dir(portable_flag: bool) -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if portable_flag || dir.join("quietdesk.portable").exists() {
                return dir.join("quietdesk-data");
            }
        }
    }

    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata).join("QuietDesk");
        }
    }

    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config").join("quietdesk");
    }

    PathBuf::from("quietdesk-data")
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn write_json<T: serde::Serialize>(path: &Path, value: &T) {
    if let Ok(text) = serde_json::to_string_pretty(value) {
        let _ = fs::write(path, text);
    }
}

#[cfg(test)]
mod automatic_settings_tests {
    use super::*;

    #[test]
    fn new_apps_are_covered_and_existing_app_pauses_survive_upgrade() {
        let run = std::env::temp_dir().join(format!("quietdesk-test-{}-{}",
            std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let mut state = AppState::load_from(run.clone(), true);
        assert!(state.auto_allowed("NeverSeen.exe"));
        state.set_auto_excluded("NeverSeen", true).unwrap();
        assert!(!AppState::load_from(run.clone(), true).auto_allowed("NEVERSEEN.EXE"));
        state.set_auto_excluded("neverseen.exe", false).unwrap();
        assert!(state.auto_allowed("NeverSeen.exe"));
        let baidu: Vec<String> = state.builtin_rules.iter().filter(|r| r.app_name == "百度网盘").map(|r|r.id.clone()).collect();
        assert!(!baidu.is_empty());
        write_json(&run.join("config.json"), &serde_json::json!({"disabledBuiltinRuleIds":baidu}));
        let mut migrated = AppState::load_from(run.clone(), true);
        assert!(migrated.auto_allowed("NeverSeen.exe"));
        assert!(!migrated.auto_allowed("BaiduNetdisk.exe"));
        migrated.set_app_enabled("百度网盘", true);
        assert!(migrated.auto_allowed("baidunetdisk.exe"));
        migrated.config.enabled = false;
        assert!(!migrated.auto_allowed("NeverSeen.exe"));
        fs::remove_dir_all(run).unwrap();
    }
}
