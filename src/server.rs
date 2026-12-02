use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::Rule;
use crate::platform::{http_get_text, now_millis, PlatformHandle};
use crate::storage::AppState;

const DASHBOARD_HTML: &str = include_str!("../ui/index.html");
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfigPatch {
    enabled: Option<bool>,
    auto_detect: Option<bool>,
    dry_run: Option<bool>,
    auto_start: Option<bool>,
    fallback_sweep_ms: Option<u64>,
    global_forbidden_texts: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToggleRuleReq {
    id: String,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToggleAppReq {
    app_name: String,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExclusionReq {
    process_name: String,
    excluded: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImportPackReq {
    json: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddSubReq {
    name: String,
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncSubReq {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DemoReq {
    scenario: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FullStateResponse {
    status: crate::model::EngineStatus,
    config: crate::model::AppConfig,
    rules: Vec<Rule>,
    audit_logs: Vec<crate::model::AuditEvent>,
    last_snapshot: Option<crate::model::InspectorSnapshot>,
}

pub fn generate_session_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::BuildHasher;
    let secret = RandomState::new();
    format!("{:016x}{:016x}", secret.hash_one(0u8), secret.hash_one(1u8))
}

pub fn bind_local_server(preferred_port: u16) -> Result<(TcpListener, u16), String> {
    let addr = format!("127.0.0.1:{}", preferred_port);
    let listener = TcpListener::bind(&addr)
        .or_else(|_| TcpListener::bind("127.0.0.1:0"))
        .map_err(|e| format!("无法监听本地端口: {}", e))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("无法获取本地端口: {}", e))?
        .port();
    Ok((listener, port))
}

pub fn spawn_server_thread(
    listener: TcpListener,
    port: u16,
    token: String,
    state: Arc<Mutex<AppState>>,
    platform: PlatformHandle,
) {
    let allowed_origin = format!("http://127.0.0.1:{}", port);
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let state_c = state.clone();
            let platform_c = platform.clone();
            let token_c = token.clone();
            let origin_c = allowed_origin.clone();
            thread::spawn(move || {
                let _ = handle_connection(stream, &token_c, &origin_c, state_c, platform_c);
            });
        }
    });
}

fn handle_connection(
    mut stream: TcpStream,
    token: &str,
    allowed_origin: &str,
    state: Arc<Mutex<AppState>>,
    platform: PlatformHandle,
) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let raw_target = parts.next().unwrap_or("/").to_string();

    let mut headers: HashMap<String, String> = HashMap::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    // Reject cross-origin requests from random websites
    if let Some(origin) = headers.get("origin") {
        if origin != allowed_origin {
            return send_json(
                &mut stream,
                403,
                &json!({ "error": "禁止跨站访问本地控制接口" }),
            );
        }
    }

    let content_length: usize = headers
        .get("content-length")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    if content_length > MAX_BODY_BYTES {
        return send_json(&mut stream, 413, &json!({ "error": "请求体超过大小限制" }));
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body)?;
    }

    let (path, query) = match raw_target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw_target.as_str(), ""),
    };

    if method == "GET" && (path == "/" || path == "/index.html") {
        let query_token = parse_query_param(query, "token").unwrap_or_default();
        if query_token != token {
            return send_text(
                &mut stream,
                403,
                "text/plain; charset=utf-8",
                "QuietDesk: 无效的本地访问令牌，请通过托盘图标打开控制面板。",
            );
        }
        let html = DASHBOARD_HTML.replace("__QUIETDESK_TOKEN__", token);
        return send_text(&mut stream, 200, "text/html; charset=utf-8", &html);
    }

    // All /api/* endpoints require valid per-session token header
    if path.starts_with("/api/") {
        let header_token = headers
            .get("x-quietdesk-token")
            .map(String::as_str)
            .unwrap_or("");
        if header_token != token {
            return send_json(&mut stream, 401, &json!({ "error": "会话令牌校验失败" }));
        }
    }

    route_api(&mut stream, &method, path, &body, state, platform)
}

fn route_api(
    stream: &mut TcpStream,
    method: &str,
    path: &str,
    body: &[u8],
    state: Arc<Mutex<AppState>>,
    platform: PlatformHandle,
) -> std::io::Result<()> {
    if method == "GET" && path == "/api/visual/state" {
        return send_json(stream, 200, &platform.visual.cached());
    }
    if method == "POST" {
        if let Some(op) = path.strip_prefix("/api/visual/") {
            let command = match crate::visual::web_command(op, body) {
                Ok(value) => value,
                Err(error) => return send_json(stream, 400, &json!({"error":error})),
            };
            return match platform.visual_command(&state, command) {
                Ok(value) => send_json(stream, 200, &value),
                Err(error) => send_json(stream, 409, &json!({"error":error})),
            };
        }
    }
    // A successful policy change acknowledges all preceding dispatches. State reads,
    // UI rendering, and network subscription fetches never hold this action lane.
    let changes_policy = (method == "POST" && matches!(path, "/api/config" | "/api/rules" |
        "/api/rules/toggle" | "/api/rules/toggle-app" | "/api/rules/import" | "/api/breaker/reset" | "/api/auto/exclusion")) ||
        (method == "DELETE" && (path.starts_with("/api/rules/") || path.starts_with("/api/subscriptions/")));
    let _lane = if changes_policy {
        match platform.lane.enter() {
            Ok(mut lock) => { *lock = lock.wrapping_add(1); Some(lock) }
            Err(error) => return send_json(stream, 409, &json!({"error":error})),
        }
    } else { None };
    match (method, path) {
        ("GET", "/api/state") => {
            let mut guard = state.lock().unwrap();
            let now = now_millis();
            let resp = FullStateResponse {
                status: guard.status(now),
                config: guard.config.clone(),
                rules: guard.effective_rules(),
                audit_logs: guard.audit_logs.iter().cloned().collect(),
                last_snapshot: guard.last_snapshot.clone(),
            };
            drop(guard);
            send_json(stream, 200, &resp)
        }
        ("POST", "/api/config") => {
            let patch: ConfigPatch = match serde_json::from_slice(body) {
                Ok(p) => p,
                Err(e) => return send_json(stream, 400, &json!({ "error": format!("参数错误: {}", e) })),
            };

            if let Some(auto_start) = patch.auto_start {
                if let Err(e) = platform.set_auto_start(auto_start) {
                    return send_json(stream, 500, &json!({ "error": e }));
                }
            }

            {
                let mut guard = state.lock().unwrap();
                if let Some(enabled) = patch.enabled {
                    guard.config.enabled = enabled;
                }
                if let Some(auto_detect) = patch.auto_detect {
                    guard.config.auto_detect = auto_detect;
                }
                if let Some(dry_run) = patch.dry_run {
                    guard.config.dry_run = dry_run;
                }
                if let Some(ms) = patch.fallback_sweep_ms {
                    guard.config.fallback_sweep_ms = ms.clamp(400, 10_000);
                }
                if let Some(forbidden) = patch.global_forbidden_texts {
                    guard.config.global_forbidden_texts = forbidden
                        .into_iter()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                }
                guard.save_config();
            }
            platform.notify_state_changed();
            send_json(stream, 200, &json!({ "ok": true }))
        }
        ("POST", "/api/auto/exclusion") => {
            let req: ExclusionReq = match serde_json::from_slice(body) {
                Ok(req) => req,
                Err(_) => return send_json(stream, 400, &json!({"error":"请提供应用进程名与排除状态"})),
            };
            let result = state.lock().unwrap().set_auto_excluded(&req.process_name, req.excluded);
            match result {
                Ok(()) => send_json(stream, 200, &json!({"ok":true})),
                Err(error) => send_json(stream, 400, &json!({"error":error})),
            }
        }
        ("POST", "/api/rules") => {
            let rule: Rule = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return send_json(stream, 400, &json!({ "error": format!("规则 JSON 格式错误: {}", e) })),
            };
            let res = {
                let mut guard = state.lock().unwrap();
                guard.upsert_user_rule(rule)
            };
            match res {
                Ok(saved) => {
                    platform.notify_state_changed();
                    send_json(stream, 200, &json!({ "ok": true, "rule": saved }))
                }
                Err(e) => send_json(stream, 400, &json!({ "error": e })),
            }
        }
        ("POST", "/api/rules/toggle") => {
            let req: ToggleRuleReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return send_json(stream, 400, &json!({ "error": format!("参数错误: {}", e) })),
            };
            if let Some(id) = req.id.strip_prefix("visual:") {
                // This route already owns the policy lane.
                return match platform.visual.command(json!({"op":"set", "id":id, "enabled":req.enabled})) {
                    Ok(value) => send_json(stream, 200, &value),
                    Err(error) => send_json(stream, 400, &json!({"error":error})),
                };
            }
            let ok = {
                let mut guard = state.lock().unwrap();
                guard.set_rule_enabled(&req.id, req.enabled)
            };
            if ok {
                platform.notify_state_changed();
                send_json(stream, 200, &json!({ "ok": true }))
            } else {
                send_json(stream, 404, &json!({ "error": "未找到对应规则" }))
            }
        }
        ("POST", "/api/rules/toggle-app") => {
            let req: ToggleAppReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return send_json(stream, 400, &json!({ "error": format!("参数错误: {}", e) })),
            };
            let updated = {
                let mut guard = state.lock().unwrap();
                guard.set_app_enabled(&req.app_name, req.enabled)
            };
            if updated > 0 {
                platform.notify_state_changed();
                send_json(stream, 200, &json!({ "ok": true, "updated": updated }))
            } else {
                send_json(stream, 404, &json!({ "error": "未找到对应应用规则" }))
            }
        }
        ("POST", "/api/rules/import") => {
            let req: ImportPackReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return send_json(stream, 400, &json!({ "error": format!("参数错误: {}", e) })),
            };
            let res = {
                let mut guard = state.lock().unwrap();
                guard.import_rule_pack(&req.json)
            };
            match res {
                Ok(count) => send_json(stream, 200, &json!({ "ok": true, "imported": count })),
                Err(e) => send_json(stream, 400, &json!({ "error": e })),
            }
        }
        ("GET", "/api/rules/export") => {
            let pack = {
                let guard = state.lock().unwrap();
                guard.export_user_pack()
            };
            send_json(stream, 200, &pack)
        }
        ("POST", "/api/breaker/reset") => {
            {
                let mut guard = state.lock().unwrap();
                guard.breaker.reset_all();
            }
            send_json(stream, 200, &json!({ "ok": true }))
        }
        ("POST", "/api/picker/start") => match platform.start_picker() {
            Ok(()) => send_json(stream, 200, &json!({ "ok": true })),
            Err(e) => send_json(stream, 409, &json!({ "error": e })),
        },
        ("POST", "/api/subscriptions") => {
            let req: AddSubReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return send_json(stream, 400, &json!({ "error": format!("参数错误: {}", e) })),
            };
            let sub = {
                let mut guard = state.lock().unwrap();
                match guard.add_subscription(req.name, req.url) {
                    Ok(s) => s,
                    Err(e) => return send_json(stream, 400, &json!({ "error": e })),
                }
            };
            let sync_msg = match http_get_text(&sub.url) {
                Ok(text) => {
                    let mut lane = match platform.lane.enter() {
                        Ok(lane) => lane,
                        Err(e) => return send_json(stream, 409, &json!({ "error": e })),
                    };
                    let mut guard = state.lock().unwrap();
                    match guard.apply_subscription_pack(&sub.id, &text) {
                        Ok(n) => {
                            *lane = lane.wrapping_add(1);
                            format!("订阅已添加并同步 {} 条规则", n)
                        }
                        Err(e) => {
                            guard.set_subscription_error(&sub.id, e.clone());
                            format!("已添加订阅，但解析失败: {}", e)
                        }
                    }
                }
                Err(e) => {
                    let mut guard = state.lock().unwrap();
                    guard.set_subscription_error(&sub.id, e.clone());
                    format!("已添加订阅，但首次拉取失败: {}", e)
                }
            };
            send_json(stream, 200, &json!({ "ok": true, "subscription": sub, "message": sync_msg }))
        }
        ("POST", "/api/subscriptions/sync") => {
            let req: SyncSubReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return send_json(stream, 400, &json!({ "error": format!("参数错误: {}", e) })),
            };
            let url = {
                let guard = state.lock().unwrap();
                guard
                    .config
                    .subscriptions
                    .iter()
                    .find(|s| s.id == req.id)
                    .map(|s| s.url.clone())
            };
            let Some(url) = url else {
                return send_json(stream, 404, &json!({ "error": "未找到该订阅" }));
            };
            match http_get_text(&url) {
                Ok(text) => {
                    let mut lane = match platform.lane.enter() {
                        Ok(lane) => lane,
                        Err(e) => return send_json(stream, 409, &json!({ "error": e })),
                    };
                    let mut guard = state.lock().unwrap();
                    match guard.apply_subscription_pack(&req.id, &text) {
                        Ok(n) => {
                            *lane = lane.wrapping_add(1);
                            send_json(stream, 200, &json!({ "ok": true, "ruleCount": n }))
                        }
                        Err(e) => {
                            guard.set_subscription_error(&req.id, e.clone());
                            send_json(stream, 400, &json!({ "error": e }))
                        }
                    }
                }
                Err(e) => {
                    let mut guard = state.lock().unwrap();
                    guard.set_subscription_error(&req.id, e.clone());
                    send_json(stream, 502, &json!({ "error": e }))
                }
            }
        }
        ("POST", "/api/logs/clear") => {
            {
                let mut guard = state.lock().unwrap();
                guard.audit_logs.clear();
            }
            send_json(stream, 200, &json!({ "ok": true }))
        }
        ("POST", "/api/demo/trigger") => {
            let req: DemoReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return send_json(stream, 400, &json!({ "error": format!("参数错误: {}", e) })),
            };
            match platform.trigger_demo_popup(&req.scenario) {
                Ok(msg) => send_json(stream, 200, &json!({ "ok": true, "message": msg })),
                Err(e) => send_json(stream, 400, &json!({ "error": e })),
            }
        }
        ("POST", "/api/quit") => {
            let _dispatch = platform.lane.enter().ok();
            let _ = send_json(stream, 200, &json!({ "ok": true }));
            platform.request_quit();
            Ok(())
        }
        ("DELETE", p) if p.starts_with("/api/rules/") => {
            let id = url_decode(&p["/api/rules/".len()..]);
            let removed = {
                let mut guard = state.lock().unwrap();
                guard.delete_user_rule(&id)
            };
            if removed {
                send_json(stream, 200, &json!({ "ok": true }))
            } else {
                send_json(
                    stream,
                    400,
                    &json!({ "error": "仅支持删除自定义规则，内置规则请使用开关禁用" }),
                )
            }
        }
        ("DELETE", p) if p.starts_with("/api/subscriptions/") => {
            let id = url_decode(&p["/api/subscriptions/".len()..]);
            let removed = {
                let mut guard = state.lock().unwrap();
                guard.delete_subscription(&id)
            };
            if removed {
                send_json(stream, 200, &json!({ "ok": true }))
            } else {
                send_json(stream, 404, &json!({ "error": "未找到对应订阅" }))
            }
        }
        _ => send_json(stream, 404, &json!({ "error": "接口不存在" })),
    }
}

fn send_json<T: Serialize>(stream: &mut TcpStream, status: u16, value: &T) -> std::io::Result<()> {
    let body = serde_json::to_string(value).unwrap_or_else(|_| "{}".into());
    send_text(stream, status, "application/json; charset=utf-8", &body)
}

fn send_text(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        _ => "OK",
    };
    let resp = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n{}",
        status,
        reason,
        content_type,
        body.len(),
        body
    );
    stream.write_all(resp.as_bytes())?;
    stream.flush()
}

fn parse_query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(url_decode(v));
            }
        }
    }
    None
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[allow(dead_code)]
fn _keep_value_imported(_: Value) {}
