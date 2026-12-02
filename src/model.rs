use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

fn default_cooldown_ms() -> u64 {
    2500
}

fn default_max_hits_per_minute() -> u32 {
    6
}

fn default_idle_ms() -> u64 {
    200
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RectBox {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectBox {
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn center(&self) -> (i32, i32) {
        ((self.left + self.right) / 2, (self.top + self.bottom) / 2)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RelativeRegion {
    Any,
    TopRight,
    TopLeft,
    BottomRight,
    BottomLeft,
    BottomCenter,
    Center,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RuleSource {
    #[default]
    User,
    Builtin,
    Subscription {
        subscription_id: String,
        pack_name: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ControlSelector {
    #[serde(default)]
    pub control_types: Vec<String>,
    #[serde(default)]
    pub name_equals: Vec<String>,
    #[serde(default)]
    pub name_contains: Vec<String>,
    #[serde(default)]
    pub name_regex: Option<String>,
    #[serde(default)]
    pub automation_id: Option<String>,
    #[serde(default)]
    pub class_name: Option<String>,
    #[serde(default)]
    pub region: Option<RelativeRegion>,
    #[serde(default)]
    pub max_control_width: Option<i32>,
    #[serde(default)]
    pub max_control_height: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MatchCriteria {
    #[serde(default)]
    pub process_names: Vec<String>,
    #[serde(default)]
    pub window_class_equals: Vec<String>,
    #[serde(default)]
    pub window_class_contains: Vec<String>,
    #[serde(default)]
    pub window_title_contains: Vec<String>,
    #[serde(default)]
    pub window_title_regex: Option<String>,
    #[serde(default)]
    pub popup_only: bool,
    #[serde(default = "default_true")]
    pub exclude_main_window: bool,
    #[serde(default)]
    pub max_width: Option<i32>,
    #[serde(default)]
    pub max_height: Option<i32>,
    #[serde(default)]
    pub min_width: Option<i32>,
    #[serde(default)]
    pub min_height: Option<i32>,
    #[serde(default)]
    pub any_anchors: Vec<String>,
    #[serde(default)]
    pub all_anchors: Vec<String>,
    #[serde(default)]
    pub anchor_regex: Option<String>,
    #[serde(default)]
    pub target: Option<ControlSelector>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DismissAction {
    /// Preferred zero-UX-impact cascade:
    /// UIA Invoke -> UIA Window Close -> UIA LegacyDoDefault -> Background client click.
    AutoSilent,
    /// Strictly silent UI Automation control invoke (never sends mouse messages).
    UiaInvoke,
    /// Silent WM_CLOSE to an independent popup window.
    WindowClose,
    /// Silent SW_HIDE for stubborn corner popups that respawn on WM_CLOSE.
    WindowHide,
    /// Silent PostMessage WM_LBUTTONDOWN/UP at matched control center or relative offset.
    BackgroundClick {
        #[serde(default)]
        x_ratio: Option<f32>,
        #[serde(default)]
        y_ratio: Option<f32>,
        #[serde(default)]
        right_offset: Option<i32>,
        #[serde(default)]
        top_offset: Option<i32>,
    },
    /// Silent PostMessage VK_ESCAPE to the matched dialog window.
    SendEsc,
}

impl Default for DismissAction {
    fn default() -> Self {
        Self::AutoSilent
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleSafety {
    #[serde(default)]
    pub forbidden_texts: Vec<String>,
    #[serde(default = "default_idle_ms")]
    pub require_user_idle_ms: u64,
    #[serde(default = "default_true")]
    pub skip_when_mouse_pressed: bool,
}

impl Default for RuleSafety {
    fn default() -> Self {
        Self {
            forbidden_texts: Vec::new(),
            require_user_idle_ms: default_idle_ms(),
            skip_when_mouse_pressed: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub app_name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub source: RuleSource,
    #[serde(default)]
    pub priority: i32,
    pub match_criteria: MatchCriteria,
    #[serde(default)]
    pub action: DismissAction,
    #[serde(default)]
    pub safety: RuleSafety,
    #[serde(default = "default_cooldown_ms")]
    pub cooldown_ms: u64,
    #[serde(default = "default_max_hits_per_minute")]
    pub max_hits_per_minute: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RulePack {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub pack_id: String,
    pub pack_name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub updated_at: String,
    pub rules: Vec<Rule>,
}

fn default_schema_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub last_synced_at: Option<String>,
    #[serde(default)]
    pub rule_count: usize,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiNode {
    pub node_id: String,
    pub control_type: String,
    pub name: String,
    pub automation_id: String,
    pub class_name: String,
    pub bounds: RectBox,
    pub supports_invoke: bool,
    pub supports_window_close: bool,
    pub supports_legacy_default: bool,
    #[serde(default)]
    pub is_enabled: bool,
    #[serde(default)]
    pub is_offscreen: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowSnapshot {
    pub hwnd: u64,
    pub pid: u32,
    pub process_name: String,
    pub window_class: String,
    pub window_title: String,
    pub bounds: RectBox,
    pub is_popup_style: bool,
    pub is_tool_window: bool,
    pub has_owner: bool,
    pub is_likely_main_window: bool,
    pub nodes: Vec<UiNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectorSnapshot {
    pub captured_at: String,
    pub cursor_x: i32,
    pub cursor_y: i32,
    pub window: WindowSnapshot,
    pub picked_node: Option<UiNode>,
    pub detected_anchors: Vec<String>,
    pub suggested_rule: Option<Rule>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AuditOutcome {
    Dismissed,
    Attempted,
    Notice,
    DryRunMatched,
    SkippedSafetyGuard,
    SkippedCircuitBreaker,
    SkippedUserBusy,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    pub id: u64,
    pub timestamp: String,
    pub rule_id: String,
    pub rule_name: String,
    pub process_name: String,
    pub window_title: String,
    pub window_class: String,
    pub action_used: String,
    pub outcome: AuditOutcome,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub auto_detect: bool,
    #[serde(default)]
    pub auto_excluded_processes: Vec<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default = "default_scan_interval_ms")]
    pub fallback_sweep_ms: u64,
    #[serde(default = "default_global_forbidden")]
    pub global_forbidden_texts: Vec<String>,
    #[serde(default)]
    pub disabled_builtin_rule_ids: Vec<String>,
    #[serde(default)]
    pub subscriptions: Vec<Subscription>,
}

fn default_scan_interval_ms() -> u64 {
    1200
}

pub fn default_global_forbidden() -> Vec<String> {
    vec![
        "彻底删除".into(),
        "确认删除".into(),
        "删除文件".into(),
        "格式化".into(),
        "卸载".into(),
        "确认退出".into(),
        "保存修改".into(),
        "是否保存".into(),
        "立即支付".into(),
        "确认付款".into(),
        "清空回收站".into(),
        "覆盖文件".into(),
    ]
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_detect: true,
            auto_excluded_processes: Vec::new(),
            dry_run: false,
            auto_start: false,
            fallback_sweep_ms: default_scan_interval_ms(),
            global_forbidden_texts: default_global_forbidden(),
            disabled_builtin_rule_ids: Vec::new(),
            subscriptions: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    pub platform: String,
    pub simulation_mode: bool,
    pub enabled: bool,
    pub dry_run: bool,
    pub auto_start: bool,
    pub picker_active: bool,
    pub total_rules: usize,
    pub enabled_rules: usize,
    pub dismissed_today: u64,
    pub visual_attempts_today: u64,
    pub automatic_attempts_today: u64,
    pub ocr_available: bool,
    pub dry_run_today: u64,
    pub safety_skips_today: u64,
    pub circuit_broken_rules: Vec<String>,
    pub data_dir: String,
}
