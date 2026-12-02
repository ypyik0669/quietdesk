use std::collections::{HashMap, VecDeque};

use regex::Regex;

use crate::model::{
    ControlSelector, DismissAction, MatchCriteria, RectBox, RelativeRegion, Rule, RuleSafety,
    RuleSource, UiNode, WindowSnapshot,
};

#[derive(Debug, Clone)]
pub enum MatchDecision {
    Matched {
        rule: Rule,
        target_node: Option<UiNode>,
        matched_anchor: Option<String>,
    },
    SafetyBlocked {
        rule: Rule,
        matched_keyword: String,
    },
    CircuitBroken {
        rule: Rule,
        reason: String,
    },
    Cooldown {
        #[allow(dead_code)]
        rule_id: String,
    },
    NoMatch,
}

#[derive(Debug, Default)]
pub struct CircuitBreaker {
    last_hit_ms: HashMap<String, u64>,
    recent_hits_ms: HashMap<String, VecDeque<u64>>,
    tripped_until_ms: HashMap<String, u64>,
}

impl CircuitBreaker {
    pub fn check(&mut self, rule: &Rule, now_ms: u64) -> Result<(), BreakerBlock> {
        if let Some(&until) = self.tripped_until_ms.get(&rule.id) {
            if now_ms < until {
                let remaining_sec = (until - now_ms) / 1000;
                return Err(BreakerBlock::Tripped(format!(
                    "触发防死循环熔断，剩余 {} 秒后自动恢复",
                    remaining_sec.max(1)
                )));
            }
            self.tripped_until_ms.remove(&rule.id);
        }

        if let Some(&last) = self.last_hit_ms.get(&rule.id) {
            if now_ms.saturating_sub(last) < rule.cooldown_ms {
                return Err(BreakerBlock::Cooldown);
            }
        }

        let hits = self.recent_hits_ms.entry(rule.id.clone()).or_default();
        let window_start = now_ms.saturating_sub(60_000);
        while let Some(&front) = hits.front() {
            if front < window_start {
                hits.pop_front();
            } else {
                break;
            }
        }

        if rule.max_hits_per_minute > 0 && hits.len() as u32 >= rule.max_hits_per_minute {
            let pause_ms = 5 * 60_000;
            self.tripped_until_ms
                .insert(rule.id.clone(), now_ms.saturating_add(pause_ms));
            return Err(BreakerBlock::Tripped(format!(
                "1 分钟内已触发 {} 次，已自动暂停 5 分钟防止反复闪窗",
                hits.len()
            )));
        }

        Ok(())
    }

    pub fn record_hit(&mut self, rule_id: &str, now_ms: u64) {
        self.last_hit_ms.insert(rule_id.to_string(), now_ms);
        let hits = self
            .recent_hits_ms
            .entry(rule_id.to_string())
            .or_default();
        hits.push_back(now_ms);
    }

    pub fn reset_rule(&mut self, rule_id: &str) {
        self.last_hit_ms.remove(rule_id);
        self.recent_hits_ms.remove(rule_id);
        self.tripped_until_ms.remove(rule_id);
    }

    pub fn reset_all(&mut self) {
        self.last_hit_ms.clear();
        self.recent_hits_ms.clear();
        self.tripped_until_ms.clear();
    }

    pub fn active_tripped_rules(&mut self, now_ms: u64) -> Vec<String> {
        self.tripped_until_ms.retain(|_, until| now_ms < *until);
        let mut keys: Vec<String> = self.tripped_until_ms.keys().cloned().collect();
        keys.sort();
        keys
    }
}

#[derive(Debug, Clone)]
pub enum BreakerBlock {
    Cooldown,
    Tripped(String),
}

pub fn normalize_process_name(name: &str) -> String {
    let trimmed = name.trim().to_ascii_lowercase();
    let basename = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(&trimmed)
        .to_string();
    basename
}

pub fn process_matches(rule_processes: &[String], actual_process: &str) -> bool {
    if rule_processes.is_empty() {
        return false;
    }
    let actual = normalize_process_name(actual_process);
    let actual_stem = actual.strip_suffix(".exe").unwrap_or(&actual);
    rule_processes.iter().any(|p| {
        let norm = normalize_process_name(p);
        let stem = norm.strip_suffix(".exe").unwrap_or(&norm);
        norm == actual || stem == actual_stem
    })
}

pub fn collect_window_texts(snapshot: &WindowSnapshot) -> Vec<String> {
    let mut texts = Vec::with_capacity(snapshot.nodes.len() + 1);
    if !snapshot.window_title.trim().is_empty() {
        texts.push(snapshot.window_title.trim().to_string());
    }
    for node in &snapshot.nodes {
        if node.is_offscreen {
            continue;
        }
        let name = node.name.trim();
        if !name.is_empty() {
            texts.push(name.to_string());
        }
    }
    texts
}

pub fn check_forbidden_texts(
    texts: &[String],
    global_forbidden: &[String],
    rule_forbidden: &[String],
) -> Option<String> {
    for kw in global_forbidden.iter().chain(rule_forbidden.iter()) {
        let k = kw.trim();
        if k.is_empty() {
            continue;
        }
        let k_low = k.to_ascii_lowercase();
        for text in texts {
            if text.to_ascii_lowercase().contains(&k_low) {
                return Some(k.to_string());
            }
        }
    }
    None
}

fn check_window_shape(criteria: &MatchCriteria, snapshot: &WindowSnapshot) -> bool {
    if !process_matches(&criteria.process_names, &snapshot.process_name) {
        return false;
    }

    if criteria.exclude_main_window && snapshot.is_likely_main_window {
        return false;
    }

    if criteria.popup_only
        && !(snapshot.is_popup_style || snapshot.is_tool_window || snapshot.has_owner)
    {
        return false;
    }

    let width = snapshot.bounds.width();
    let height = snapshot.bounds.height();

    if let Some(max_w) = criteria.max_width {
        if width > max_w {
            return false;
        }
    }
    if let Some(max_h) = criteria.max_height {
        if height > max_h {
            return false;
        }
    }
    if let Some(min_w) = criteria.min_width {
        if width < min_w {
            return false;
        }
    }
    if let Some(min_h) = criteria.min_height {
        if height < min_h {
            return false;
        }
    }

    if !criteria.window_class_equals.is_empty() {
        let cls = snapshot.window_class.to_ascii_lowercase();
        let hit = criteria
            .window_class_equals
            .iter()
            .any(|c| c.to_ascii_lowercase() == cls);
        if !hit {
            return false;
        }
    }

    if !criteria.window_class_contains.is_empty() {
        let cls = snapshot.window_class.to_ascii_lowercase();
        let hit = criteria
            .window_class_contains
            .iter()
            .any(|c| cls.contains(&c.to_ascii_lowercase()));
        if !hit {
            return false;
        }
    }

    if !criteria.window_title_contains.is_empty() {
        let title = snapshot.window_title.to_ascii_lowercase();
        let hit = criteria
            .window_title_contains
            .iter()
            .any(|t| title.contains(&t.to_ascii_lowercase()));
        if !hit {
            return false;
        }
    }

    if let Some(ref pattern) = criteria.window_title_regex {
        if !pattern.trim().is_empty() {
            match Regex::new(pattern) {
                Ok(re) => {
                    if !re.is_match(&snapshot.window_title) {
                        return false;
                    }
                }
                Err(_) => return false,
            }
        }
    }

    true
}

fn match_anchors(criteria: &MatchCriteria, texts: &[String]) -> Result<Option<String>, ()> {
    if !criteria.all_anchors.is_empty() {
        for anchor in &criteria.all_anchors {
            let needle = anchor.trim().to_ascii_lowercase();
            if needle.is_empty() {
                continue;
            }
            let found = texts
                .iter()
                .any(|t| t.to_ascii_lowercase().contains(&needle));
            if !found {
                return Err(());
            }
        }
    }

    let mut matched = criteria.all_anchors.first().cloned();

    if !criteria.any_anchors.is_empty() {
        let found = criteria.any_anchors.iter().find(|anchor| {
            let needle = anchor.trim().to_ascii_lowercase();
            !needle.is_empty()
                && texts
                    .iter()
                    .any(|t| t.to_ascii_lowercase().contains(&needle))
        });
        match found {
            Some(hit) => matched = Some(hit.clone()),
            None => return Err(()),
        }
    }

    if let Some(ref pattern) = criteria.anchor_regex {
        if !pattern.trim().is_empty() {
            let re = Regex::new(pattern).map_err(|_| ())?;
            let found = texts.iter().find(|t| re.is_match(t));
            match found {
                Some(hit) => matched = Some(hit.clone()),
                None => return Err(()),
            }
        }
    }

    Ok(matched)
}

#[cfg(any(windows, test))]
pub fn visual_context_protected(snapshot: &WindowSnapshot, rules: &[Rule], global: &[String]) -> bool {
    let texts = collect_window_texts(snapshot);
    check_forbidden_texts(&texts, global, &[]).is_some() || rules.iter().any(|r| {
        r.enabled && check_window_shape(&r.match_criteria, snapshot) &&
            check_forbidden_texts(&texts, &[], &r.safety.forbidden_texts).is_some()
    })
}

pub fn node_in_region(node: &RectBox, window: &RectBox, region: &RelativeRegion) -> bool {
    let w = window.width().max(1) as f32;
    let h = window.height().max(1) as f32;
    let (cx, cy) = node.center();
    let rx = (cx - window.left) as f32 / w;
    let ry = (cy - window.top) as f32 / h;

    match region {
        RelativeRegion::Any => true,
        RelativeRegion::TopRight => rx >= 0.55 && ry <= 0.40,
        RelativeRegion::TopLeft => rx <= 0.45 && ry <= 0.40,
        RelativeRegion::BottomRight => rx >= 0.55 && ry >= 0.60,
        RelativeRegion::BottomLeft => rx <= 0.45 && ry >= 0.60,
        RelativeRegion::BottomCenter => (0.20..=0.80).contains(&rx) && ry >= 0.60,
        RelativeRegion::Center => (0.20..=0.80).contains(&rx) && (0.20..=0.80).contains(&ry),
    }
}

pub fn select_target_node(
    selector: &ControlSelector,
    snapshot: &WindowSnapshot,
) -> Option<UiNode> {
    let name_re = selector
        .name_regex
        .as_ref()
        .filter(|s| !s.trim().is_empty())
        .and_then(|p| Regex::new(p).ok());

    let mut best: Option<(i32, UiNode)> = None;

    for node in &snapshot.nodes {
        if node.is_offscreen || !node.is_enabled {
            continue;
        }

        // Frameless apps can expose their window close button as a regular UIA child.
        let (cx, cy) = node.bounds.center();
        if snapshot.is_likely_main_window
            && cx >= snapshot.bounds.right - 90
            && cy <= snapshot.bounds.top + 50
        {
            continue;
        }

        if !selector.control_types.is_empty() {
            let ct = node.control_type.to_ascii_lowercase();
            let hit = selector
                .control_types
                .iter()
                .any(|t| t.to_ascii_lowercase() == ct);
            if !hit {
                continue;
            }
        }

        if let Some(ref aid) = selector.automation_id {
            if !aid.trim().is_empty()
                && !node
                    .automation_id
                    .eq_ignore_ascii_case(aid.trim())
            {
                continue;
            }
        }

        if let Some(ref cls) = selector.class_name {
            if !cls.trim().is_empty()
                && !node
                    .class_name
                    .to_ascii_lowercase()
                    .contains(&cls.trim().to_ascii_lowercase())
            {
                continue;
            }
        }

        if let Some(max_w) = selector.max_control_width {
            if node.bounds.width() > max_w {
                continue;
            }
        }
        if let Some(max_h) = selector.max_control_height {
            if node.bounds.height() > max_h {
                continue;
            }
        }

        if let Some(ref region) = selector.region {
            if !node_in_region(&node.bounds, &snapshot.bounds, region) {
                continue;
            }
        }

        let has_name_constraints = !selector.name_equals.is_empty()
            || !selector.name_contains.is_empty()
            || name_re.is_some();

        if has_name_constraints {
            let n_trim = node.name.trim();
            let n_low = n_trim.to_ascii_lowercase();
            let eq_hit = selector
                .name_equals
                .iter()
                .any(|cand| cand.trim().to_ascii_lowercase() == n_low);
            let contains_hit = selector
                .name_contains
                .iter()
                .any(|cand| !cand.trim().is_empty() && n_low.contains(&cand.trim().to_ascii_lowercase()));
            let re_hit = name_re.as_ref().map(|re| re.is_match(n_trim)).unwrap_or(false);

            if !(eq_hit || contains_hit || re_hit) {
                continue;
            }
        }

        // Score candidate: strongly prefer native silent UIA Invoke & AutomationId matches
        let mut score = 0;
        if node.supports_invoke {
            score += 50;
        }
        if node.supports_legacy_default {
            score += 20;
        }
        if node.supports_window_close {
            score += 15;
        }
        if selector.automation_id.as_ref().is_some_and(|a| !a.is_empty()) {
            score += 40;
        }
        if node.control_type.eq_ignore_ascii_case("Button") {
            score += 15;
        }
        if node.bounds.width() <= 64 && node.bounds.height() <= 64 {
            score += 10;
        }

        match &best {
            Some((best_score, _)) if score <= *best_score => {}
            _ => best = Some((score, node.clone())),
        }
    }

    best.map(|(_, node)| node)
}

fn acts_on_entire_window(rule: &Rule) -> bool {
    matches!(rule.action, DismissAction::WindowClose | DismissAction::WindowHide)
        || (rule.action == DismissAction::AutoSilent && rule.match_criteria.target.is_none())
}

pub fn evaluate_window(
    snapshot: &WindowSnapshot,
    rules: &[Rule],
    global_forbidden: &[String],
    breaker: &mut CircuitBreaker,
    now_ms: u64,
) -> MatchDecision {
    let mut active_rules: Vec<&Rule> = rules.iter().filter(|r| r.enabled).collect();
    active_rules.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));

    let texts = collect_window_texts(snapshot);

    for rule in active_rules {
        if acts_on_entire_window(rule) && (snapshot.is_likely_main_window
            || !(rule.match_criteria.exclude_main_window || rule.match_criteria.popup_only))
        {
            continue;
        }
        if !check_window_shape(&rule.match_criteria, snapshot) {
            continue;
        }

        let matched_anchor = match match_anchors(&rule.match_criteria, &texts) {
            Ok(anchor) => anchor,
            Err(()) => continue,
        };

        let target_node = if let Some(ref selector) = rule.match_criteria.target {
            match select_target_node(selector, snapshot) {
                Some(node) => Some(node),
                None => continue,
            }
        } else {
            None
        };

        // Safety Guardrail runs AFTER a rule matches so we record true safety interceptions
        if let Some(kw) =
            check_forbidden_texts(&texts, global_forbidden, &rule.safety.forbidden_texts)
        {
            return MatchDecision::SafetyBlocked {
                rule: rule.clone(),
                matched_keyword: kw,
            };
        }

        match breaker.check(rule, now_ms) {
            Ok(()) => {
                return MatchDecision::Matched {
                    rule: rule.clone(),
                    target_node,
                    matched_anchor,
                };
            }
            Err(BreakerBlock::Cooldown) => {
                return MatchDecision::Cooldown {
                    rule_id: rule.id.clone(),
                };
            }
            Err(BreakerBlock::Tripped(reason)) => {
                return MatchDecision::CircuitBroken {
                    rule: rule.clone(),
                    reason,
                };
            }
        }
    }

    MatchDecision::NoMatch
}

pub fn validate_rule(rule: &Rule) -> Result<(), String> {
    if rule.id.trim().is_empty() {
        return Err("规则 ID 不能为空".into());
    }
    if rule.id.starts_with("visual:") {
        return Err("visual: 开头的 ID 由截图规则使用".into());
    }
    if matches!(rule.id.as_str(), "auto:uia" | "auto:ocr" | "auto:popup") {
        return Err("这个 ID 已由通用自动检测使用，请换一个规则 ID".into());
    }
    if rule.name.trim().is_empty() {
        return Err("规则名称不能为空".into());
    }
    if rule.match_criteria.process_names.is_empty() {
        return Err("安全护栏要求必须指定至少一个目标进程名，如 baidunetdisk.exe".into());
    }
    if let Some(ref re) = rule.match_criteria.window_title_regex {
        if !re.trim().is_empty() {
            Regex::new(re).map_err(|e| format!("窗口标题正则无效: {}", e))?;
        }
    }
    if let Some(ref re) = rule.match_criteria.anchor_regex {
        if !re.trim().is_empty() {
            Regex::new(re).map_err(|e| format!("锚点文本正则无效: {}", e))?;
        }
    }
    if let Some(ref target) = rule.match_criteria.target {
        if let Some(ref re) = target.name_regex {
            if !re.trim().is_empty() {
                Regex::new(re).map_err(|e| format!("控件名称正则无效: {}", e))?;
            }
        }
    }

    let has_distinguishing_signal = !rule.match_criteria.any_anchors.is_empty()
        || !rule.match_criteria.all_anchors.is_empty()
        || !rule.match_criteria.window_class_equals.is_empty()
        || !rule.match_criteria.window_class_contains.is_empty()
        || !rule.match_criteria.window_title_contains.is_empty()
        || rule
            .match_criteria
            .window_title_regex
            .as_ref()
            .is_some_and(|s| !s.trim().is_empty())
        || rule.match_criteria.target.is_some();

    if !has_distinguishing_signal {
        return Err("为防止误关正常窗口，请至少提供一个识别特征：文本锚点、窗口类名、标题关键词或目标控件".into());
    }
    if acts_on_entire_window(rule) && !rule.match_criteria.exclude_main_window && !rule.match_criteria.popup_only {
        return Err("关闭整个窗口的规则必须开启排除主窗口或仅限弹窗窗口".into());
    }

    Ok(())
}

const PROMO_HINTS: &[&str] = &[
    "超级会员",
    "SVIP",
    "VIP",
    "开通会员",
    "续费",
    "限时特惠",
    "专享优惠",
    "会员特权",
    "福利",
    "推广",
    "广告",
    "每日签到",
    "热点资讯",
    "精选模板",
    "极速下载",
    "黑胶",
    "绿钻",
    "立即开通",
    "首月特惠",
    "免费领",
];

pub fn detect_promo_anchors(snapshot: &WindowSnapshot) -> Vec<String> {
    let texts = collect_window_texts(snapshot);
    let mut anchors = Vec::new();

    for text in &texts {
        let low = text.to_ascii_lowercase();
        let matches_hint = PROMO_HINTS
            .iter()
            .any(|h| low.contains(&h.to_ascii_lowercase()));
        if matches_hint && text.chars().count() <= 40 && !anchors.contains(text) {
            anchors.push(text.clone());
            if anchors.len() >= 5 {
                break;
            }
        }
    }

    if anchors.is_empty() && !snapshot.window_title.trim().is_empty() {
        anchors.push(snapshot.window_title.trim().to_string());
    }

    anchors
}

pub fn infer_region(node: &RectBox, window: &RectBox) -> RelativeRegion {
    let w = window.width().max(1) as f32;
    let h = window.height().max(1) as f32;
    let (cx, cy) = node.center();
    let rx = (cx - window.left) as f32 / w;
    let ry = (cy - window.top) as f32 / h;

    if rx >= 0.60 && ry <= 0.35 {
        RelativeRegion::TopRight
    } else if rx <= 0.40 && ry <= 0.35 {
        RelativeRegion::TopLeft
    } else if rx >= 0.60 && ry >= 0.65 {
        RelativeRegion::BottomRight
    } else if rx <= 0.40 && ry >= 0.65 {
        RelativeRegion::BottomLeft
    } else if (0.25..=0.75).contains(&rx) && ry >= 0.65 {
        RelativeRegion::BottomCenter
    } else {
        RelativeRegion::Any
    }
}

pub fn generate_rule_from_snapshot(
    window: &WindowSnapshot,
    picked_node: Option<&UiNode>,
    cursor_x: i32,
    cursor_y: i32,
) -> (Vec<String>, Rule) {
    let anchors = detect_promo_anchors(window);
    let proc_norm = normalize_process_name(&window.process_name);
    let proc_stem = proc_norm
        .strip_suffix(".exe")
        .unwrap_or(&proc_norm)
        .to_string();
    let app_display = match proc_stem.as_str() {
        "baidunetdisk" | "baidunetdiskhost" | "baidunetdiskrender" => "百度网盘".to_string(),
        "wps" | "wpscenter" | "ksolaunch" => "WPS Office".to_string(),
        "thunder" | "thunderplatform" => "迅雷".to_string(),
        "cloudmusic" => "网易云音乐".to_string(),
        "qqmusic" => "QQ音乐".to_string(),
        _ => proc_stem.clone(),
    };

    let stamp = chrono::Local::now().format("%m%d%H%M%S");
    let rule_id = format!("custom-{}-{}", proc_stem, stamp);

    // Case 1: Picked a concrete UIA button/control with usable identity
    if let Some(node) = picked_node {
        let has_id = !node.automation_id.trim().is_empty();
        let has_name = !node.name.trim().is_empty();
        let is_small_control =
            node.bounds.width() > 0 && node.bounds.width() <= 240 && node.bounds.height() <= 96;

        if (has_id || has_name) && is_small_control {
            let region = infer_region(&node.bounds, &window.bounds);
            let selector = ControlSelector {
                control_types: if node.control_type.is_empty() {
                    vec!["Button".into(), "Hyperlink".into(), "Text".into(), "Custom".into()]
                } else {
                    vec![node.control_type.clone()]
                },
                name_equals: if has_name {
                    vec![node.name.trim().to_string()]
                } else {
                    vec![]
                },
                name_contains: vec![],
                name_regex: None,
                automation_id: if has_id {
                    Some(node.automation_id.trim().to_string())
                } else {
                    None
                },
                class_name: if !has_id && !has_name && !node.class_name.is_empty() {
                    Some(node.class_name.clone())
                } else {
                    None
                },
                region: Some(region),
                max_control_width: Some((node.bounds.width() + 40).max(120)),
                max_control_height: Some((node.bounds.height() + 24).max(48)),
            };

            let rule = Rule {
                id: rule_id,
                name: format!(
                    "{} · 自动关闭「{}」",
                    app_display,
                    if has_name {
                        node.name.trim()
                    } else {
                        node.automation_id.trim()
                    }
                ),
                app_name: app_display,
                description: "由准星拾取自动生成的 UI Automation 静默点击规则".into(),
                enabled: true,
                source: RuleSource::User,
                priority: 120,
                match_criteria: MatchCriteria {
                    process_names: vec![proc_norm],
                    window_class_equals: if !window.is_likely_main_window
                        && !window.window_class.is_empty()
                    {
                        vec![window.window_class.clone()]
                    } else {
                        vec![]
                    },
                    window_class_contains: vec![],
                    window_title_contains: vec![],
                    window_title_regex: None,
                    popup_only: false,
                    exclude_main_window: false,
                    max_width: None,
                    max_height: None,
                    min_width: None,
                    min_height: None,
                    any_anchors: anchors.clone(),
                    all_anchors: vec![],
                    anchor_regex: None,
                    target: Some(selector),
                },
                action: DismissAction::AutoSilent,
                safety: RuleSafety::default(),
                cooldown_ms: 2500,
                max_hits_per_minute: 6,
            };
            return (anchors, rule);
        }
    }

    // Case 2: Standalone popup window without identifiable child UIA button
    if !window.is_likely_main_window
        && (window.is_popup_style || window.is_tool_window || window.has_owner)
    {
        let rule = Rule {
            id: rule_id,
            name: format!("{} · 独立弹窗静默关闭", app_display),
            app_name: app_display,
            description: "由准星拾取生成的独立弹窗关闭规则，发送静默 WM_CLOSE".into(),
            enabled: true,
            source: RuleSource::User,
            priority: 115,
            match_criteria: MatchCriteria {
                process_names: vec![proc_norm],
                window_class_equals: if window.window_class.is_empty() {
                    vec![]
                } else {
                    vec![window.window_class.clone()]
                },
                window_class_contains: vec![],
                window_title_contains: if !window.window_title.trim().is_empty()
                    && anchors.is_empty()
                {
                    vec![window.window_title.trim().to_string()]
                } else {
                    vec![]
                },
                window_title_regex: None,
                popup_only: true,
                exclude_main_window: true,
                max_width: Some((window.bounds.width() + 80).max(320)),
                max_height: Some((window.bounds.height() + 80).max(240)),
                min_width: None,
                min_height: None,
                any_anchors: anchors.clone(),
                all_anchors: vec![],
                anchor_regex: None,
                target: None,
            },
            action: DismissAction::WindowClose,
            safety: RuleSafety::default(),
            cooldown_ms: 2500,
            max_hits_per_minute: 6,
        };
        return (anchors, rule);
    }

    // Case 3: Owner-drawn overlay inside main window -> background client click at picked offset
    let right_offset = (window.bounds.right - cursor_x).max(4);
    let top_offset = (cursor_y - window.bounds.top).max(4);
    let rule = Rule {
        id: rule_id,
        name: format!("{} · 自绘浮层静默坐标关闭", app_display),
        app_name: app_display,
        description: "未检测到标准按钮节点，采用不抢鼠标焦点的后台相对坐标点击".into(),
        enabled: true,
        source: RuleSource::User,
        priority: 110,
        match_criteria: MatchCriteria {
            process_names: vec![proc_norm],
            window_class_equals: if window.window_class.is_empty() {
                vec![]
            } else {
                vec![window.window_class.clone()]
            },
            window_class_contains: vec![],
            window_title_contains: vec![],
            window_title_regex: None,
            popup_only: false,
            exclude_main_window: false,
            max_width: None,
            max_height: None,
            min_width: None,
            min_height: None,
            any_anchors: anchors.clone(),
            all_anchors: vec![],
            anchor_regex: None,
            target: None,
        },
        action: DismissAction::BackgroundClick {
            x_ratio: None,
            y_ratio: None,
            right_offset: Some(right_offset),
            top_offset: Some(top_offset),
        },
        safety: RuleSafety {
            forbidden_texts: vec![],
            require_user_idle_ms: 400,
            skip_when_mouse_pressed: true,
        },
        cooldown_ms: 3000,
        max_hits_per_minute: 5,
    };

    (anchors, rule)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{default_global_forbidden, RulePack};

    fn load_builtin_rules() -> Vec<Rule> {
        let raw = include_str!("../rules/builtin_rules.json");
        let pack: RulePack = serde_json::from_str(raw).expect("builtin_rules.json must parse");
        pack.rules
    }

    fn baidu_vip_modal_snapshot() -> WindowSnapshot {
        WindowSnapshot {
            hwnd: 0x1001,
            pid: 4242,
            process_name: "BaiduNetdisk.exe".into(),
            window_class: "DuiLibWnd".into(),
            window_title: "百度网盘".into(),
            bounds: RectBox {
                left: 100,
                top: 100,
                right: 1200,
                bottom: 820,
            },
            is_popup_style: false,
            is_tool_window: false,
            has_owner: false,
            is_likely_main_window: true,
            nodes: vec![
                UiNode {
                    node_id: "n1".into(),
                    control_type: "Text".into(),
                    name: "开通超级会员，畅享极速下载体验".into(),
                    automation_id: "vipTitle".into(),
                    class_name: "Static".into(),
                    bounds: RectBox {
                        left: 420,
                        top: 260,
                        right: 820,
                        bottom: 300,
                    },
                    supports_invoke: false,
                    supports_window_close: false,
                    supports_legacy_default: false,
                    is_enabled: true,
                    is_offscreen: false,
                },
                UiNode {
                    node_id: "n2".into(),
                    control_type: "Button".into(),
                    name: "立即开通".into(),
                    automation_id: "btnPay".into(),
                    class_name: "Button".into(),
                    bounds: RectBox {
                        left: 520,
                        top: 520,
                        right: 720,
                        bottom: 568,
                    },
                    supports_invoke: true,
                    supports_window_close: false,
                    supports_legacy_default: true,
                    is_enabled: true,
                    is_offscreen: false,
                },
                UiNode {
                    node_id: "n3".into(),
                    control_type: "Button".into(),
                    name: "暂不开通".into(),
                    automation_id: "btnCloseVip".into(),
                    class_name: "Button".into(),
                    bounds: RectBox {
                        left: 840,
                        top: 220,
                        right: 910,
                        bottom: 252,
                    },
                    supports_invoke: true,
                    supports_window_close: false,
                    supports_legacy_default: true,
                    is_enabled: true,
                    is_offscreen: false,
                },
            ],
        }
    }

    #[test]
    fn builtin_rules_all_parse_and_validate() {
        let rules = load_builtin_rules();
        assert!(rules.len() >= 6);
        for r in &rules {
            validate_rule(r).unwrap_or_else(|e| panic!("rule {} invalid: {}", r.id, e));
        }
    }

    #[test]
    fn matches_baidu_inline_vip_overlay_without_closing_main_window() {
        let rules = load_builtin_rules();
        let snap = baidu_vip_modal_snapshot();
        let mut breaker = CircuitBreaker::default();
        let decision = evaluate_window(&snap, &rules, &default_global_forbidden(), &mut breaker, 10_000);
        match decision {
            MatchDecision::Matched {
                rule, target_node, ..
            } => {
                assert_eq!(rule.id, "baidunetdisk-vip-modal-uia");
                assert_eq!(rule.action, DismissAction::AutoSilent);
                let node = target_node.expect("must target close button, not whole window");
                assert_eq!(node.name, "暂不开通");
            }
            other => panic!("expected Matched, got {:?}", other),
        }
    }

    #[test]
    fn inline_offer_with_only_a_main_window_caption_button_is_left_open() {
        let mut snap = baidu_vip_modal_snapshot();
        let button = snap.nodes.last_mut().unwrap();
        button.name = "关闭".into();
        button.bounds = RectBox { left: 1150, top: 100, right: 1200, bottom: 132 };
        let decision = evaluate_window(&snap, &load_builtin_rules(), &[], &mut CircuitBreaker::default(), 10_000);
        assert!(matches!(decision, MatchDecision::NoMatch));
    }

    #[test]
    fn protected_words_apply_to_visual_rules_even_without_a_native_close_control() {
        let mut snap = baidu_vip_modal_snapshot();
        snap.nodes.clear();
        snap.window_title = "请输入手机号".into();
        assert!(visual_context_protected(&snap, &load_builtin_rules(), &[]));
        snap.window_title = "确认付款".into();
        assert!(visual_context_protected(&snap, &[], &default_global_forbidden()));
        snap.window_title = "普通练习".into();
        assert!(!visual_context_protected(&snap, &load_builtin_rules(), &default_global_forbidden()));
    }

    #[test]
    fn legacy_auto_silent_without_a_target_cannot_close_the_main_window() {
        let mut rule = load_builtin_rules().remove(0);
        rule.match_criteria.target = None;
        assert!(validate_rule(&rule).is_err());
        let decision = evaluate_window(&baidu_vip_modal_snapshot(), &[rule], &[],
            &mut CircuitBreaker::default(), 10_000);
        assert!(matches!(decision, MatchDecision::NoMatch));
    }

    #[test]
    fn safety_guard_blocks_delete_confirmation_dialog() {
        let rules = load_builtin_rules();
        let mut snap = baidu_vip_modal_snapshot();
        snap.nodes.push(UiNode {
            node_id: "danger".into(),
            control_type: "Text".into(),
            name: "确定要彻底删除选中的 3 个文件吗？".into(),
            automation_id: "confirmText".into(),
            class_name: "Static".into(),
            bounds: RectBox {
                left: 400,
                top: 320,
                right: 760,
                bottom: 360,
            },
            supports_invoke: false,
            supports_window_close: false,
            supports_legacy_default: false,
            is_enabled: true,
            is_offscreen: false,
        });
        let mut breaker = CircuitBreaker::default();
        let decision = evaluate_window(&snap, &rules, &default_global_forbidden(), &mut breaker, 10_000);
        match decision {
            MatchDecision::SafetyBlocked { matched_keyword, .. } => {
                assert_eq!(matched_keyword, "彻底删除");
            }
            other => panic!("expected SafetyBlocked, got {:?}", other),
        }
    }

    #[test]
    fn circuit_breaker_enforces_cooldown_and_trips_on_loop() {
        let rules = load_builtin_rules();
        let snap = baidu_vip_modal_snapshot();
        let mut breaker = CircuitBreaker::default();
        let global = default_global_forbidden();

        // Hit 1 succeeds
        assert!(matches!(
            evaluate_window(&snap, &rules, &global, &mut breaker, 10_000),
            MatchDecision::Matched { .. }
        ));
        breaker.record_hit("baidunetdisk-vip-modal-uia", 10_000);

        // Within cooldown (11_000ms) -> Cooldown
        assert!(matches!(
            evaluate_window(&snap, &rules, &global, &mut breaker, 11_000),
            MatchDecision::Cooldown { .. }
        ));

        // Simulate 5 more hits spaced by 3 seconds (total 6 hits within 60s -> hits limit)
        for i in 1..6 {
            let t = 10_000 + i * 3_000;
            breaker.record_hit("baidunetdisk-vip-modal-uia", t);
        }

        // Next evaluation after cooldown should trip circuit breaker
        match evaluate_window(&snap, &rules, &global, &mut breaker, 30_000) {
            MatchDecision::CircuitBroken { rule, .. } => {
                assert_eq!(rule.id, "baidunetdisk-vip-modal-uia");
            }
            other => panic!("expected CircuitBroken, got {:?}", other),
        }
    }

    #[test]
    fn generator_builds_valid_uia_rule_from_inspector_snapshot() {
        let snap = baidu_vip_modal_snapshot();
        let picked = &snap.nodes[2];
        let (anchors, rule) = generate_rule_from_snapshot(&snap, Some(picked), 875, 236);
        assert!(!anchors.is_empty());
        validate_rule(&rule).expect("generated rule must be valid");
        assert_eq!(rule.action, DismissAction::AutoSilent);
        assert_eq!(
            rule.match_criteria
                .target
                .as_ref()
                .unwrap()
                .automation_id
                .as_deref(),
            Some("btnCloseVip")
        );
    }

    #[test]
    fn generator_builds_window_close_for_standalone_popup() {
        let snap = WindowSnapshot {
            hwnd: 0x2002,
            pid: 7777,
            process_name: "wpsnotify.exe".into(),
            window_class: "WpsPromoPopup".into(),
            window_title: "WPS超级会员限时特惠".into(),
            bounds: RectBox {
                left: 1400,
                top: 700,
                right: 1860,
                bottom: 1020,
            },
            is_popup_style: true,
            is_tool_window: true,
            has_owner: false,
            is_likely_main_window: false,
            nodes: vec![],
        };
        let (anchors, rule) = generate_rule_from_snapshot(&snap, None, 1840, 720);
        assert!(anchors.iter().any(|a| a.contains("WPS超级会员")));
        validate_rule(&rule).expect("generated popup rule must be valid");
        assert_eq!(rule.action, DismissAction::WindowClose);
        assert!(rule.match_criteria.exclude_main_window);
    }
}
