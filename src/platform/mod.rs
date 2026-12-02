use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::visual::VisualHub;

use crate::storage::AppState;

#[cfg(windows)]
pub mod ocr;
#[cfg(windows)]
pub mod windows_engine;

#[cfg(not(windows))]
pub mod sim_backend;

pub fn now_millis() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// Serialize physical actions with settings changes, without blocking dashboard reads.
#[derive(Default)]
pub struct ActionLane(Mutex<u64>);

impl ActionLane {
    pub fn enter(&self) -> Result<MutexGuard<'_, u64>, String> {
        let start = Instant::now();
        loop {
            if let Ok(lock) = self.0.try_lock() { return Ok(lock); }
            if start.elapsed() >= Duration::from_secs(5) {
                return Err("当前识别操作尚未结束，请稍后重试".into());
            }
            std::thread::sleep(Duration::from_millis(8));
        }
    }
}

#[derive(Clone)]
pub struct PlatformHandle {
    pub visual: Arc<VisualHub>,
    pub lane: Arc<ActionLane>,
    #[cfg(windows)]
    inner: windows_engine::WindowsHandle,
    #[cfg(not(windows))]
    inner: sim_backend::SimHandle,
}

impl PlatformHandle {
    pub fn visual_command(&self, state: &Mutex<AppState>, command: serde_json::Value) -> Result<serde_json::Value, String> {
        let mut lane = self.lane.enter()?;
        if command["op"] == "learn" && state.lock().unwrap().picker_active {
            return Err("请先结束准星拾取".into());
        }
        let changes_rules = command["op"] != "demo";
        let response = self.visual.command(command)?;
        if changes_rules { *lane = lane.wrapping_add(1); }
        Ok(response)
    }

    pub fn start_picker(&self) -> Result<(), String> {
        self.inner.start_picker()
    }

    pub fn notify_state_changed(&self) {
        self.inner.notify_state_changed();
    }

    pub fn set_auto_start(&self, enabled: bool) -> Result<(), String> {
        self.inner.set_auto_start(enabled)
    }

    pub fn trigger_demo_popup(&self, scenario: &str) -> Result<String, String> {
        self.inner.trigger_demo_popup(scenario)
    }

    #[allow(dead_code)]
    pub fn open_dashboard(&self, url: &str) {
        self.inner.open_dashboard(url);
    }

    pub fn request_quit(&self) {
        self.inner.request_quit();
    }
}

pub fn check_single_instance_or_activate() -> bool {
    #[cfg(windows)]
    {
        windows_engine::check_single_instance_or_activate()
    }
    #[cfg(not(windows))]
    {
        true
    }
}

pub fn start_platform(
    state: Arc<Mutex<AppState>>,
    dashboard_url: String,
    open_ui_on_start: bool,
) -> (PlatformHandle, Box<dyn FnOnce()>) {
    let visual = Arc::new(VisualHub::new(&state.lock().unwrap().data_dir));
    let lane = Arc::new(ActionLane::default());
    #[cfg(windows)]
    {
        let (handle, runner) =
            windows_engine::start_windows_platform(state, dashboard_url, open_ui_on_start, visual.clone(), lane.clone());
        (PlatformHandle { inner: handle, visual, lane }, runner)
    }
    #[cfg(not(windows))]
    {
        let (handle, runner) =
            sim_backend::start_sim_platform(state, dashboard_url, open_ui_on_start);
        (PlatformHandle { inner: handle, visual, lane }, runner)
    }
}

pub fn http_get_text(url: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        windows_engine::winhttp_get_text(url)
    }
    #[cfg(not(windows))]
    {
        sim_backend::curl_get_text(url)
    }
}
