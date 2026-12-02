use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use chrono::Local;

use crate::engine::{evaluate_window, generate_rule_from_snapshot, MatchDecision};
use crate::model::{AuditOutcome, InspectorSnapshot, RectBox, UiNode, WindowSnapshot};
use crate::platform::now_millis;
use crate::storage::AppState;

#[derive(Clone)]
pub struct SimHandle {
    state: Arc<Mutex<AppState>>,
    quit: Arc<AtomicBool>,
}

impl SimHandle {
    pub fn start_picker(&self) -> Result<(), String> {
        let state = self.state.clone();
        {
            let mut guard = state.lock().unwrap();
            guard.picker_active = true;
        }

        // Simulate a 400ms crosshair capture on a Baidu Netdisk VIP modal
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(350));
            let window = mock_baidu_vip_modal();
            let picked = window.nodes.get(2).cloned();
            let (anchors, suggested_rule) =
                generate_rule_from_snapshot(&window, picked.as_ref(), 875, 236);
            let snap = InspectorSnapshot {
                captured_at: Local::now().format("%H:%M:%S").to_string(),
                cursor_x: 875,
                cursor_y: 236,
                window,
                picked_node: picked,
                detected_anchors: anchors,
                suggested_rule: Some(suggested_rule),
            };
            let mut guard = state.lock().unwrap();
            guard.last_snapshot = Some(snap);
            guard.picker_active = false;
        });

        Ok(())
    }

    pub fn notify_state_changed(&self) {}

    pub fn set_auto_start(&self, enabled: bool) -> Result<(), String> {
        let mut guard = self.state.lock().unwrap();
        guard.config.auto_start = enabled;
        guard.save_config();
        Ok(())
    }

    pub fn trigger_demo_popup(&self, scenario: &str) -> Result<String, String> {
        if scenario == "auto-offer" {
            let mut snap = mock_baidu_vip_modal();
            snap.process_name = "SampleDrive.exe".into();
            snap.window_title = "示例网盘".into();
            snap.nodes[0].name = "开通超级会员".into();
            snap.nodes[0].bounds = RectBox { left: 420, top: 275, right: 625, bottom: 310 };
            snap.nodes[1].bounds = RectBox { left: 575, top: 395, right: 725, bottom: 430 };
            snap.nodes[2].bounds = RectBox { left: 420, top: 395, right: 520, bottom: 430 };
            let card = RectBox { left: 390, top: 245, right: 770, bottom: 455 };
            let scopes = vec![Some(card); snap.nodes.len()];
            let mut state = self.state.lock().unwrap();
            if !state.auto_allowed(&snap.process_name) {
                return Ok("该示例应用的通用检测已暂停".into());
            }
            let Some(hit) = crate::automatic::detect_controls(&snap, &scopes, &state.config.global_forbidden_texts) else {
                return Ok("示例卡片未命中通用规则".into());
            };
            let outcome = if state.config.dry_run { AuditOutcome::DryRunMatched } else { AuditOutcome::Attempted };
            let detail = format!("模拟命中「{}」，目标「{}」", hit.heading, hit.dismiss);
            state.record_audit("auto:uia".into(), "通用检测 · 模拟控件".into(), snap.process_name,
                snap.window_title, snap.window_class, "本机模拟".into(), outcome, detail.clone());
            return Ok(detail);
        }
        let snap = match scenario {
            "baidu-vip" => mock_baidu_vip_modal(),
            "baidu-delete" => mock_baidu_delete_confirm(),
            "wps-corner" => mock_wps_corner_popup(),
            "xunlei-promo" => mock_xunlei_popup(),
            _ => mock_baidu_vip_modal(),
        };

        let mut guard = self.state.lock().unwrap();
        if !guard.config.enabled {
            return Ok("引擎当前已暂停，未执行拦截".into());
        }
        let rules = guard.effective_rules();
        let global_forbidden = guard.config.global_forbidden_texts.clone();
        let dry_run = guard.config.dry_run;
        let now = now_millis();

        let decision = evaluate_window(&snap, &rules, &global_forbidden, &mut guard.breaker, now);

        match decision {
            MatchDecision::Matched {
                rule,
                target_node,
                matched_anchor,
            } => {
                let action_desc = match (&rule.action, &target_node) {
                    (_, Some(node)) => format!("UIA 静默触发「{}」", node.name),
                    _ => format!("{:?}", rule.action),
                };
                if dry_run {
                    guard.record_audit(
                        rule.id.clone(),
                        rule.name.clone(),
                        snap.process_name.clone(),
                        snap.window_title.clone(),
                        snap.window_class.clone(),
                        action_desc.clone(),
                        AuditOutcome::DryRunMatched,
                        format!(
                            "试运行命中锚点「{}」，未实际关闭",
                            matched_anchor.unwrap_or_else(|| "窗口特征".into())
                        ),
                    );
                    Ok(format!("试运行命中规则「{}」", rule.name))
                } else {
                    guard.breaker.record_hit(&rule.id, now);
                    guard.record_audit(
                        rule.id.clone(),
                        rule.name.clone(),
                        snap.process_name.clone(),
                        snap.window_title.clone(),
                        snap.window_class.clone(),
                        action_desc,
                        AuditOutcome::Dismissed,
                        format!(
                            "已静默关闭，匹配锚点「{}」",
                            matched_anchor.unwrap_or_else(|| "窗口特征".into())
                        ),
                    );
                    Ok(format!("已静默拦截「{}」", rule.name))
                }
            }
            MatchDecision::SafetyBlocked {
                rule,
                matched_keyword,
            } => {
                guard.record_audit(
                    rule.id.clone(),
                    rule.name.clone(),
                    snap.process_name.clone(),
                    snap.window_title.clone(),
                    snap.window_class.clone(),
                    "安全护栏放行".into(),
                    AuditOutcome::SkippedSafetyGuard,
                    format!("检测到敏感词「{}」，已自动跳过防止误关", matched_keyword),
                );
                Ok(format!("安全护栏已拦截误判：检测到「{}」", matched_keyword))
            }
            MatchDecision::CircuitBroken { rule, reason } => {
                guard.record_audit(
                    rule.id.clone(),
                    rule.name.clone(),
                    snap.process_name.clone(),
                    snap.window_title.clone(),
                    snap.window_class.clone(),
                    "熔断暂停".into(),
                    AuditOutcome::SkippedCircuitBreaker,
                    reason.clone(),
                );
                Ok(reason)
            }
            MatchDecision::Cooldown { rule_id } => Ok(format!("规则 {} 处于冷却期，跳过重复触发", rule_id)),
            MatchDecision::NoMatch => Ok("当前模拟窗口未命中任何启用规则".into()),
        }
    }

    pub fn open_dashboard(&self, url: &str) {
        #[cfg(target_os = "macos")]
        {
            let _ = Command::new("open").arg(url).spawn();
        }
        #[cfg(target_os = "linux")]
        {
            let _ = Command::new("xdg-open").arg(url).spawn();
        }
    }

    pub fn request_quit(&self) {
        self.quit.store(true, Ordering::SeqCst);
    }
}

pub fn start_sim_platform(
    state: Arc<Mutex<AppState>>,
    dashboard_url: String,
    open_ui_on_start: bool,
) -> (SimHandle, Box<dyn FnOnce()>) {
    let quit = Arc::new(AtomicBool::new(false));
    let handle = SimHandle {
        state,
        quit: quit.clone(),
    };

    if open_ui_on_start {
        handle.open_dashboard(&dashboard_url);
    }

    let runner = Box::new(move || {
        while !quit.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(200));
        }
    });

    (handle, runner)
}

pub fn curl_get_text(url: &str) -> Result<String, String> {
    let output = Command::new("curl")
        .args(["-fsSL", "--max-time", "15", "--max-filesize", "2097152", url])
        .output()
        .map_err(|e| format!("无法调用 curl 获取订阅: {}", e))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("订阅下载失败: {}", stderr.trim()));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("订阅内容不是有效 UTF-8: {}", e))
}

fn mock_baidu_vip_modal() -> WindowSnapshot {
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
                node_id: "sim-1".into(),
                control_type: "Text".into(),
                name: "开通超级会员，畅享极速下载体验与 5T 空间".into(),
                automation_id: "vipPromoTitle".into(),
                class_name: "Static".into(),
                bounds: RectBox {
                    left: 420,
                    top: 260,
                    right: 840,
                    bottom: 300,
                },
                supports_invoke: false,
                supports_window_close: false,
                supports_legacy_default: false,
                is_enabled: true,
                is_offscreen: false,
            },
            UiNode {
                node_id: "sim-2".into(),
                control_type: "Button".into(),
                name: "立即开通 SVIP".into(),
                automation_id: "btnBuySvip".into(),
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
                node_id: "sim-3".into(),
                control_type: "Button".into(),
                name: "暂不开通".into(),
                automation_id: "btnCloseVipModal".into(),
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

fn mock_baidu_delete_confirm() -> WindowSnapshot {
    let mut snap = mock_baidu_vip_modal();
    snap.nodes.push(UiNode {
        node_id: "sim-danger".into(),
        control_type: "Text".into(),
        name: "确认要彻底删除选中的项目资料吗？".into(),
        automation_id: "confirmDeleteText".into(),
        class_name: "Static".into(),
        bounds: RectBox {
            left: 430,
            top: 330,
            right: 810,
            bottom: 370,
        },
        supports_invoke: false,
        supports_window_close: false,
        supports_legacy_default: false,
        is_enabled: true,
        is_offscreen: false,
    });
    snap
}

fn mock_wps_corner_popup() -> WindowSnapshot {
    WindowSnapshot {
        hwnd: 0x2002,
        pid: 7788,
        process_name: "wpsnotify.exe".into(),
        window_class: "WpsPromoToastWnd".into(),
        window_title: "WPS超级会员限时特惠".into(),
        bounds: RectBox {
            left: 1460,
            top: 720,
            right: 1880,
            bottom: 1020,
        },
        is_popup_style: true,
        is_tool_window: true,
        has_owner: false,
        is_likely_main_window: false,
        nodes: vec![UiNode {
            node_id: "wps-1".into(),
            control_type: "Text".into(),
            name: "稻壳会员年卡限时 5 折".into(),
            automation_id: "promoText".into(),
            class_name: "Static".into(),
            bounds: RectBox {
                left: 1490,
                top: 780,
                right: 1840,
                bottom: 830,
            },
            supports_invoke: false,
            supports_window_close: false,
            supports_legacy_default: false,
            is_enabled: true,
            is_offscreen: false,
        }],
    }
}

fn mock_xunlei_popup() -> WindowSnapshot {
    WindowSnapshot {
        hwnd: 0x3003,
        pid: 9012,
        process_name: "ThunderPlatform.exe".into(),
        window_class: "XLPromoPopup".into(),
        window_title: "迅雷超级会员极速加速".into(),
        bounds: RectBox {
            left: 1480,
            top: 740,
            right: 1890,
            bottom: 1030,
        },
        is_popup_style: true,
        is_tool_window: true,
        has_owner: false,
        is_likely_main_window: false,
        nodes: vec![],
    }
}
