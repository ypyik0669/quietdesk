#[path = "auto_windows.rs"]
mod auto_windows;

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use chrono::Local;
use windows::core::{w, Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, BOOL, COLORREF, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND,
    LPARAM, LRESULT, MAX_PATH, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateBitmap, CreateDIBSection, CreateSolidBrush, DeleteObject, EndPaint, FillRect,
    FrameRect, GetDC, InvalidateRect, ReleaseDC, ScreenToClient, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBRUSH, PAINTSTRUCT,
};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationLegacyIAccessiblePattern, IUIAutomationWindowPattern, SetWinEventHook,
    UnhookWinEvent, HWINEVENTHOOK, UIA_ButtonControlTypeId, UIA_CustomControlTypeId,
    UIA_DataItemControlTypeId, UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_GroupControlTypeId,
    UIA_HyperlinkControlTypeId, UIA_ImageControlTypeId, UIA_InvokePatternId,
    UIA_LegacyIAccessiblePatternId, UIA_ListControlTypeId, UIA_ListItemControlTypeId,
    UIA_PaneControlTypeId, UIA_TextControlTypeId, UIA_TitleBarControlTypeId, UIA_TreeItemControlTypeId,
    UIA_WindowControlTypeId, UIA_WindowPatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, RegisterHotKey, UnregisterHotKey, LASTINPUTINFO,
    MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_ESCAPE, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CallNextHookEx, CreateIconIndirect, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, EnumWindows,
    FindWindowW, GetAncestor, GetClassNameW, GetClientRect, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindow, GetWindowLongW,
    GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsWindow, IsWindowVisible, PostMessageW, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, SetLayeredWindowAttributes, SetWindowPos, SetWindowsHookExW, ShowWindow,
    TrackPopupMenu, TranslateMessage, UnhookWindowsHookEx, WindowFromPoint, EVENT_OBJECT_CREATE,
    EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, GA_ROOT, GWL_EXSTYLE, GWL_STYLE, GW_OWNER, HHOOK,
    HICON, HWND_TOPMOST, ICONINFO, LWA_COLORKEY, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    MSG, OBJID_WINDOW, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, WH_MOUSE_LL, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    WM_APP, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_HOTKEY, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_OVERLAPPEDWINDOW,
    WS_POPUP,
};

use crate::engine::{
    evaluate_window, generate_rule_from_snapshot, normalize_process_name, visual_context_protected, MatchDecision,
};
use crate::model::{
    AuditOutcome, DismissAction, InspectorSnapshot, RectBox, Rule, UiNode, WindowSnapshot,
};
use crate::platform::{now_millis, ActionLane};
use crate::visual::{Claim, VisualHit, VisualHub, WindowClaims};
use crate::storage::AppState;

const TRAY_WINDOW_CLASS: PCWSTR = w!("QuietDeskTrayWindowClass");
const OVERLAY_WINDOW_CLASS: PCWSTR = w!("QuietDeskCrosshairOverlayClass");
const SINGLE_INSTANCE_MUTEX: PCWSTR = w!("Local\\QuietDesk_SingleInstance_Mutex_V1");

const WM_TRAYICON: u32 = WM_APP + 1;
const WM_ACTIVATE_DASHBOARD: u32 = WM_APP + 2;
const WM_REFRESH_TRAY: u32 = WM_APP + 3;
const WM_START_PICKER: u32 = WM_APP + 4;
const WM_QUIT_APP: u32 = WM_APP + 5;

const HOTKEY_PICKER_ID: i32 = 1001;

const MENU_OPEN_DASHBOARD: usize = 2001;
const MENU_START_PICKER: usize = 2002;
const MENU_TOGGLE_DRY_RUN: usize = 2003;
const MENU_TOGGLE_ENABLED: usize = 2004;
const MENU_TOGGLE_AUTOSTART: usize = 2005;
const MENU_EXIT: usize = 2006;

const MAX_UIA_NODES: usize = 120;
const MAX_UIA_DEPTH: usize = 6;
const MAX_CHILDREN_PER_CONTAINER: usize = 28;
const MAX_UIA_BUDGET_MS: u128 = 110;

struct TrayGlobalContext {
    visual: Arc<VisualHub>,
    lane: Arc<ActionLane>,
    state: Arc<Mutex<AppState>>,
    dashboard_url: String,
    event_tx: Mutex<Option<Sender<usize>>>,
    tray_hwnd: AtomicIsize,
    quit: Arc<AtomicBool>,
    picker_running: Arc<AtomicBool>,
    icon_active: AtomicIsize,
    icon_dry_run: AtomicIsize,
    icon_paused: AtomicIsize,
}

static TRAY_CTX: OnceLock<Arc<TrayGlobalContext>> = OnceLock::new();
static FOREGROUND_SEQUENCE: AtomicU64 = AtomicU64::new(0);
static SINGLE_INSTANCE_HANDLE: OnceLock<isize> = OnceLock::new();

// Picker mouse-hook state (only active during interactive crosshair pick session)
// 0 = idle, 1 = waiting, 2 = captured, 3 = cancelled
static PICKER_STATUS: AtomicU8 = AtomicU8::new(0);
static PICKER_X: AtomicI32 = AtomicI32::new(0);
static PICKER_Y: AtomicI32 = AtomicI32::new(0);

#[derive(Clone)]
pub struct WindowsHandle {
    ctx: Arc<TrayGlobalContext>,
}

impl WindowsHandle {
    pub fn start_picker(&self) -> Result<(), String> {
        spawn_picker_thread(self.ctx.clone())
    }

    pub fn notify_state_changed(&self) {
        let hwnd = HWND(self.ctx.tray_hwnd.load(Ordering::SeqCst) as *mut _);
        if !hwnd.0.is_null() {
            unsafe {
                let _ = PostMessageW(hwnd, WM_REFRESH_TRAY, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn set_auto_start(&self, enabled: bool) -> Result<(), String> {
        set_windows_auto_start(enabled)?;
        {
            let mut guard = self.ctx.state.lock().unwrap();
            guard.config.auto_start = enabled;
            guard.save_config();
        }
        self.notify_state_changed();
        Ok(())
    }

    pub fn trigger_demo_popup(&self, _scenario: &str) -> Result<String, String> {
        Err("当前为 Windows 实机守护模式，请直接在目标客户端或用 Ctrl+Shift+X 准星拾取实测".into())
    }

    pub fn open_dashboard(&self, url: &str) {
        let data_dir = {
            let guard = self.ctx.state.lock().unwrap();
            guard.data_dir.clone()
        };
        launch_dashboard_window(url, &data_dir);
    }

    pub fn request_quit(&self) {
        self.ctx.quit.store(true, Ordering::SeqCst);
        let hwnd = HWND(self.ctx.tray_hwnd.load(Ordering::SeqCst) as *mut _);
        if !hwnd.0.is_null() {
            unsafe {
                let _ = PostMessageW(hwnd, WM_QUIT_APP, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub fn check_single_instance_or_activate() -> bool {
    unsafe {
        if let Ok(mutex) = CreateMutexW(None, false, SINGLE_INSTANCE_MUTEX) {
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(mutex);
                for _ in 0..15 {
                    if let Ok(existing) = FindWindowW(TRAY_WINDOW_CLASS, PCWSTR::null()) {
                        if PostMessageW(existing, WM_ACTIVATE_DASHBOARD, WPARAM(0), LPARAM(0)).is_ok() { break; }
                    }
                    thread::sleep(Duration::from_millis(40));
                }
                return false;
            }
            let _ = SINGLE_INSTANCE_HANDLE.set(mutex.0 as isize);
        }
    }
    true
}

pub fn start_windows_platform(
    state: Arc<Mutex<AppState>>,
    dashboard_url: String,
    open_ui_on_start: bool,
    visual: Arc<VisualHub>,
    lane: Arc<ActionLane>,
) -> (WindowsHandle, Box<dyn FnOnce()>) {
    let quit = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<usize>();

    let ctx = Arc::new(TrayGlobalContext {
        visual, lane,
        state: state.clone(),
        dashboard_url: dashboard_url.clone(),
        event_tx: Mutex::new(Some(tx)),
        tray_hwnd: AtomicIsize::new(0),
        quit: quit.clone(),
        picker_running: Arc::new(AtomicBool::new(false)),
        icon_active: AtomicIsize::new(0),
        icon_dry_run: AtomicIsize::new(0),
        icon_paused: AtomicIsize::new(0),
    });
    let _ = TRAY_CTX.set(ctx.clone());

    // Keep framework startup and capture-editor state polling off the detector.
    let visual_ctx = ctx.clone();
    thread::spawn(move || {
        while !visual_ctx.quit.load(Ordering::Acquire) {
            visual_ctx.visual.poll_state();
            thread::sleep(Duration::from_millis(350));
        }
    });

    // Start dedicated background UIA/Win32 evaluation worker thread
    let worker_ctx = ctx.clone();
    thread::spawn(move || {
        watcher_worker_loop(worker_ctx, rx);
    });

    if open_ui_on_start {
        let url_clone = dashboard_url.clone();
        let data_dir = state.lock().unwrap().data_dir.clone();
        let dashboard_quit = quit.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(220));
            if !dashboard_quit.load(Ordering::SeqCst) { launch_dashboard_window(&url_clone, &data_dir); }
        });
    }

    let handle = WindowsHandle { ctx: ctx.clone() };
    let runner = Box::new(move || {
        run_tray_message_loop(ctx.clone());
        ctx.quit.store(true, Ordering::SeqCst);
        ctx.visual.shutdown();
    });

    (handle, runner)
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn create_shield_icon(r: u8, g: u8, b: u8) -> HICON {
    unsafe {
        let size: i32 = 32;
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hdc = GetDC(HWND::default());
        let hbm_color = match CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0) {
            Ok(bm) => bm,
            Err(_) => {
                ReleaseDC(HWND::default(), hdc);
                return HICON::default();
            }
        };
        ReleaseDC(HWND::default(), hdc);

        if !bits.is_null() {
            let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
            for y in 0..size {
                for x in 0..size {
                    let dx = (x as f32 - 15.5) / 13.5;
                    let dy = (y as f32 - 15.5) / 13.5;
                    let in_badge = (dx * dx + dy * dy) <= 1.0;
                    // Draw a crisp white slash-check / quiet badge glyph inside circle
                    let is_glyph = (y >= 14 && y <= 17 && x >= 9 && x <= 22)
                        || ((x - y).abs() <= 1 && x >= 10 && x <= 21);

                    let pixel = if !in_badge {
                        0x0000_0000
                    } else if is_glyph {
                        0xFFFF_FFFFu32
                    } else {
                        (0xFFu32 << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
                    };
                    pixels[(y * size + x) as usize] = pixel;
                }
            }
        }

        let hbm_mask = CreateBitmap(size, size, 1, 1, None);
        let ii = ICONINFO {
            fIcon: BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteObject(hbm_color);
        let _ = DeleteObject(hbm_mask);
        icon
    }
}

fn run_tray_message_loop(ctx: Arc<TrayGlobalContext>) {
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();

        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            hInstance: hinstance,
            lpszClassName: TRAY_WINDOW_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = match CreateWindowExW(
            Default::default(),
            TRAY_WINDOW_CLASS,
            w!("QuietDesk"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            HWND::default(),
            None,
            hinstance,
            None,
        ) {
            Ok(h) => h,
            Err(_) => return,
        };

        ctx.tray_hwnd.store(hwnd.0 as isize, Ordering::SeqCst);
        if ctx.quit.load(Ordering::SeqCst) {
            let _ = DestroyWindow(hwnd);
            return;
        }

        // Pre-build 3 colored status icons
        let active_icon = create_shield_icon(14, 165, 233); // Teal/Sky
        let dry_icon = create_shield_icon(245, 158, 11); // Amber
        let paused_icon = create_shield_icon(148, 163, 184); // Slate
        ctx.icon_active
            .store(active_icon.0 as isize, Ordering::SeqCst);
        ctx.icon_dry_run
            .store(dry_icon.0 as isize, Ordering::SeqCst);
        ctx.icon_paused
            .store(paused_icon.0 as isize, Ordering::SeqCst);

        add_or_update_tray_icon(hwnd, &ctx, true);

        // Global hotkey: Ctrl + Shift + X -> Crosshair Inspector
        let _ = RegisterHotKey(
            hwnd,
            HOTKEY_PICKER_ID,
            MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
            0x58, // 'X'
        );

        // Event-driven WinEventHooks (out-of-context, skip our own process -> near 0% CPU)
        let hook_show: HWINEVENTHOOK = SetWinEventHook(
            EVENT_OBJECT_CREATE,
            EVENT_OBJECT_SHOW,
            None,
            Some(win_event_callback),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        let hook_fg: HWINEVENTHOOK = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(win_event_callback),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if !hook_show.is_invalid() {
            let _ = UnhookWinEvent(hook_show);
        }
        if !hook_fg.is_invalid() {
            let _ = UnhookWinEvent(hook_fg);
        }
        let _ = UnregisterHotKey(hwnd, HOTKEY_PICKER_ID);

        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);

        for ptr in [active_icon, dry_icon, paused_icon] {
            if !ptr.0.is_null() {
                let _ = DestroyIcon(ptr);
            }
        }
        ctx.quit.store(true, Ordering::SeqCst);
    }
}

fn add_or_update_tray_icon(hwnd: HWND, ctx: &TrayGlobalContext, is_add: bool) {
    let (enabled, dry_run, dismissed_today) = {
        let guard = ctx.state.lock().unwrap();
        (
            guard.config.enabled,
            guard.config.dry_run,
            guard.dismissed_today,
        )
    };

    let icon_ptr = if !enabled {
        ctx.icon_paused.load(Ordering::SeqCst)
    } else if dry_run {
        ctx.icon_dry_run.load(Ordering::SeqCst)
    } else {
        ctx.icon_active.load(Ordering::SeqCst)
    };

    let tip_text = if !enabled {
        "QuietDesk · 已暂停拦截".to_string()
    } else if dry_run {
        format!("QuietDesk · 试运行模式 (今日拦截 {})", dismissed_today)
    } else {
        format!("QuietDesk · 静默守护中 (今日拦截 {})", dismissed_today)
    };

    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAYICON,
        hIcon: HICON(icon_ptr as *mut _),
        ..Default::default()
    };

    let wide = to_wide_null(&tip_text);
    let len = wide.len().min(nid.szTip.len() - 1);
    nid.szTip[..len].copy_from_slice(&wide[..len]);

    unsafe {
        let _ = Shell_NotifyIconW(if is_add { NIM_ADD } else { NIM_MODIFY }, &nid);
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAYICON => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                if let Some(ctx) = TRAY_CTX.get() {
                    let data_dir = ctx.state.lock().unwrap().data_dir.clone();
                    launch_dashboard_window(&ctx.dashboard_url, &data_dir);
                }
            } else if ev == WM_RBUTTONUP {
                if let Some(ctx) = TRAY_CTX.get() {
                    show_tray_context_menu(hwnd, ctx);
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE_DASHBOARD => {
            if let Some(ctx) = TRAY_CTX.get() {
                let data_dir = ctx.state.lock().unwrap().data_dir.clone();
                launch_dashboard_window(&ctx.dashboard_url, &data_dir);
            }
            LRESULT(0)
        }
        WM_REFRESH_TRAY => {
            if let Some(ctx) = TRAY_CTX.get() {
                add_or_update_tray_icon(hwnd, ctx, false);
            }
            LRESULT(0)
        }
        WM_START_PICKER => {
            if let Some(ctx) = TRAY_CTX.get() {
                let _ = spawn_picker_thread(ctx.clone());
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            if wparam.0 as i32 == HOTKEY_PICKER_ID {
                if let Some(ctx) = TRAY_CTX.get() {
                    let _ = spawn_picker_thread(ctx.clone());
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = wparam.0 & 0xFFFF;
            if let Some(ctx) = TRAY_CTX.get() {
                match cmd {
                    MENU_OPEN_DASHBOARD => {
                        let data_dir = ctx.state.lock().unwrap().data_dir.clone();
                        launch_dashboard_window(&ctx.dashboard_url, &data_dir);
                    }
                    MENU_START_PICKER => {
                        let _ = spawn_picker_thread(ctx.clone());
                    }
                    MENU_TOGGLE_DRY_RUN => {
                        {
                            let Ok(mut lane) = ctx.lane.enter() else { return LRESULT(0); };
                            *lane = lane.wrapping_add(1);
                            let mut guard = ctx.state.lock().unwrap();
                            guard.config.dry_run = !guard.config.dry_run;
                            guard.save_config();
                        }
                        add_or_update_tray_icon(hwnd, ctx, false);
                    }
                    MENU_TOGGLE_ENABLED => {
                        {
                            let Ok(mut lane) = ctx.lane.enter() else { return LRESULT(0); };
                            *lane = lane.wrapping_add(1);
                            let mut guard = ctx.state.lock().unwrap();
                            guard.config.enabled = !guard.config.enabled;
                            guard.save_config();
                        }
                        add_or_update_tray_icon(hwnd, ctx, false);
                    }
                    MENU_TOGGLE_AUTOSTART => {
                        let next = { !ctx.state.lock().unwrap().config.auto_start };
                        if set_windows_auto_start(next).is_ok() {
                            let mut guard = ctx.state.lock().unwrap();
                            guard.config.auto_start = next;
                            guard.save_config();
                        }
                    }
                    MENU_EXIT => {
                        ctx.quit.store(true, Ordering::SeqCst);
                        let _ = DestroyWindow(hwnd);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_QUIT_APP => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn show_tray_context_menu(hwnd: HWND, ctx: &TrayGlobalContext) {
    let (enabled, dry_run, auto_start) = {
        let guard = ctx.state.lock().unwrap();
        (
            guard.config.enabled,
            guard.config.dry_run,
            guard.config.auto_start,
        )
    };

    let Ok(menu) = CreatePopupMenu() else {
        return;
    };

    let _ = AppendMenuW(menu, MF_STRING, MENU_OPEN_DASHBOARD, w!("打开控制面板"));
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        MENU_START_PICKER,
        w!("准星拾取新规则 (Ctrl+Shift+X)"),
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(
        menu,
        MF_STRING | if dry_run { MF_CHECKED } else { MF_UNCHECKED },
        MENU_TOGGLE_DRY_RUN,
        w!("试运行模式 (仅记录不关闭)"),
    );
    let _ = AppendMenuW(
        menu,
        MF_STRING | if !enabled { MF_CHECKED } else { MF_UNCHECKED },
        MENU_TOGGLE_ENABLED,
        w!("暂停全部拦截"),
    );
    let _ = AppendMenuW(
        menu,
        MF_STRING | if auto_start { MF_CHECKED } else { MF_UNCHECKED },
        MENU_TOGGLE_AUTOSTART,
        w!("开机静默自启"),
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, w!("退出 QuietDesk"));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let _ = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, None);
    let _ = DestroyMenu(menu);
}

unsafe extern "system" fn win_event_callback(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread_id: u32,
    _time: u32,
) {
    if hwnd.0.is_null() || id_object != OBJID_WINDOW.0 {
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND { FOREGROUND_SEQUENCE.fetch_add(1, Ordering::AcqRel); }
    if let Some(ctx) = TRAY_CTX.get() {
        if let Ok(guard) = ctx.event_tx.try_lock() {
            if let Some(ref tx) = *guard {
                let _ = tx.send(hwnd.0 as usize);
            }
        }
    }
}

fn watcher_worker_loop(ctx: Arc<TrayGlobalContext>, rx: mpsc::Receiver<usize>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let uia: Option<IUIAutomation> = unsafe {
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()
    };

    if let Some(client) = uia.as_ref().and_then(|client| client.cast::<windows::Win32::UI::Accessibility::IUIAutomation2>().ok()) {
        unsafe { let _ = client.SetConnectionTimeout(350); let _ = client.SetTransactionTimeout(300); }
    }
    let own_pid = unsafe { GetCurrentProcessId() };
    let mut pid_cache: HashMap<u32, (String, Instant)> = HashMap::new();
    let mut recent_hwnd_eval: HashMap<usize, Instant> = HashMap::new();
    let mut last_sweep = Instant::now();
    // A trained card that owns the foreground window continues to own it until a
    // fresh foreground frame proves it is gone, even if the user switches away.
    let mut visual_claims = WindowClaims::default();
    let mut native_claims: HashMap<usize, (u32, String)> = HashMap::new();
    let mut automatic = auto_windows::Automatic::new();
    let mut last_revision = 0;
    let mut worker_generation = 0;

    while !ctx.quit.load(Ordering::SeqCst) {
        // Wait up to 250ms for an immediate WinEventHook notification
        let mut pending_hwnds: Vec<usize> = Vec::new();
        // Newly shown popups are examined again shortly after they appear.
        let (due_popups, wait) = automatic.due_popups();
        match rx.recv_timeout(if due_popups.is_empty() { wait } else { Duration::from_millis(1) }) {
            Ok(first) => {
                pending_hwnds.push(first);
                while let Ok(more) = rx.try_recv() {
                    if !pending_hwnds.contains(&more) {
                        pending_hwnds.push(more);
                    }
                    if pending_hwnds.len() >= 16 {
                        break;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        if ctx.quit.load(Ordering::SeqCst) { break; }
        let (revision, visual) = {
            let Ok(lane) = ctx.lane.enter() else { continue };
            (*lane, ctx.visual.cached())
        };
        let front = unsafe { GetForegroundWindow().0 as usize };
        let ocr_ready = automatic.tick(front, revision, &ctx);
        if ocr_ready && front != 0 && !pending_hwnds.contains(&front) { pending_hwnds.push(front); }
        for h in due_popups { if !pending_hwnds.contains(&h) { pending_hwnds.push(h); } }
        if revision != last_revision {
            visual_claims = WindowClaims::default();
            native_claims.clear();
            last_revision = revision;
        }
        let generation = ctx.visual.generation.load(Ordering::Acquire);
        if generation != worker_generation {
            visual_claims.worker_restarted();
            worker_generation = generation;
        }
        let (sweep_ms, rules, global_forbidden, auto_on) = {
            let guard = ctx.state.lock().unwrap();
            if !guard.config.enabled || guard.picker_active || visual.learning { continue; }
            (guard.config.fallback_sweep_ms.max(400), guard.effective_rules(), guard.config.global_forbidden_texts.clone(), guard.config.auto_detect)
        };
        let target_procs: HashSet<String> = rules.iter().filter(|r| r.enabled)
            .flat_map(|r| &r.match_criteria.process_names).map(|name| normalize_process_name(name))
            .map(|name| name.strip_suffix(".exe").unwrap_or(&name).to_owned()).collect();
        if !auto_on && target_procs.is_empty() && !visual.rules.iter().any(|r| r.enabled) { continue; }

        // Targeted fallback sweep for visible windows belonging ONLY to whitelisted target processes
        // (catches in-app DuiLib/CEF/Electron VIP overlays that appear inside an existing HWND)
        if last_sweep.elapsed() >= Duration::from_millis(sweep_ms) {
            last_sweep = Instant::now();
            if auto_on || !target_procs.is_empty() {
                for h in enumerate_visible_windows() {
                    if !pending_hwnds.contains(&h) { pending_hwnds.push(h); }
                }
            }
            if auto_on || visual.rules.iter().any(|r| r.enabled) {
                if front != 0 && !pending_hwnds.contains(&front) { pending_hwnds.push(front); }
            }
            visual_claims.retain(|h| unsafe { IsWindow(HWND(h as *mut _)).as_bool() });
            native_claims.retain(|h, _| unsafe { IsWindow(HWND(*h as *mut _)).as_bool() });
            // Prune stale cache entries periodically
            pid_cache.retain(|_, (_, ts)| ts.elapsed() < Duration::from_secs(30));
            recent_hwnd_eval.retain(|_, ts| ts.elapsed() < Duration::from_secs(10));
        }

        for mut raw_hwnd in pending_hwnds {
            if ctx.quit.load(Ordering::SeqCst) {
                break;
            }
            // WinEvents also arrive for child HWNDs, including renderer processes.
            // Resolve them against the trained top-level window before either action.
            let root = unsafe { GetAncestor(HWND(raw_hwnd as *mut _), GA_ROOT) };
            let root_handle = root.0 as usize;
            if root_handle != 0 && root_handle != raw_hwnd {
                let mut root_pid = 0;
                unsafe { GetWindowThreadProcessId(root, Some(&mut root_pid)); }
                if (auto_on && root_handle == front) || visual_claims.get(root_handle, root_pid).is_some() || (!visual.rules.is_empty() &&
                    visual.targets(&normalize_process_name(&resolve_process_name_cached(root_pid, &mut pid_cache)))) {
                    raw_hwnd = root_handle;
                }
            }
            if let Some(ts) = recent_hwnd_eval.get(&raw_hwnd) {
                if ts.elapsed() < Duration::from_millis(160) {
                    continue;
                }
            }

            let hwnd = HWND(raw_hwnd as *mut _);
            if !unsafe { IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() } {
                continue;
            }

            let mut pid: u32 = 0;
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
            }
            if pid == 0 || pid == own_pid {
                continue;
            }

            let process_name = resolve_process_name_cached(pid, &mut pid_cache);
            if process_name.is_empty() {
                continue;
            }

            let norm = normalize_process_name(&process_name);
            let stem = norm.strip_suffix(".exe").unwrap_or(&norm);
            let semantic_target = target_procs.contains(stem);
            let visual_target = visual.targets(&norm) && unsafe { GetForegroundWindow() } == hwnd;
            let claimed = visual_claims.get(raw_hwnd, pid);
            let auto_target = auto_on && raw_hwnd == front && auto_windows::may_inspect(hwnd, &norm)
                && ctx.state.lock().unwrap().auto_allowed(&norm);
            // A promotional popup is examined wherever it appears, not only in the foreground.
            let popup_target = auto_on && claimed.is_none() && auto_windows::popup_candidate(hwnd, pid, &norm)
                && ctx.state.lock().unwrap().auto_allowed(&norm) && automatic.popup_due(raw_hwnd, pid);
            if !visual_target && (!semantic_target || claimed.is_some()) && !auto_target && !popup_target { continue; }
            // A trained action with a lost reply remains the sole owner until its probe can clear it.
            if !visual_target && claimed.is_some() { continue; }
            let has_receipt = automatic.has_receipt(raw_hwnd, pid);
            if has_receipt {
                let dry_run = ctx.state.lock().unwrap().config.dry_run;
                if automatic.holds(hwnd, pid, dry_run, auto_target) { continue; }
            }
            if auto_target && !popup_target && !semantic_target && !visual_target && !has_receipt &&
                !automatic.needs_tree(hwnd, pid, ocr_ready) {continue;}
            if auto_target && !popup_target && !semantic_target && !visual_target && !ocr_ready &&
                recent_hwnd_eval.get(&raw_hwnd).is_some_and(|ts| ts.elapsed() < Duration::from_millis(850)) { continue; }
            if visual_target && recent_hwnd_eval.get(&raw_hwnd).is_some_and(|ts| ts.elapsed() < Duration::from_millis(650)) {
                continue;
            }

            recent_hwnd_eval.insert(raw_hwnd, Instant::now());

            let needs_uia = auto_target || popup_target || visual_target || !global_forbidden.is_empty() || rules.iter().any(|r| {
                r.enabled
                    && r.match_criteria.process_names.iter().any(|p| {
                        let pn = normalize_process_name(p);
                        pn == norm || pn.strip_suffix(".exe").unwrap_or(&pn) == stem
                    })
                    && (r.match_criteria.target.is_some() || !r.safety.forbidden_texts.is_empty()
                        || !r.match_criteria.any_anchors.is_empty()
                        || !r.match_criteria.all_anchors.is_empty()
                        || r.match_criteria.anchor_regex.is_some())
            });

            let (mut snapshot, mut live_elements, mut scopes) = build_window_snapshot(
                hwnd,
                pid,
                &process_name,
                if needs_uia { uia.as_ref() } else { None },
            );

            let Ok(lane) = ctx.lane.enter() else { continue };
            if *lane != revision || ctx.quit.load(Ordering::SeqCst) || ctx.visual.cached().learning { continue; }
            let now = now_millis();
            let (mut decision, dry_run) = {
                let mut guard = ctx.state.lock().unwrap();
                if !guard.config.enabled || guard.picker_active { continue; }
                let dry_run = guard.config.dry_run;
                (evaluate_window(&snapshot, &rules, &global_forbidden, &mut guard.breaker, now), dry_run)
            };
            // A moved card owned by the automatic detector has to clear its previous
            // observation before user rules or another detector can send a second action.
            if auto_target && automatic.has_receipt(raw_hwnd, pid) {
                if !visual_context_protected(&snapshot, &rules, &global_forbidden) {
                    automatic.inspect(&ctx, hwnd, &mut snapshot, &mut scopes,
                        uia.as_ref(), &global_forbidden, dry_run);
                }
                continue;
            }
            let native_match_id = match &decision {
                MatchDecision::Matched { rule, .. } | MatchDecision::SafetyBlocked { rule, .. }
                    | MatchDecision::CircuitBroken { rule, .. } => Some(&rule.id),
                MatchDecision::Cooldown { rule_id } => Some(rule_id),
                MatchDecision::NoMatch => None,
            };
            let native_owned = native_claims.get(&raw_hwnd)
                .is_some_and(|(owner, id)| *owner == pid && Some(id) == native_match_id);
            if !native_owned { native_claims.remove(&raw_hwnd); }
            if visual.targets(&norm) && visual_target != (unsafe { GetForegroundWindow() } == hwnd) { continue; }
            if visual_target && !native_owned {
                if unsafe { GetForegroundWindow() } != hwnd { continue; }
                let guarded = visual_context_protected(&snapshot, &rules, &global_forbidden)
                    || matches!(decision, MatchDecision::SafetyBlocked { .. } | MatchDecision::CircuitBroken { .. }
                        | MatchDecision::Cooldown { .. });
                if guarded && matches!(decision, MatchDecision::Matched { .. }) { continue; }
                if !guarded {
                    let probe = claimed == Some(Claim::Uncertain);
                    let hit = match ctx.visual.scan(raw_hwnd, dry_run, revision, probe) {
                        Ok(hit) => hit,
                        // A lost reply is not proof that the worker did nothing.
                        Err(_) => { visual_claims.record(raw_hwnd, pid, None); continue; }
                    };
                    let matched = hit.matched;
                    let checked = hit.checked && unsafe { GetForegroundWindow() } == hwnd;
                    if !probe && hit.outcome != "none" { record_visual_report(&ctx, &snapshot, hit); }
                    if matched {
                        visual_claims.record(raw_hwnd, pid, Some(true));
                        continue;
                    }
                    if !checked && claimed.is_some() { continue; }
                    visual_claims.record(raw_hwnd, pid, Some(false));
                    if visual_claims.get(raw_hwnd, pid).is_some() { continue; }
                    if (!auto_target && !matches!(decision, MatchDecision::Matched { .. })) || unsafe { GetForegroundWindow() } != hwnd {
                        continue;
                    }
                    // Re-obtain semantic controls after the interprocess round trip.
                    (snapshot, live_elements, scopes) = build_window_snapshot(hwnd, pid, &process_name, uia.as_ref());
                    let mut guard = ctx.state.lock().unwrap();
                    if !guard.config.enabled || guard.picker_active || ctx.quit.load(Ordering::SeqCst) { continue; }
                    decision = evaluate_window(&snapshot, &rules, &global_forbidden, &mut guard.breaker, now_millis());
                }
            }
            if ctx.quit.load(Ordering::SeqCst) || (visual_target && unsafe { GetForegroundWindow() } != hwnd) {
                continue;
            }
            match decision {
                MatchDecision::Matched {
                    rule,
                    target_node,
                    matched_anchor,
                } => {
                    if handle_matched_window(
                        &ctx,
                        hwnd,
                        &snapshot,
                        &rule,
                        target_node.as_ref(),
                        matched_anchor.as_deref(),
                        &live_elements,
                        dry_run,
                        now,
                    ) { native_claims.insert(raw_hwnd, (pid, rule.id.clone())); }
                }
                MatchDecision::SafetyBlocked {
                    rule,
                    matched_keyword,
                } => {
                    let mut guard = ctx.state.lock().unwrap();
                    guard.record_audit(
                        rule.id,
                        rule.name,
                        snapshot.process_name,
                        snapshot.window_title,
                        snapshot.window_class,
                        "安全护栏跳过".into(),
                        AuditOutcome::SkippedSafetyGuard,
                        format!("检测到保护关键词「{}」，已自动跳过", matched_keyword),
                    );
                }
                MatchDecision::CircuitBroken { rule, reason } => {
                    let mut guard = ctx.state.lock().unwrap();
                    guard.record_audit(
                        rule.id,
                        rule.name,
                        snapshot.process_name,
                        snapshot.window_title,
                        snapshot.window_class,
                        "熔断暂停".into(),
                        AuditOutcome::SkippedCircuitBreaker,
                        reason,
                    );
                }
                MatchDecision::NoMatch if (auto_target || popup_target) && !native_owned => {
                    if ctx.state.lock().unwrap().auto_allowed(&norm) &&
                        !visual_context_protected(&snapshot, &rules, &global_forbidden) {
                        let handled = popup_target && automatic.inspect_popup(&ctx, hwnd, &mut snapshot,
                            &mut scopes, &live_elements, &global_forbidden, dry_run);
                        if auto_target && !handled {
                            automatic.inspect(&ctx, hwnd, &mut snapshot, &mut scopes,
                                uia.as_ref(), &global_forbidden, dry_run);
                        }
                    }
                }
                MatchDecision::Cooldown { .. } | MatchDecision::NoMatch => {}
            }
        }
    }

    unsafe {
        CoUninitialize();
    }
}

fn record_visual_report(ctx: &TrayGlobalContext, snapshot: &WindowSnapshot, hit: VisualHit) {
    let outcome = match hit.outcome.as_str() {
        "attempted" => AuditOutcome::Attempted,
        "observed" => AuditOutcome::DryRunMatched,
        "notice" => AuditOutcome::Notice,
        _ => return,
    };
    let Some(id) = hit.rule_id else { return };
    ctx.state.lock().unwrap().record_audit(format!("visual:{id}"), hit.name.unwrap_or_else(|| "截图规则".into()),
        snapshot.process_name.clone(), snapshot.window_title.clone(), snapshot.window_class.clone(),
        "截图识别".into(), outcome, hit.message.unwrap_or_default());
}

#[allow(clippy::too_many_arguments)]
fn handle_matched_window(
    ctx: &TrayGlobalContext,
    hwnd: HWND,
    snapshot: &WindowSnapshot,
    rule: &Rule,
    target_node: Option<&UiNode>,
    matched_anchor: Option<&str>,
    live_elements: &HashMap<String, IUIAutomationElement>,
    dry_run: bool,
    now_ms: u64,
) -> bool {
    // UX Guard 1: Never interrupt while the user has any mouse button pressed (dragging/selecting)
    if rule.safety.skip_when_mouse_pressed && is_any_mouse_button_down() {
        let mut guard = ctx.state.lock().unwrap();
        guard.record_audit(
            rule.id.clone(),
            rule.name.clone(),
            snapshot.process_name.clone(),
            snapshot.window_title.clone(),
            snapshot.window_class.clone(),
            "等待用户空闲".into(),
            AuditOutcome::SkippedUserBusy,
            "检测到鼠标正在按下或拖拽，暂缓关闭以防打断操作".into(),
        );
        return false;
    }

    // UX Guard 2: For fallback click/esc actions, also honor idle threshold
    let needs_idle_guard = matches!(
        rule.action,
        DismissAction::BackgroundClick { .. } | DismissAction::SendEsc
    );
    if needs_idle_guard
        && rule.safety.require_user_idle_ms > 0
        && user_idle_ms() < rule.safety.require_user_idle_ms
    {
        return false;
    }

    if dry_run {
        let mut guard = ctx.state.lock().unwrap();
        guard.breaker.record_hit(&rule.id, now_ms);
        guard.record_audit(
            rule.id.clone(),
            rule.name.clone(),
            snapshot.process_name.clone(),
            snapshot.window_title.clone(),
            snapshot.window_class.clone(),
            format!("试运行({:?})", rule.action),
            AuditOutcome::DryRunMatched,
            format!(
                "命中锚点「{}」{}，试运行模式未执行关闭",
                matched_anchor.unwrap_or("窗口特征"),
                target_node
                    .map(|n| format!("，目标控件「{}」", n.name))
                    .unwrap_or_default()
            ),
        );
        return true;
    }

    let mut current_pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut current_pid)); }
    if current_pid != snapshot.pid || !unsafe { IsWindowVisible(hwnd).as_bool() } ||
        get_window_class_name(hwnd) != snapshot.window_class || get_window_title(hwnd) != snapshot.window_title ||
        ctx.quit.load(Ordering::SeqCst) { return false; }

    let exec_result = execute_silent_dismiss(hwnd, snapshot, rule, target_node, live_elements);

    let mut guard = ctx.state.lock().unwrap();
    guard.breaker.record_hit(&rule.id, now_ms);

    match exec_result {
        Ok(method_used) => {
            guard.record_audit(
                rule.id.clone(),
                rule.name.clone(),
                snapshot.process_name.clone(),
                snapshot.window_title.clone(),
                snapshot.window_class.clone(),
                method_used,
                AuditOutcome::Dismissed,
                format!(
                    "已静默处理，匹配锚点「{}」",
                    matched_anchor.unwrap_or("窗口特征")
                ),
            );
            drop(guard);
            let tray = HWND(ctx.tray_hwnd.load(Ordering::SeqCst) as *mut _);
            if !tray.0.is_null() {
                unsafe {
                    let _ = PostMessageW(tray, WM_REFRESH_TRAY, WPARAM(0), LPARAM(0));
                }
            }
        }
        Err(err) => {
            guard.record_audit(
                rule.id.clone(),
                rule.name.clone(),
                snapshot.process_name.clone(),
                snapshot.window_title.clone(),
                snapshot.window_class.clone(),
                format!("{:?}", rule.action),
                AuditOutcome::Failed,
                err,
            );
        }
    }
    true
}

fn execute_silent_dismiss(
    hwnd: HWND,
    snapshot: &WindowSnapshot,
    rule: &Rule,
    target_node: Option<&UiNode>,
    live_elements: &HashMap<String, IUIAutomationElement>,
) -> Result<String, String> {
    match &rule.action {
        DismissAction::AutoSilent => {
            if let Some(node) = target_node {
                let el = live_elements.get(&node.node_id).ok_or("目标控件已失效")?;
                if let Some(method) = try_uia_silent_patterns(el)? {
                    return Ok(format!("{}「{}」", method, node.name));
                }
                // A provider can move/remove the control while its patterns are queried.
                let current = element_to_ui_node(el, node.node_id.clone());
                if !current.is_enabled || current.is_offscreen || current.bounds != node.bounds ||
                    current.name != node.name || current.automation_id != node.automation_id ||
                    (rule.safety.skip_when_mouse_pressed && is_any_mouse_button_down()) ||
                    user_idle_ms() < rule.safety.require_user_idle_ms {
                    return Err("目标控件或输入状态已变化，已取消后台点击".into());
                }
                let (sx, sy) = node.bounds.center();
                send_background_click(hwnd, snapshot.pid, sx, sy)?;
                return Ok(format!("后台静默点击「{}」", node.name));
            }
            unsafe {
                PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0))
                    .map_err(|e| format!("发送 WM_CLOSE 失败: {}", e))?;
            }
            Ok("静默 WM_CLOSE".into())
        }
        DismissAction::UiaInvoke => {
            let node = target_node.ok_or_else(|| "未找到匹配的 UIA 目标控件".to_string())?;
            let el = live_elements
                .get(&node.node_id)
                .ok_or_else(|| "目标 UIA 控件已失效".to_string())?;
            let method = try_uia_silent_patterns(el)?.ok_or("控件不支持无焦点 UIA 模式")?;
            Ok(format!("{}「{}」", method, node.name))
        }
        DismissAction::WindowClose => {
            unsafe {
                PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0))
                    .map_err(|e| format!("发送 WM_CLOSE 失败: {}", e))?;
            }
            Ok("静默关闭窗口 WM_CLOSE".into())
        }
        DismissAction::WindowHide => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            Ok("静默隐藏窗口 SW_HIDE".into())
        }
        DismissAction::BackgroundClick {
            x_ratio,
            y_ratio,
            right_offset,
            top_offset,
        } => {
            let (sx, sy) = if let Some(node) = target_node {
                node.bounds.center()
            } else if let (Some(ro), Some(to)) = (right_offset, top_offset) {
                (snapshot.bounds.right - ro, snapshot.bounds.top + to)
            } else if let (Some(xr), Some(yr)) = (x_ratio, y_ratio) {
                (
                    snapshot.bounds.left + (snapshot.bounds.width() as f32 * xr) as i32,
                    snapshot.bounds.top + (snapshot.bounds.height() as f32 * yr) as i32,
                )
            } else {
                return Err("BackgroundClick 规则缺少目标控件或坐标偏移".into());
            };
            send_background_click(hwnd, snapshot.pid, sx, sy)?;
            Ok(format!("后台静默坐标点击 ({}, {})", sx, sy))
        }
        DismissAction::SendEsc => {
            unsafe {
                let _ = PostMessageW(hwnd, WM_KEYDOWN, WPARAM(VK_ESCAPE.0 as usize), LPARAM(0));
                let _ = PostMessageW(hwnd, WM_KEYUP, WPARAM(VK_ESCAPE.0 as usize), LPARAM(0));
            }
            Ok("后台发送 ESC".into())
        }
    }
}

fn try_uia_silent_patterns(el: &IUIAutomationElement) -> Result<Option<&'static str>, String> {
    // Once a provider accepts an invocation it may act even if the reply is lost.
    // Only try another delivery method when a pattern was unavailable.
    unsafe {
        if let Ok(unk) = el.GetCurrentPattern(UIA_InvokePatternId) {
            if let Ok(invoke) = unk.cast::<IUIAutomationInvokePattern>() {
                return invoke.Invoke().map(|_| Some("UIA 静默 Invoke"))
                    .map_err(|e| format!("UIA Invoke 操作未确认：{e}"));
            }
        }
        if let Ok(unk) = el.GetCurrentPattern(UIA_WindowPatternId) {
            if let Ok(win_pat) = unk.cast::<IUIAutomationWindowPattern>() {
                return win_pat.Close().map(|_| Some("UIA 静默 WindowClose"))
                    .map_err(|e| format!("UIA WindowClose 操作未确认：{e}"));
            }
        }
        if let Ok(unk) = el.GetCurrentPattern(UIA_LegacyIAccessiblePatternId) {
            if let Ok(legacy) = unk.cast::<IUIAutomationLegacyIAccessiblePattern>() {
                return legacy.DoDefaultAction().map(|_| Some("UIA 静默 LegacyAction"))
                    .map_err(|e| format!("UIA LegacyAction 操作未确认：{e}"));
            }
        }
    }
    Ok(None)
}

fn send_background_click(root_hwnd: HWND, expected_pid: u32, sx: i32, sy: i32) -> Result<(), String> {
    unsafe {
        let target_hwnd = WindowFromPoint(POINT { x: sx, y: sy });
        let mut hit_pid: u32 = 0;
        GetWindowThreadProcessId(target_hwnd, Some(&mut hit_pid));
        if target_hwnd.0.is_null() || hit_pid != expected_pid ||
            GetAncestor(target_hwnd, GA_ROOT) != GetAncestor(root_hwnd, GA_ROOT) {
            return Err("目标坐标已被其他窗口遮挡，已取消点击".into());
        }

        let mut pt = POINT { x: sx, y: sy };
        if !ScreenToClient(target_hwnd, &mut pt).as_bool() {
            return Err("ScreenToClient 坐标转换失败".into());
        }
        let mut rect = RECT::default();
        if GetClientRect(target_hwnd, &mut rect).is_err() ||
            pt.x < rect.left || pt.y < rect.top || pt.x >= rect.right || pt.y >= rect.bottom {
            return Err("目标位于窗口内容区外，已取消点击".into());
        }
        let lparam = LPARAM((((pt.y as u16) as isize) << 16) | ((pt.x as u16) as isize));
        PostMessageW(target_hwnd, WM_LBUTTONDOWN, WPARAM(0x0001), lparam)
            .map_err(|e| format!("WM_LBUTTONDOWN 发送失败: {}", e))?;
        PostMessageW(target_hwnd, WM_LBUTTONUP, WPARAM(0), lparam)
            .map_err(|e| format!("WM_LBUTTONUP 发送失败: {}", e))?;
        Ok(())
    }
}

fn is_any_mouse_button_down() -> bool {
    unsafe {
        (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(VK_MBUTTON.0 as i32) as u16 & 0x8000) != 0
    }
}

fn user_idle_ms() -> u64 {
    unsafe {
        let mut lii = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&mut lii).as_bool() {
            let now = GetTickCount();
            return now.wrapping_sub(lii.dwTime) as u64;
        }
    }
    0
}

fn enumerate_visible_windows() -> Vec<usize> {
    let mut results: Vec<usize> = Vec::with_capacity(64);
    unsafe {
        let ptr = &mut results as *mut Vec<usize>;
        let _ = EnumWindows(Some(enum_windows_cb), LPARAM(ptr as isize));
    }
    results
}

unsafe extern "system" fn enum_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if IsWindowVisible(hwnd).as_bool() {
        let list = &mut *(lparam.0 as *mut Vec<usize>);
        list.push(hwnd.0 as usize);
    }
    BOOL(1)
}

fn resolve_process_name_cached(pid: u32, cache: &mut HashMap<u32, (String, Instant)>) -> String {
    if let Some((name, ts)) = cache.get(&pid) {
        if ts.elapsed() < Duration::from_secs(15) {
            return name.clone();
        }
    }
    let name = query_process_basename(pid).unwrap_or_default();
    cache.insert(pid, (name.clone(), Instant::now()));
    name
}

fn query_process_basename(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; MAX_PATH as usize * 2];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        Some(normalize_process_name(&full))
    }
}

fn get_window_class_name(hwnd: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 256];
        let len = GetClassNameW(hwnd, &mut buf);
        if len > 0 {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }
}

fn get_window_title(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, &mut buf);
        if copied > 0 {
            String::from_utf16_lossy(&buf[..copied as usize])
        } else {
            String::new()
        }
    }
}

fn control_type_name(id: i32) -> String {
    match id {
        x if x == UIA_ButtonControlTypeId.0 => "Button".into(),
        x if x == UIA_HyperlinkControlTypeId.0 => "Hyperlink".into(),
        x if x == UIA_TextControlTypeId.0 => "Text".into(),
        x if x == UIA_WindowControlTypeId.0 => "Window".into(),
        x if x == UIA_PaneControlTypeId.0 => "Pane".into(),
        x if x == UIA_ImageControlTypeId.0 => "Image".into(),
        x if x == UIA_GroupControlTypeId.0 => "Group".into(),
        x if x == UIA_DocumentControlTypeId.0 => "Document".into(),
        x if x == UIA_EditControlTypeId.0 => "Edit".into(),
        x if x == UIA_CustomControlTypeId.0 => "Custom".into(),
        x if x == UIA_ListControlTypeId.0 => "List".into(),
        x if x == UIA_ListItemControlTypeId.0 => "ListItem".into(),
        other => format!("Type({})", other),
    }
}

fn element_to_ui_node(el: &IUIAutomationElement, node_id: String) -> UiNode {
    unsafe {
        let name = el
            .CurrentName()
            .map(|b| b.to_string())
            .unwrap_or_default();
        let automation_id = el
            .CurrentAutomationId()
            .map(|b| b.to_string())
            .unwrap_or_default();
        let class_name = el
            .CurrentClassName()
            .map(|b| b.to_string())
            .unwrap_or_default();
        let ct = if el.CurrentIsPassword().is_ok_and(|value| value.as_bool()) { "Password".into() } else { el
            .CurrentControlType()
            .map(|c| control_type_name(c.0))
            .unwrap_or_default() };
        let rect = el.CurrentBoundingRectangle().unwrap_or_default();
        let is_enabled = el.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(true);
        let is_offscreen = el
            .CurrentIsOffscreen()
            .map(|b| b.as_bool())
            .unwrap_or(false);

        let supports_invoke = el.GetCurrentPattern(UIA_InvokePatternId).is_ok();
        let supports_window_close = el.GetCurrentPattern(UIA_WindowPatternId).is_ok();
        let supports_legacy_default = el.GetCurrentPattern(UIA_LegacyIAccessiblePatternId).is_ok();

        UiNode {
            node_id,
            control_type: ct,
            name,
            automation_id,
            class_name,
            bounds: RectBox {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            },
            supports_invoke,
            supports_window_close,
            supports_legacy_default,
            is_enabled,
            is_offscreen,
        }
    }
}

fn build_window_snapshot(
    hwnd: HWND,
    pid: u32,
    process_name: &str,
    uia: Option<&IUIAutomation>,
) -> (WindowSnapshot, HashMap<String, IUIAutomationElement>, Vec<Option<RectBox>>) {
    let mut rect = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut rect);
    }
    let bounds = RectBox {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    };

    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) as u32 };
    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 };
    let owner = unsafe { GetWindow(hwnd, GW_OWNER) }.unwrap_or_default();

    let is_popup_style = (style & WS_POPUP.0) != 0;
    let is_tool_window = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
    let has_owner = !owner.0.is_null();
    let is_overlapped_main = (style & WS_OVERLAPPEDWINDOW.0) == WS_OVERLAPPEDWINDOW.0;
    let is_likely_main_window =
        !has_owner && !is_tool_window && (is_overlapped_main || (bounds.width() >= 900 && bounds.height() >= 600));

    let window_class = get_window_class_name(hwnd);
    let window_title = get_window_title(hwnd);

    let mut nodes = Vec::new();
    let mut live_map = HashMap::new();
    let mut scopes = Vec::new();

    if let Some(automation) = uia {
        walk_uia_subtree(automation, hwnd, is_likely_main_window, &bounds, &mut nodes, &mut live_map, &mut scopes);
    }

    let snapshot = WindowSnapshot {
        hwnd: hwnd.0 as u64,
        pid,
        process_name: process_name.to_string(),
        window_class,
        window_title,
        bounds,
        is_popup_style,
        is_tool_window,
        has_owner,
        is_likely_main_window,
        nodes,
    };

    (snapshot, live_map, scopes)
}

fn walk_uia_subtree(
    uia: &IUIAutomation,
    hwnd: HWND,
    is_main: bool,
    root_bounds: &RectBox,
    out_nodes: &mut Vec<UiNode>,
    live_map: &mut HashMap<String, IUIAutomationElement>,
    scopes: &mut Vec<Option<RectBox>>,
) {
    let started = Instant::now();
    unsafe {
        let Ok(root) = uia.ElementFromHandle(hwnd) else {
            return;
        };
        let Ok(walker) = uia.ControlViewWalker() else {
            return;
        };

        let mut queue = VecDeque::new();
        queue.push_back((root, 0, None::<RectBox>));

        let mut counter: usize = 0;

        while let Some((el, depth, mut scope)) = queue.pop_front() {
            if out_nodes.len() >= MAX_UIA_NODES || started.elapsed().as_millis() >= MAX_UIA_BUDGET_MS {
                break;
            }

            let ct_id = el.CurrentControlType().map(|c| c.0).unwrap_or(0);
            if is_main && ct_id == UIA_TitleBarControlTypeId.0 {
                continue;
            }

            if depth > 0 {
                counter += 1;
                let node_id = format!("uia-{}", counter);
                let node = element_to_ui_node(&el, node_id.clone());
                let keep = !node.name.trim().is_empty()
                    || !node.automation_id.trim().is_empty()
                    || node.supports_invoke
                    || node.supports_window_close || matches!(node.control_type.as_str(), "Edit" | "Password");
                let local_container = matches!(node.control_type.as_str(), "Pane" | "Group" | "Window")
                    && auto_windows::bounded_group(&node.bounds, root_bounds);
                let next_scope = if local_container { Some(node.bounds.clone()) } else { scope.clone() };
                if keep {
                    live_map.insert(node_id, el.clone());
                    out_nodes.push(node);
                    scopes.push(scope);
                }
                scope = next_scope;
            }

            // Skip descending into massive file/data lists so apps like Baidu Netdisk stay instant
            if depth >= MAX_UIA_DEPTH
                || ct_id == UIA_ListItemControlTypeId.0
                || ct_id == UIA_DataItemControlTypeId.0
                || ct_id == UIA_TreeItemControlTypeId.0
            {
                continue;
            }

            if let Ok(mut child) = walker.GetFirstChildElement(&el) {
                let mut child_count = 0;
                loop {
                    queue.push_back((child.clone(), depth + 1, scope.clone()));
                    child_count += 1;
                    if child_count >= MAX_CHILDREN_PER_CONTAINER
                        || started.elapsed().as_millis() >= MAX_UIA_BUDGET_MS
                    {
                        break;
                    }
                    match walker.GetNextSiblingElement(&child) {
                        Ok(next) => child = next,
                        Err(_) => break,
                    }
                }
            }
        }
    }
}

// =========================================================================
// Crosshair Inspector (Ctrl+Shift+X) with live translucent highlight frame
// =========================================================================

fn spawn_picker_thread(ctx: Arc<TrayGlobalContext>) -> Result<(), String> {
    let mut lane = ctx.lane.enter()?;
    if ctx.quit.load(Ordering::SeqCst) { return Err("QuietDesk 正在退出".into()); }
    if ctx.visual.cached().learning { return Err("请先结束截图学习".into()); }
    if ctx
        .picker_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("准星拾取已开始".into());
    }
    *lane = lane.wrapping_add(1);
    {
        let mut guard = ctx.state.lock().unwrap();
        guard.picker_active = true;
    }

    drop(lane);
    thread::spawn(move || {
        run_crosshair_picker(&ctx);
        {
            let mut guard = ctx.state.lock().unwrap();
            guard.picker_active = false;
        }
        ctx.picker_running.store(false, Ordering::SeqCst);
    });
    Ok(())
}

fn run_crosshair_picker(ctx: &Arc<TrayGlobalContext>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: Option<IUIAutomation> =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();

        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: hinstance,
            lpszClassName: OVERLAY_WINDOW_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let overlay = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            OVERLAY_WINDOW_CLASS,
            w!("QuietDeskPickerOverlay"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            HWND::default(),
            None,
            hinstance,
            None,
        )
        .unwrap_or_default();

        if !overlay.0.is_null() {
            // Magenta (255, 0, 255) becomes completely click-through transparent; border stays visible
            let _ = SetLayeredWindowAttributes(overlay, COLORREF(0x00FF_00FF), 255, LWA_COLORKEY);
        }

        PICKER_STATUS.store(1, Ordering::SeqCst);
        let mouse_hook: HHOOK =
            SetWindowsHookExW(WH_MOUSE_LL, Some(picker_mouse_hook), hinstance, 0)
                .unwrap_or_default();

        let started = Instant::now();
        let mut last_rect = RECT::default();

        while PICKER_STATUS.load(Ordering::SeqCst) == 1
            && started.elapsed() < Duration::from_secs(30)
            && !ctx.quit.load(Ordering::SeqCst)
        {
            // Cancel if Escape is pressed
            if (GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000) != 0 {
                PICKER_STATUS.store(3, Ordering::SeqCst);
                break;
            }

            // Pump messages so the WH_MOUSE_LL hook and overlay repaints stay responsive
            let mut msg = MSG::default();
            while windows::Win32::UI::WindowsAndMessaging::PeekMessageW(
                &mut msg,
                HWND::default(),
                0,
                0,
                windows::Win32::UI::WindowsAndMessaging::PM_REMOVE,
            )
            .as_bool()
            {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                let mut target_rect: Option<RECT> = None;
                if let Some(ref auto) = uia {
                    if let Ok(el) = auto.ElementFromPoint(pt) {
                        if let Ok(r) = el.CurrentBoundingRectangle() {
                            if r.right > r.left && r.bottom > r.top {
                                target_rect = Some(r);
                            }
                        }
                    }
                }
                if target_rect.is_none() {
                    let h = WindowFromPoint(pt);
                    if !h.0.is_null() {
                        let mut r = RECT::default();
                        if GetWindowRect(h, &mut r).is_ok() {
                            target_rect = Some(r);
                        }
                    }
                }

                if let Some(r) = target_rect {
                    if !overlay.0.is_null()
                        && (r.left != last_rect.left
                            || r.top != last_rect.top
                            || r.right != last_rect.right
                            || r.bottom != last_rect.bottom)
                    {
                        last_rect = r;
                        let w = (r.right - r.left).max(8);
                        let h = (r.bottom - r.top).max(8);
                        let _ = SetWindowPos(
                            overlay,
                            HWND_TOPMOST,
                            r.left,
                            r.top,
                            w,
                            h,
                            SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                        let _ = ShowWindow(overlay, SW_SHOWNOACTIVATE);
                        let _ = InvalidateRect(overlay, None, true);
                    }
                }
            }

            thread::sleep(Duration::from_millis(35));
        }

        // Always unhook & destroy overlay immediately before capturing
        if !mouse_hook.is_invalid() {
            let _ = UnhookWindowsHookEx(mouse_hook);
        }
        if !overlay.0.is_null() {
            let _ = DestroyWindow(overlay);
        }

        let final_status = PICKER_STATUS.swap(0, Ordering::SeqCst);
        if final_status == 2 {
            let cx = PICKER_X.load(Ordering::SeqCst);
            let cy = PICKER_Y.load(Ordering::SeqCst);
            let pt = POINT { x: cx, y: cy };
            let hit_hwnd = WindowFromPoint(pt);
            if !hit_hwnd.0.is_null() {
                let root_hwnd = GetAncestor(hit_hwnd, GA_ROOT);
                let target_win = if !root_hwnd.0.is_null() {
                    root_hwnd
                } else {
                    hit_hwnd
                };
                let mut pid: u32 = 0;
                GetWindowThreadProcessId(target_win, Some(&mut pid));
                let process_name = query_process_basename(pid).unwrap_or_else(|| "unknown.exe".into());

                let picked_node = uia.as_ref().and_then(|auto| {
                    auto.ElementFromPoint(pt)
                        .ok()
                        .map(|el| element_to_ui_node(&el, "picked-0".into()))
                });

                let (window_snap, _, _) =
                    build_window_snapshot(target_win, pid, &process_name, uia.as_ref());
                let (anchors, suggested_rule) =
                    generate_rule_from_snapshot(&window_snap, picked_node.as_ref(), cx, cy);

                let inspector = InspectorSnapshot {
                    captured_at: Local::now().format("%H:%M:%S").to_string(),
                    cursor_x: cx,
                    cursor_y: cy,
                    window: window_snap,
                    picked_node,
                    detected_anchors: anchors,
                    suggested_rule: Some(suggested_rule),
                };

                let data_dir = {
                    let mut guard = ctx.state.lock().unwrap();
                    guard.last_snapshot = Some(inspector);
                    guard.data_dir.clone()
                };

                let inspect_url = format!("{}#inspector", ctx.dashboard_url);
                launch_dashboard_window(&inspect_url, &data_dir);
            }
        }

        CoUninitialize();
    }
}

unsafe extern "system" fn picker_mouse_hook(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 && PICKER_STATUS.load(Ordering::SeqCst) == 1 {
        let msg = wparam.0 as u32;
        if msg == WM_LBUTTONDOWN {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            PICKER_X.store(pt.x, Ordering::SeqCst);
            PICKER_Y.store(pt.y, Ordering::SeqCst);
            PICKER_STATUS.store(2, Ordering::SeqCst);
            // Swallow the pick click so it does NOT accidentally click "立即开通会员"
            return LRESULT(1);
        } else if msg == WM_RBUTTONDOWN {
            PICKER_STATUS.store(3, Ordering::SeqCst);
            return LRESULT(1);
        }
    }
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_PAINT {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rc = RECT::default();
        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);

        let key_brush: HBRUSH = CreateSolidBrush(COLORREF(0x00FF_00FF));
        FillRect(hdc, &rc, key_brush);
        let _ = DeleteObject(key_brush);

        // Draw crisp 3px bright sky-blue highlight border (#0EA5E9 -> BGR 0x00E9A50E)
        let border_brush: HBRUSH = CreateSolidBrush(COLORREF(0x00E9_A50E));
        for inset in 0..3 {
            let frame_rc = RECT {
                left: rc.left + inset,
                top: rc.top + inset,
                right: (rc.right - inset).max(rc.left + inset + 1),
                bottom: (rc.bottom - inset).max(rc.top + inset + 1),
            };
            FrameRect(hdc, &frame_rc, border_brush);
        }
        let _ = DeleteObject(border_brush);

        let _ = EndPaint(hwnd, &ps);
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// =========================================================================
// Dashboard Standalone Window Launcher (Edge/Chrome --app mode -> browser)
// =========================================================================

fn launch_dashboard_window(url: &str, data_dir: &PathBuf) {
    let profile_dir = data_dir.join("ui-profile");
    let _ = std::fs::create_dir_all(&profile_dir);

    let candidates = [
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
    ];

    let mut work_area = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            windows::Win32::UI::WindowsAndMessaging::SPI_GETWORKAREA,
            0,
            Some(&mut work_area as *mut RECT as *mut _),
            Default::default(),
        );
    }

    let win_w = 384;
    let win_h = 560;
    let pos_x = (work_area.right - win_w - 14).max(work_area.left + 12);
    let pos_y = (work_area.bottom - win_h - 14).max(work_area.top + 12);

    for browser in candidates {
        if std::path::Path::new(browser).exists() {
            let launched = Command::new(browser)
                .arg(format!("--app={}", url))
                .arg(format!("--window-size={},{}", win_w, win_h))
                .arg(format!("--window-position={},{}", pos_x, pos_y))
                .arg("--force-dark-mode")
                .arg(format!("--user-data-dir={}", profile_dir.display()))
                .arg("--no-first-run")
                .arg("--no-default-browser-check")
                .spawn();
            if launched.is_ok() {
                return;
            }
        }
    }

    // Fallback to default system browser via ShellExecuteW
    unsafe {
        let wide_url = to_wide_null(url);
        ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(wide_url.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOW,
        );
    }
}

// =========================================================================
// Windows Auto-Start (HKCU\Software\Microsoft\Windows\CurrentVersion\Run)
// =========================================================================

fn set_windows_auto_start(enabled: bool) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if status.is_err() {
            return Err("无法打开 Windows 启动项注册表键".into());
        }

        let res = if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| format!("无法获取当前程序路径: {}", e))?;
            let cmd = format!("\"{}\" --silent", exe.display());
            let wide = to_wide_null(&cmd);
            let bytes = std::slice::from_raw_parts(
                wide.as_ptr() as *const u8,
                wide.len() * std::mem::size_of::<u16>(),
            );
            RegSetValueExW(hkey, w!("QuietDesk"), 0, REG_SZ, Some(bytes))
                .ok()
                .map_err(|e| format!("写入开机自启失败: {}", e))
        } else {
            let _ = RegDeleteValueW(hkey, w!("QuietDesk"));
            Ok(())
        };

        let _ = RegCloseKey(hkey);
        res
    }
}

// =========================================================================
// Native WinHTTP GET (Auto-respects Windows system proxy / Clash / VPN)
// =========================================================================

pub fn winhttp_get_text(url: &str) -> Result<String, String> {
    const MAX_BYTES: usize = 2 * 1024 * 1024;
    unsafe {
        let wide_url = to_wide_null(url);
        let mut host_buf = vec![0u16; 256];
        let mut path_buf = vec![0u16; 2048];
        let mut comps = URL_COMPONENTS {
            dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
            lpszHostName: PWSTR(host_buf.as_mut_ptr()),
            dwHostNameLength: host_buf.len() as u32,
            lpszUrlPath: PWSTR(path_buf.as_mut_ptr()),
            dwUrlPathLength: path_buf.len() as u32,
            ..Default::default()
        };

        WinHttpCrackUrl(&wide_url[..wide_url.len() - 1], 0, &mut comps)
            .map_err(|e| format!("订阅地址解析失败: {}", e))?;

        let host = String::from_utf16_lossy(&host_buf[..comps.dwHostNameLength as usize]);
        let path = if comps.dwUrlPathLength > 0 {
            String::from_utf16_lossy(&path_buf[..comps.dwUrlPathLength as usize])
        } else {
            "/".to_string()
        };
        let is_https = url.to_ascii_lowercase().starts_with("https://");
        let port = comps.nPort;

        let session = WinHttpOpen(
            w!("QuietDesk/0.1"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHTTP 初始化失败".into());
        }

        let wide_host = to_wide_null(&host);
        let connect = WinHttpConnect(session, PCWSTR(wide_host.as_ptr()), port, 0);
        if connect.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err(format!("无法连接服务器: {}", host));
        }

        let wide_path = to_wide_null(&path);
        let flags = if is_https {
            WINHTTP_FLAG_SECURE
        } else {
            Default::default()
        };
        let request = WinHttpOpenRequest(
            connect,
            w!("GET"),
            PCWSTR(wide_path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if request.is_null() {
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err("WinHTTP 创建请求失败".into());
        }

        let result = (|| -> Result<String, String> {
            WinHttpSendRequest(request, None, None, 0, 0, 0)
                .map_err(|e| format!("发送订阅请求失败: {}", e))?;
            WinHttpReceiveResponse(request, std::ptr::null_mut())
                .map_err(|e| format!("接收订阅响应失败: {}", e))?;

            let mut status_code: u32 = 0;
            let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status_code as *mut u32 as *mut _),
                &mut status_len,
                std::ptr::null_mut(),
            )
            .map_err(|e| format!("读取 HTTP 状态码失败: {}", e))?;

            if !(200..300).contains(&status_code) {
                return Err(format!("订阅服务器返回 HTTP {}", status_code));
            }

            let mut body: Vec<u8> = Vec::new();
            loop {
                let mut avail: u32 = 0;
                WinHttpQueryDataAvailable(request, &mut avail)
                    .map_err(|e| format!("读取订阅数据长度失败: {}", e))?;
                if avail == 0 {
                    break;
                }
                if body.len() + avail as usize > MAX_BYTES {
                    return Err("订阅文件超过 2MB 安全上限".into());
                }
                let mut chunk = vec![0u8; avail as usize];
                let mut read: u32 = 0;
                WinHttpReadData(request, chunk.as_mut_ptr() as *mut _, avail, &mut read)
                    .map_err(|e| format!("读取订阅数据失败: {}", e))?;
                body.extend_from_slice(&chunk[..read as usize]);
            }

            String::from_utf8(body).map_err(|e| format!("订阅内容不是有效 UTF-8: {}", e))
        })();

        let _ = WinHttpCloseHandle(request);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);
        result
    }
}
