use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::RwLock;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualRule {
    pub id: String,
    pub name: String,
    pub app_name: String,
    pub process_name: String,
    pub window_class: String,
    pub enabled: bool,
    pub pointer: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualState {
    pub ok: bool,
    pub available: bool,
    pub learning: bool,
    #[serde(default)]
    pub message: String,
    pub rules: Vec<VisualRule>,
}

impl VisualState {
    fn unavailable(message: String) -> Self {
        Self { ok: true, available: false, learning: false, message, rules: Vec::new() }
    }

    #[cfg(windows)]
    pub fn targets(&self, process: &str) -> bool {
        self.available && self.rules.iter().any(|rule| rule.enabled &&
            crate::engine::normalize_process_name(&rule.process_name) == process)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg(windows)]
pub struct VisualHit {
    pub matched: bool,
    #[serde(default)]
    pub checked: bool,
    pub outcome: String,
    #[serde(default)]
    pub rule_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

// A lost IPC response may follow a real click. In that window only observe
// until a fresh foreground capture shows that the card has disappeared.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg(any(windows, test))]
pub enum Claim { Seen, Uncertain }

#[derive(Default)]
#[cfg(any(windows, test))]
pub struct WindowClaims(std::collections::HashMap<usize, (u32, Claim, u8)>);

#[cfg(any(windows, test))]
impl WindowClaims {
    pub fn get(&self, hwnd: usize, pid: u32) -> Option<Claim> {
        self.0.get(&hwnd).and_then(|&(owner, claim, _)| (owner == pid).then_some(claim))
    }

    pub fn record(&mut self, hwnd: usize, pid: u32, matched: Option<bool>) {
        match matched {
            None => { self.0.insert(hwnd, (pid, Claim::Uncertain, 0)); }
            Some(true) => {
                let claim = self.get(hwnd, pid).unwrap_or(Claim::Seen);
                self.0.insert(hwnd, (pid, claim, 0));
            }
            Some(false) => {
                if let Some((owner, _, missing)) = self.0.get_mut(&hwnd) {
                    if *owner == pid && *missing == 0 {
                        *missing = 1;
                    } else {
                        self.0.remove(&hwnd);
                    }
                }
            }
        }
    }

    #[cfg(windows)]
    pub fn retain(&mut self, mut still_exists: impl FnMut(usize) -> bool) {
        self.0.retain(|hwnd, _| still_exists(*hwnd));
    }

    #[cfg(windows)]
    pub fn worker_restarted(&mut self) {
        for (_, claim, missing) in self.0.values_mut() {
            *claim = Claim::Uncertain;
            *missing = 0;
        }
    }
}

pub struct VisualHub {
    state: RwLock<VisualState>,
    #[cfg(windows)]
    connection: std::sync::Mutex<ipc::Session>,
    #[cfg(windows)]
    pub generation: std::sync::atomic::AtomicU64,
}

impl VisualHub {
    pub fn new(data_dir: &Path) -> Self {
        #[cfg(windows)]
        let message = "正在连接截图组件";
        #[cfg(not(windows))]
        let message = "截图学习与实机点击需要在 Windows 上使用";
        let _ = data_dir;
        Self {
            state: RwLock::new(VisualState::unavailable(message.into())),
            #[cfg(windows)]
            connection: std::sync::Mutex::new(ipc::Session::new(data_dir)),
            #[cfg(windows)]
            generation: std::sync::atomic::AtomicU64::new(0),
        }
    }

    pub fn cached(&self) -> VisualState { self.state.read().unwrap().clone() }

    #[cfg(windows)]
    pub fn poll_state(&self) {
        let needs = {
            let current = self.state.read().unwrap();
            current.learning || !current.available
        };
        if needs {
            if let Ok(mut session) = self.connection.try_lock() {
                if session.due() { self.refresh(&mut session); }
            }
        }
    }

    #[cfg(windows)]
    fn refresh(&self, session: &mut ipc::Session) {
        let result = session.call(&json!({"op":"state"})).and_then(|value|
            serde_json::from_value::<VisualState>(value).map_err(|e| format!("截图状态无效：{e}")));
        self.generation.store(session.generation, std::sync::atomic::Ordering::Release);
        let next = match result {
            Ok(state) => state,
            Err(message) => VisualState::unavailable(message),
        };
        session.last_check = Some(std::time::Instant::now());
        session.recheck_delay = if next.learning { std::time::Duration::from_millis(400) }
            else { std::time::Duration::from_secs(5) };
        *self.state.write().unwrap() = next;
    }

    pub fn command(&self, cmd: Value) -> Result<Value, String> {
        #[cfg(not(windows))]
        {
            let _ = cmd;
            Err(self.cached().message)
        }
        #[cfg(windows)]
        {
            let mut session = self.connection.lock().unwrap();
            let response = session.call(&cmd);
            self.refresh(&mut session);
            response
        }
    }

    #[cfg(windows)]
    pub fn scan(&self, hwnd: usize, dry_run: bool, revision: u64, probe: bool) -> Result<VisualHit, String> {
        let mut session = self.connection.lock().unwrap();
        let reply = session.call(&json!({"op":"scan", "hwnd":hwnd, "dryRun":dry_run || probe,
            "revision":revision, "probe":probe}));
        match reply.and_then(|v| serde_json::from_value(v).map_err(|e| format!("截图扫描返回无效：{e}"))) {
            Ok(hit) => Ok(hit),
            Err(error) => {
                *self.state.write().unwrap() = VisualState::unavailable(error.clone());
                session.last_check = Some(std::time::Instant::now());
                session.recheck_delay = std::time::Duration::from_secs(5);
                Err(error)
            }
        }
    }

    #[cfg(windows)]
    pub fn shutdown(&self) {
        self.connection.lock().unwrap().close();
    }
}

// Convert a small, fixed set of public commands to worker messages.
// Scan handles and child process commands are private to the native watcher.
pub fn web_command(op: &str, body: &[u8]) -> Result<Value, String> {
    let data: Value = if body.is_empty() { json!({}) }
        else { serde_json::from_slice(body).map_err(|_| "请求格式无效")? };
    let id = || data.get("id").and_then(Value::as_str)
        .filter(|id| !id.is_empty() && id.len() <= 128).ok_or("缺少有效规则 ID");
    match op {
        "learn" => match data["mode"].as_str() {
            Some(mode @ ("hotkey" | "timer")) => Ok(json!({"op":op,"mode":mode})),
            _ => Err("请选择快捷键或倒计时取样".into()),
        },
        "set" => {
            let mut cmd = json!({"op":op, "id": id()?});
            for key in ["enabled", "pointer"] {
                if let Some(value) = data.get(key) {
                    cmd[key] = json!(value.as_bool().ok_or("开关值无效")?);
                }
            }
            if cmd.get("enabled").is_none() && cmd.get("pointer").is_none() {
                return Err("缺少规则开关".into());
            }
            Ok(cmd)
        }
        "delete" => Ok(json!({"op":op, "id":id()?})),
        "cancel" | "demo" => Ok(json!({"op":op})),
        _ => Err("未知的截图操作".into()),
    }
}

#[cfg(any(windows, test))]
mod ipc {
    use serde_json::Value;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{self, Sender};
    use std::thread;
    use std::time::{Duration, Instant};

    // The I/O thread owns both pipe ends. A deadline applies to the entire exchange,
    // including a pipe write to a suspended worker. A timed-out command is never replayed.
    pub(super) struct Pipe {
        child: Child,
        tx: Option<Sender<(Vec<u8>, Sender<Result<Value, String>>)>>,
    }

    impl Pipe {
        pub(super) fn spawn(command: &mut Command) -> Result<Self, String> {
            let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
                .spawn().map_err(|e| format!("无法启动截图组件：{e}"))?;
            let mut input = child.stdin.take().unwrap();
            let mut output = BufReader::new(child.stdout.take().unwrap());
            let (tx, rx) = mpsc::channel::<(Vec<u8>, Sender<Result<Value, String>>)>();
            thread::spawn(move || {
                for (request, done) in rx {
                    let reply = (|| -> Result<Value, String> {
                        input.write_all(&request).and_then(|_| input.flush())
                            .map_err(|e| format!("无法发送截图命令：{e}"))?;
                        let mut line = Vec::new();
                        output.by_ref().take(4 * 1024 * 1024).read_until(b'\n', &mut line)
                            .map_err(|e| format!("无法读取截图组件：{e}"))?;
                        if line.last() != Some(&b'\n') { return Err("截图组件退出或响应不完整".into()); }
                        let json = line.strip_prefix(&[0xef,0xbb,0xbf]).unwrap_or(&line);
                        serde_json::from_slice(json).map_err(|e| format!("截图组件响应无效：{e}"))
                    })();
                    let failed = reply.is_err();
                    let _ = done.send(reply);
                    if failed { break; }
                }
            });
            Ok(Self { child, tx: Some(tx) })
        }

        pub(super) fn exchange(&self, data: &Value, timeout: Duration) -> Result<Value, String> {
            let mut line = serde_json::to_vec(data).map_err(|e| e.to_string())?;
            line.push(b'\n');
            let (respond, receive) = mpsc::channel();
            self.tx.as_ref().ok_or("截图组件已退出")?.send((line, respond)).map_err(|_| "截图组件已退出")?;
            receive.recv_timeout(timeout).map_err(|_| "截图组件没有及时响应，已停止本次操作".to_string())?
        }

        #[cfg(windows)]
        fn finish(mut self) {
            // The idle I/O thread owns stdin. Dropping its sender signals EOF so
            // the worker can dismiss its editor and practice window cleanly.
            self.tx.take();
            let deadline = Instant::now() + Duration::from_millis(600);
            while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(15));
            }
        }
    }

    impl Drop for Pipe {
        fn drop(&mut self) {
            self.tx.take();
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    #[cfg(windows)]
    pub(super) struct Session {
        directory: std::path::PathBuf,
        pipe: Option<Pipe>,
        closed: bool,
        pub(super) last_check: Option<Instant>,
        pub(super) recheck_delay: Duration,
        pub(super) generation: u64,
    }

    #[cfg(windows)]
    impl Session {
        pub(super) fn new(data_dir: &std::path::Path) -> Self {
            Self { directory: data_dir.join("visual"), pipe: None, closed: false,
                last_check: None, recheck_delay: Duration::from_secs(0), generation: 0 }
        }
        pub(super) fn due(&self) -> bool {
            self.last_check.is_none_or(|t| t.elapsed() >= self.recheck_delay)
        }
        pub(super) fn call(&mut self, data: &Value) -> Result<Value, String> {
            use std::os::windows::process::CommandExt;
            if self.closed { return Err("QuietDesk 正在退出".into()); }
            let starting = self.pipe.is_none();
            if starting {
                let path = std::env::current_exe().map_err(|e| e.to_string())?;
                let file = path.with_file_name("components").join("VisualWorker.exe");
                let mut command = Command::new(file);
                command.arg("--worker").arg(&self.directory).creation_flags(0x08000000);
                self.pipe = Some(Pipe::spawn(&mut command)?);
                self.generation = self.generation.wrapping_add(1);
            }
            // Loading the desktop framework and fonts on first use can be slow.
            // No action is replayed after a timeout.
            let timeout = if starting && data["op"] == "state" { 15 } else { 4 };
            let response = self.pipe.as_ref().unwrap().exchange(data, Duration::from_secs(timeout));
            let value = match response {
                Ok(value) => value,
                Err(error) => { self.pipe.take(); return Err(error); }
            };
            if value["ok"].as_bool() != Some(true) {
                return Err(value["error"].as_str().or(value["message"].as_str())
                    .unwrap_or("截图组件未完成操作").into());
            }
            Ok(value)
        }
        pub(super) fn close(&mut self) {
            self.closed = true;
            if let Some(pipe) = self.pipe.take() { pipe.finish(); }
        }
    }

    #[cfg(all(test,unix))]
    #[test]
    fn real_pipe_orders_responses_and_stops_stalled_child() {
        use serde_json::json;
        let mut bash = Command::new("/bin/sh");
        bash.arg("-c").arg(r#"while IFS= read -r line; do case "$line" in *stall*) exec sleep 8;; *) printf '%s\n' "$line";; esac; done"#);
        let pipe = Pipe::spawn(&mut bash).unwrap();
        for n in 0..4 {
            let value = json!({"序号":n});
            assert_eq!(pipe.exchange(&value, Duration::from_secs(1)).unwrap(), value);
        }
        let start = Instant::now();
        assert!(pipe.exchange(&json!({"stall":true}), Duration::from_millis(60)).is_err());
        drop(pipe);
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_commands_cannot_dispatch_scan_or_override_the_command_name() {
        assert!(web_command("scan", br#"{"hwnd":12}"#).is_err());
        assert_eq!(web_command("demo", br#"{"op":"scan","hwnd":12}"#).unwrap(), json!({"op":"demo"}));
        assert!(web_command("set", br#"{"id":"x","pointer":"yes"}"#).is_err());
        assert!(web_command("set", br#"{"id":"x"}"#).is_err());
        assert_eq!(web_command("set", br#"{"id":"x","enabled":false}"#).unwrap()["enabled"], false);
    }
    #[test]
    fn lost_scan_reply_reserves_only_that_window_until_two_fresh_negative_frames() {
        let mut claims = WindowClaims::default();
        claims.record(123, 4, None);
        assert!(claims.get(123, 4) == Some(Claim::Uncertain));
        claims.record(123, 4, Some(true));
        assert!(claims.get(123, 4) == Some(Claim::Uncertain));
        assert!(claims.get(123, 8).is_none());
        claims.record(123, 4, Some(false));
        assert!(claims.get(123, 4) == Some(Claim::Uncertain));
        claims.record(123, 4, Some(false));
        assert!(claims.get(123, 4).is_none());
        claims.record(123, 8, Some(true));
        assert!(claims.get(123, 8) == Some(Claim::Seen));
    }
    #[cfg(not(windows))]
    #[test]
    fn native_visual_capture_is_unavailable_in_the_simulator() {
        let bridge = VisualHub::new(std::path::Path::new("."));
        assert!(!bridge.cached().available);
        assert!(bridge.command(json!({"op":"learn","mode":"timer"})).is_err());
    }
}
