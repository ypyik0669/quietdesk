use super::*;
use crate::automatic::{
    detect_controls, detect_ocr, detect_popup_controls, detect_popup_ocr, popup_shape,
    protected_controls, GrayFrame, OcrLine, OfferMatch,
};
use crate::platform::ocr::OcrEngine;
use std::sync::mpsc::{Receiver, SyncSender};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateCompatibleDC, DeleteDC, GdiFlush, SelectObject, SetStretchBltMode,
    StretchBlt, HALFTONE, SRCCOPY,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    IsWindowEnabled, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetGUIThreadInfo, GetParent, GetSystemMetrics, GetWindowDisplayAffinity,
    IsIconic, SendMessageTimeoutW, WS_EX_NOACTIVATE, BM_CLICK, GUITHREADINFO, SMTO_ABORTIFHUNG, SMTO_BLOCK, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WM_CANCELMODE, WM_GETTEXT,
};

fn foreground(hwnd: HWND, pid: u32) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe {
        let mut owner = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut owner));
        owner == pid
            && GetForegroundWindow() == hwnd
            && IsWindowVisible(hwnd).as_bool()
            && IsWindowEnabled(hwnd).as_bool()
    }
}

pub(super) fn may_inspect(hwnd: HWND, process: &str) -> bool {
    let process = process.strip_suffix(".exe").unwrap_or(process);
    if matches!(
        process,
        "quietdesk"
            | "ocrworker"
            | "consent"
            | "logonui"
            | "lockapp"
            | "credentialuibroker"
            | "winlogon"
            | "lsass"
            | "cmd"
            | "conhost"
            | "windowsterminal"
            | "powershell"
            | "pwsh"
            | "taskmgr"
            | "securityhealthhost"
            | "sechealthui"
    ) {
        return false;
    }
    let class = get_window_class_name(hwnd);
    if matches!(
        class.as_str(),
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow.LockApp"
            | "Credential Dialog Xaml Host"
            | "QuietDeskCrosshairOverlayClass"
            | "QuietDeskTrayWindowClass"
            | "#32768"
            | "tooltips_class32"
    ) {
        return false;
    }
    if matches!(
        process,
        "msedge" | "chrome" | "firefox" | "brave" | "opera" | "iexplore"
    ) && get_window_title(hwnd)
        .to_ascii_lowercase()
        .starts_with("quietdesk")
    {
        return false;
    }
    let mut affinity = 0;
    unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity).is_err() || affinity == 0 }
}

fn inside(inner: &RectBox, outer: &RectBox) -> bool {
    inner.width() > 0
        && inner.height() > 0
        && inner.left >= outer.left
        && inner.top >= outer.top
        && inner.right <= outer.right
        && inner.bottom <= outer.bottom
}

pub(super) fn bounded_group(rect: &RectBox, root: &RectBox) -> bool {
    inside(rect, root)
        && rect.width() >= 110
        && rect.height() >= 55
        && i64::from(rect.width()) * i64::from(rect.height()) * 10
            < i64::from(root.width()) * i64::from(root.height()) * 9
}

fn client(hwnd: HWND) -> Option<RectBox> {
    unsafe {
        let mut rc = RECT::default();
        GetClientRect(hwnd, &mut rc).ok()?;
        let mut origin = POINT {
            x: rc.left,
            y: rc.top,
        };
        if !ClientToScreen(hwnd, &mut origin).as_bool() {
            return None;
        }
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let bounds = RectBox {
            left: origin.x.max(left),
            top: origin.y.max(top),
            right: (origin.x + rc.right - rc.left).min(left + GetSystemMetrics(SM_CXVIRTUALSCREEN)),
            bottom: (origin.y + rc.bottom - rc.top).min(top + GetSystemMetrics(SM_CYVIRTUALSCREEN)),
        };
        (bounds.width() >= 100 && bounds.height() >= 65).then_some(bounds)
    }
}

fn idle() -> bool {
    if user_idle_ms() < 350 || is_any_mouse_button_down() {
        return false;
    }
    unsafe {
        if [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
            .iter()
            .any(|key| GetAsyncKeyState(key.0 as i32) < 0)
        {
            return false;
        }
        let mut gi = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        GetGUIThreadInfo(0, &mut gi).is_ok()
            && gi.hwndCapture.0.is_null()
            && gi.hwndMenuOwner.0.is_null()
            && gi.hwndMoveSize.0.is_null()
    }
}

fn receiver(root: HWND, pid: u32, bounds: &RectBox) -> Option<HWND> {
    if !foreground(root, pid) || !inside(bounds, &client(root)?) {
        return None;
    }
    let (x, y) = bounds.center();
    unsafe {
        let hit = WindowFromPoint(POINT { x, y });
        let mut owner = 0;
        GetWindowThreadProcessId(hit, Some(&mut owner));
        if hit.0.is_null()
            || owner != pid
            || GetAncestor(hit, GA_ROOT) != root
            || !IsWindowEnabled(hit).as_bool()
        {
            return None;
        }
        let mut p = POINT { x, y };
        let mut rc = RECT::default();
        if !ScreenToClient(hit, &mut p).as_bool()
            || GetClientRect(hit, &mut rc).is_err()
            || p.x < rc.left
            || p.x >= rc.right
            || p.y < rc.top
            || p.y >= rc.bottom
        {
            return None;
        }
        Some(hit)
    }
}

#[derive(Clone)]
struct Frame {
    screen: RectBox,
    width: usize,
    height: usize,
    gray: Arc<[u8]>,
}

impl Frame {
    fn capture(hwnd: HWND, pid: u32) -> Option<Self> {
        Self::capture_size(hwnd, pid, 1536., 1080.)
    }
    fn capture_size(hwnd: HWND, pid: u32, max_width: f64, max_height: f64) -> Option<Self> {
        if !foreground(hwnd, pid) {
            return None;
        }
        let frame = Self::grab(client(hwnd)?, max_width, max_height)?;
        (foreground(hwnd, pid) && client(hwnd).as_ref() == Some(&frame.screen)).then_some(frame)
    }
    // A popup that does not own the foreground is read from the screen as well. Every
    // sampled point has to belong to it, so another window's content is never recognized.
    fn capture_window(hwnd: HWND) -> Option<Self> {
        let screen = client(hwnd)?;
        let shown = |r: &RectBox| {
            let (w, h) = (r.width(), r.height());
            [(1, 1), (1, 5), (5, 1), (5, 5), (3, 3), (3, 1), (3, 5)]
                .iter()
                .all(|&(x, y)| unsafe {
                    let hit = WindowFromPoint(POINT {
                        x: r.left + w * x / 6,
                        y: r.top + h * y / 6,
                    });
                    !hit.0.is_null() && GetAncestor(hit, GA_ROOT) == hwnd
                })
        };
        if !shown(&screen) {
            return None;
        }
        let frame = Self::grab(screen, 1280., 900.)?;
        (client(hwnd).as_ref() == Some(&frame.screen) && shown(&frame.screen)).then_some(frame)
    }
    fn grab(screen: RectBox, max_width: f64, max_height: f64) -> Option<Self> {
        let ratio = (max_width / f64::from(screen.width()))
            .min(max_height / f64::from(screen.height()))
            .min(1.0);
        let width = (f64::from(screen.width()) * ratio).round() as i32;
        let height = (f64::from(screen.height()) * ratio).round() as i32;
        let count = (width as usize).checked_mul(height as usize)?;
        unsafe {
            let desktop = GetDC(HWND::default());
            if desktop.is_invalid() {
                return None;
            }
            let memory = CreateCompatibleDC(desktop);
            if memory.is_invalid() {
                ReleaseDC(HWND::default(), desktop);
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                memory,
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                HANDLE::default(),
                0,
            );
            let mut gray = None;
            if let Ok(bitmap) = bitmap {
                let old = SelectObject(memory, bitmap);
                if !old.is_invalid() && !bits.is_null() {
                    SetStretchBltMode(memory, HALFTONE);
                    if StretchBlt(
                        memory,
                        0,
                        0,
                        width,
                        height,
                        desktop,
                        screen.left,
                        screen.top,
                        screen.width(),
                        screen.height(),
                        SRCCOPY,
                    )
                    .as_bool()
                    {
                        let _ = GdiFlush();
                        let bgr = std::slice::from_raw_parts(bits.cast::<u8>(), count * 4);
                        let values: Vec<u8> = bgr
                            .chunks_exact(4)
                            .map(|px| {
                                ((29 * u32::from(px[0])
                                    + 150 * u32::from(px[1])
                                    + 77 * u32::from(px[2]))
                                    >> 8) as u8
                            })
                            .collect();
                        gray = Some(Arc::from(values));
                    }
                    SelectObject(memory, old);
                }
                let _ = DeleteObject(bitmap);
            }
            let _ = DeleteDC(memory);
            ReleaseDC(HWND::default(), desktop);
            Some(Self {
                screen,
                width: width as usize,
                height: height as usize,
                gray: gray?,
            })
        }
    }
    fn image_bounds(&self) -> RectBox {
        RectBox {
            left: 0,
            top: 0,
            right: self.width as i32,
            bottom: self.height as i32,
        }
    }
    fn screen_rect(&self, r: &RectBox) -> RectBox {
        let x = |v: i32| {
            self.screen.left
                + (i64::from(v) * i64::from(self.screen.width()) / self.width as i64) as i32
        };
        let y = |v: i32| {
            self.screen.top
                + (i64::from(v) * i64::from(self.screen.height()) / self.height as i64) as i32
        };
        RectBox {
            left: x(r.left),
            top: y(r.top),
            right: x(r.right),
            bottom: y(r.bottom),
        }
    }
    fn same(&self, other: &Self) -> bool {
        self.screen == other.screen && self.gray == other.gray
    }
    // A small animation can continue in the background of an otherwise stable prompt.
    // Track *all* changed pixels, not a sparse hash. A scene change invalidates OCR.
    fn change(&self, next: &Self) -> Change {
        if self.screen != next.screen || self.width != next.width || self.height != next.height {
            return Change::Scene;
        }
        let budget = self.gray.len() / 125;
        let mut n = 0;
        let mut box_ = RectBox {
            left: self.width as i32,
            top: self.height as i32,
            right: 0,
            bottom: 0,
        };
        for (i, (&old, &new)) in self.gray.iter().zip(next.gray.iter()).enumerate() {
            if old == new {
                continue;
            }
            n += 1;
            if n > budget {
                return Change::Scene;
            }
            let x = (i % self.width) as i32;
            let y = (i / self.width) as i32;
            box_.left = box_.left.min(x);
            box_.right = box_.right.max(x + 1);
            box_.top = box_.top.min(y);
            box_.bottom = box_.bottom.max(y + 1);
        }
        if n == 0 {
            Change::Same
        } else if (box_.width() as usize) * (box_.height() as usize) <= self.gray.len() / 30 {
            Change::Patch(box_)
        } else {
            Change::Scene
        }
    }
    fn image_rect(&self, r: &RectBox) -> RectBox {
        let x = |x: i32| {
            ((i64::from(x - self.screen.left) * self.width as i64) / i64::from(self.screen.width()))
                as i32
        };
        let y = |y: i32| {
            ((i64::from(y - self.screen.top) * self.height as i64)
                / i64::from(self.screen.height())) as i32
        };
        RectBox {
            left: x(r.left),
            top: y(r.top),
            right: x(r.right),
            bottom: y(r.bottom),
        }
    }
    fn crop(&self, r: &RectBox) -> Option<Vec<u8>> {
        if !inside(r, &self.screen) {
            return None;
        }
        let x =
            |x: i32| ((x - self.screen.left) as usize * self.width) / self.screen.width() as usize;
        let y =
            |y: i32| ((y - self.screen.top) as usize * self.height) / self.screen.height() as usize;
        let (l, t, b, rr) = (x(r.left), y(r.top), y(r.bottom), x(r.right));
        let mut data = Vec::with_capacity((rr - l) * (b - t));
        for row in t..b {
            data.extend_from_slice(&self.gray[row * self.width + l..row * self.width + rr]);
        }
        (!data.is_empty()).then_some(data)
    }
}

#[derive(Debug)]
enum Change {
    Same,
    Patch(RectBox),
    Scene,
}

fn expanded(r: &RectBox, pad: i32) -> RectBox {
    RectBox {
        left: r.left - pad,
        top: r.top - pad,
        right: r.right + pad,
        bottom: r.bottom + pad,
    }
}
fn touches(a: &RectBox, b: &RectBox) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

struct Job {
    hwnd: usize,
    pid: u32,
    epoch: u64,
    frame: Frame,
    motion: Option<RectBox>,
    forbidden: Vec<String>,
    submitted: Instant,
    // Only this specific action can be rearmed by a negative observation on this frame.
    checks_receipt: Option<Instant>,
    // The frame shows a whole popup window instead of the foreground client.
    popup: bool,
}
struct Answer {
    job: Job,
    offer: Result<Option<OfferMatch>, String>,
    popup: Option<String>,
}

impl Answer {
    fn clears(&self, receipt: &Receipt) -> bool {
        self.job.pid == receipt.pid
            && self.job.checks_receipt == Some(receipt.issued)
            && matches!(&self.offer, Ok(None))
    }

    fn valid_for(&self, frame: &Frame) -> bool {
        match self.job.frame.change(frame) {
            Change::Same => true,
            Change::Scene => false,
            Change::Patch(area) => {
                let Some(old_motion) = &self.job.motion else {
                    return false;
                };
                if !inside(&area, &expanded(old_motion, 15)) {
                    return false;
                }
                match &self.offer {
                    Ok(Some(offer)) => offer
                        .card
                        .as_ref()
                        .is_some_and(|card| !touches(&area, &expanded(card, 4))),
                    Ok(None) => self.job.submitted.elapsed() < Duration::from_secs(20),
                    Err(_) => false,
                }
            }
        }
    }
}

fn ocr_task(rx: Receiver<Job>, tx: mpsc::Sender<Answer>) {
    let mut engine = None;
    for job in rx {
        let answer = (|| {
            if engine.is_none() {
                engine = Some(OcrEngine::bundled()?);
            }
            let frame = &job.frame;
            let lines: Vec<OcrLine> = engine.as_mut().unwrap().recognize(
                frame.width as u32,
                frame.height as u32,
                &frame.gray,
            )?;
            if job.popup {
                return Ok((None, detect_popup_ocr(&lines, &job.forbidden)));
            }
            let view = GrayFrame {
                bounds: frame.image_bounds(),
                width: frame.width,
                height: frame.height,
                pixels: &frame.gray,
            };
            Ok((detect_ocr(&view, &lines, &job.forbidden), None))
        })();
        if answer.is_err() {
            engine = None;
        }
        let (offer, popup) = match answer {
            Ok((offer, popup)) => (Ok(offer), popup),
            Err(e) => (Err(e), None),
        };
        if tx.send(Answer { job, offer, popup }).is_err() {
            break;
        }
    }
}

struct Receipt {
    pid: u32,
    observed: bool,
    anchor: RectBox,
    target: RectBox,
    image: Vec<u8>,
    button_image: Vec<u8>,
    issued: Instant,
    client: RectBox,
    heading: String,
    dismiss: String,
    was_ocr: bool,
    missing: Option<Instant>,
    last_probe: Instant,
}

impl Receipt {
    fn location(&self, frame: &Frame, r: &RectBox) -> RectBox {
        let dx = frame.screen.left - self.client.left;
        let dy = frame.screen.top - self.client.top;
        RectBox {
            left: r.left + dx,
            top: r.top + dy,
            right: r.right + dx,
            bottom: r.bottom + dy,
        }
    }

    fn looks_unchanged(original: &[u8], now: &[u8]) -> bool {
        !original.is_empty()
            && original.len() == now.len()
            && original
                .iter()
                .zip(now)
                .filter(|(x, y)| x.abs_diff(**y) > 22)
                .count()
                * 100
                <= now.len() * 2
    }

    // A blank list or separator under a closed card loses the horizontal glyph edges in
    // *both* the heading and the dismiss label. A clock, a focus highlight, or a change
    // elsewhere on the screen cannot by itself prove that the promotion disappeared.
    fn glyphs_gone(original: &[u8], now: &[u8], width: usize) -> bool {
        if width < 2 || original.len() != now.len() {
            return false;
        }
        let edges = |image: &[u8]| {
            image
                .chunks(width)
                .map(|row| row.windows(2).filter(|p| p[0].abs_diff(p[1]) > 28).count())
                .sum::<usize>()
        };
        let initial = edges(original);
        initial >= 6 && edges(now) * 4 <= initial
    }

    fn checks_absence(&self, frame: &Frame, previous: Option<&Frame>) -> bool {
        if !self.was_ocr || self.missing.is_none() {
            return false;
        }
        let heading = self.location(frame, &self.anchor);
        let button = self.location(frame, &self.target);
        let (Some(h), Some(b)) = (frame.crop(&heading), frame.crop(&button)) else {
            return false;
        };
        if Self::looks_unchanged(&self.image, &h) || Self::looks_unchanged(&self.button_image, &b) {
            return false;
        }
        if Self::glyphs_gone(
            &self.image,
            &h,
            frame.image_rect(&heading).width().max(0) as usize,
        ) && Self::glyphs_gone(
            &self.button_image,
            &b,
            frame.image_rect(&button).width().max(0) as usize,
        ) {
            return true;
        }
        // Closing a card can reveal other text underneath. In that case require a
        // second steady image of both changed regions before testing for absence.
        self.missing
            .is_some_and(|t| t.elapsed() >= Duration::from_millis(450))
            && previous.is_some_and(|f| {
                f.screen == frame.screen
                    && f.crop(&heading).as_deref() == Some(h.as_slice())
                    && f.crop(&button).as_deref() == Some(b.as_slice())
            })
    }

    fn same_card(&self, frame: &Frame, offer: &OfferMatch) -> bool {
        if self.heading == offer.heading && self.dismiss == offer.dismiss {
            return true;
        }
        // Timing text, OCR word spacing and anti-aliasing may vary even when the prompt
        // remains in place. Require independent evidence of disappearance to rearm it.
        let dx = frame.screen.left - self.client.left;
        let dy = frame.screen.top - self.client.top;
        let near = |old: &RectBox, new: &RectBox| {
            let (x, y) = old.center();
            let (nx, ny) = new.center();
            (x + dx - nx).abs() <= old.width().max(new.width()).clamp(14, 90) / 2
                && (y + dy - ny).abs() <= old.height().max(new.height()).clamp(14, 44) / 2
        };
        near(&self.target, &offer.target) && near(&self.anchor, &offer.anchor)
    }
}

pub(super) struct Automatic {
    hwnd: usize,
    revision: u64,
    epoch: u64,
    foreground_event: u64,
    tx: SyncSender<Job>,
    rx: Receiver<Answer>,
    busy: bool,
    // A parked worker receives only changed, stable foreground client frames.
    settling: Option<Frame>,
    result: Option<Answer>,
    last_sample: Option<Instant>,
    receipts: HashMap<usize, Receipt>,
    thumbnail: Option<(Frame, Instant)>,
    retry_ocr: Option<Instant>,
    reported_error: Option<String>,
    popups: HashMap<usize, Watch>,
    popup_hits: HashMap<String, Vec<Instant>>,
}

// Moments after a popup is first seen at which it is examined. Content is often
// painted or loaded shortly after the window itself appears.
const POPUP_STEPS_MS: [u64; 7] = [0, 120, 350, 800, 1600, 3000, 6000];
const POPUP_RECHECK: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Looking,
    // 0: a decline control was used, a close request may follow. 1: close was requested.
    Acted(u8),
    Done,
}

struct Watch {
    pid: u32,
    seen: Instant,
    checks: usize,
    next: Instant,
    stage: Stage,
    ocr: Option<(Frame, Option<String>)>,
    ocr_runs: u8,
    last_ocr: Option<Instant>,
    pending: bool,
    offered: bool,
}

impl Watch {
    fn new(pid: u32) -> Self {
        let now = Instant::now();
        Self {
            pid,
            seen: now,
            checks: 0,
            next: now,
            stage: Stage::Looking,
            ocr: None,
            ocr_runs: 0,
            last_ocr: None,
            pending: false,
            offered: false,
        }
    }
}

enum Exit {
    Button(HWND, String),
    Control(IUIAutomationElement, String),
}

/// Cheap window facts only. A candidate is a small, visible, top-level window
/// that accompanies another window of its application or floats above it.
pub(super) fn popup_candidate(hwnd: HWND, pid: u32, process: &str) -> bool {
    unsafe {
        if GetAncestor(hwnd, GA_ROOT) != hwnd
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
        {
            return false;
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_err()
            || !(180..=1100).contains(&(rc.right - rc.left))
            || !(90..=820).contains(&(rc.bottom - rc.top))
        {
            return false;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TRANSPARENT.0 != 0 {
            return false;
        }
        let owned = !GetWindow(hwnd, GW_OWNER).unwrap_or_default().0.is_null();
        let floating = ex & (WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0 | WS_EX_NOACTIVATE.0) != 0;
        let sibling = || {
            enumerate_visible_windows().into_iter().any(|other| {
                let other = HWND(other as *mut _);
                let mut owner = 0;
                GetWindowThreadProcessId(other, Some(&mut owner));
                other != hwnd
                    && owner == pid
                    && GetWindowLongW(other, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
                    && GetWindow(other, GW_OWNER).unwrap_or_default() != hwnd
                    && GetWindowTextLengthW(other) > 0
            })
        };
        (owned || floating || sibling()) && may_inspect(hwnd, process)
    }
}

impl Automatic {
    pub(super) fn new() -> Self {
        let (tx, jobs) = mpsc::sync_channel(1);
        let (done, rx) = mpsc::channel();
        thread::spawn(move || ocr_task(jobs, done));
        Self {
            hwnd: 0,
            revision: 0,
            epoch: 0,
            foreground_event: 0,
            tx,
            rx,
            busy: false,
            settling: None,
            result: None,
            last_sample: None,
            receipts: HashMap::new(),
            thumbnail: None,
            retry_ocr: None,
            reported_error: None,
            popups: HashMap::new(),
            popup_hits: HashMap::new(),
        }
    }
    pub(super) fn tick(&mut self, front: usize, revision: u64, ctx: &TrayGlobalContext) -> bool {
        let fg_event = FOREGROUND_SEQUENCE.load(Ordering::Acquire);
        if self.hwnd != front || self.revision != revision || self.foreground_event != fg_event {
            self.foreground_event = fg_event;
            self.thumbnail = None;
            self.hwnd = front;
            self.revision = revision;
            self.epoch = self.epoch.wrapping_add(1);
            self.settling = None;
            self.result = None;
            self.last_sample = None;
            self.receipts
                .retain(|&h, _| unsafe { IsWindow(HWND(h as *mut _)).as_bool() });
        }
        if let Ok(response) = self.rx.try_recv() {
            self.busy = false;
            self.retry_ocr = response
                .offer
                .is_err()
                .then(|| Instant::now() + Duration::from_secs(20));
            if response.job.popup {
                if let Some(w) = self.popups.get_mut(&response.job.hwnd) {
                    w.pending = false;
                    if response.offer.is_ok() {
                        w.ocr = Some((response.job.frame, response.popup));
                        w.next = Instant::now();
                    }
                }
            } else if response.job.epoch == self.epoch && response.job.hwnd == front {
                if let Err(msg) = &response.offer {
                    if self.reported_error.as_ref() != Some(msg) {
                        self.reported_error = Some(msg.clone());
                        ctx.state.lock().unwrap().record_audit(
                            "engine:ocr".into(),
                            "画面文字识别".into(),
                            "QuietDesk.exe".into(),
                            String::new(),
                            String::new(),
                            "组件状态".into(),
                            AuditOutcome::Notice,
                            format!("本机文字识别暂不可用，将自动重试。{msg}"),
                        );
                    }
                } else {
                    self.reported_error = None;
                }
                if self
                    .receipts
                    .get(&front)
                    .is_some_and(|r| response.clears(r))
                    && foreground(HWND(front as *mut _), response.job.pid)
                {
                    // This negative result describes the actual intervening frame.
                    // The initial card may already have reappeared while OCR was working.
                    self.receipts.remove(&front);
                    self.settling = None;
                    self.thumbnail = None;
                }
                self.result = Some(response);
                self.last_sample = None;
                return true;
            }
        }
        // Briefly watch after a real attempt, including between ordinary sweeps, so that
        // a short clear interval in the same HWND can be witnessed without user input.
        self.receipts.get(&front).is_some_and(|r| {
            !r.observed
                && r.issued.elapsed() < Duration::from_secs(4)
                && r.last_probe.elapsed() >= Duration::from_millis(400)
        })
    }
    pub(super) fn needs_tree(&mut self, hwnd: HWND, pid: u32, ocr_ready: bool) -> bool {
        if !idle() {
            return false;
        }
        if ocr_ready || self.result.is_none() {
            return true;
        }
        // Once the full frame has a result, most idle sweeps only read this thumbnail.
        let Some(now) = Frame::capture_size(hwnd, pid, 144., 96.) else {
            return false;
        };
        if self
            .thumbnail
            .as_ref()
            .is_some_and(|(prev, time)| prev.same(&now) && time.elapsed() < Duration::from_secs(7))
        {
            return false;
        }
        self.thumbnail = Some((now, Instant::now()));
        true
    }
    pub(super) fn has_receipt(&self, h: usize, pid: u32) -> bool {
        self.receipts.get(&h).is_some_and(|r| r.pid == pid)
    }
    pub(super) fn holds(&mut self, hwnd: HWND, pid: u32, dry: bool, auto_target: bool) -> bool {
        let key = hwnd.0 as usize;
        let Some(r) = self.receipts.get_mut(&key) else {
            return false;
        };
        if r.pid != pid || (r.observed && !dry) {
            self.receipts.remove(&key);
            return false;
        }
        if !foreground(hwnd, pid) || r.last_probe.elapsed() < Duration::from_millis(400) {
            return true;
        }
        r.last_probe = Instant::now();
        let Some(frame) = Frame::capture(hwnd, pid) else {
            return true;
        };
        // A layout move cannot count as disappearance; compare the same client-relative region.
        let anchor = r.location(&frame, &r.anchor);
        if receiver(hwnd, pid, &anchor).is_none() && inside(&anchor, &frame.screen) {
            return true;
        }
        if frame
            .crop(&anchor)
            .is_some_and(|current| Receipt::looks_unchanged(&r.image, &current))
        {
            r.missing = None;
            return true;
        }
        if r.missing.is_none() {
            r.missing = Some(Instant::now());
            self.last_sample = None;
        }
        if !(r.was_ocr && auto_target) && r.missing.unwrap().elapsed() < Duration::from_millis(500)
        {
            return true;
        }
        if !auto_target {
            self.receipts.remove(&key);
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn inspect(
        &mut self,
        ctx: &TrayGlobalContext,
        hwnd: HWND,
        snapshot: &mut WindowSnapshot,
        scopes: &mut Vec<Option<RectBox>>,
        uia: Option<&IUIAutomation>,
        forbidden: &[String],
        dry: bool,
    ) {
        if !idle() || !foreground(hwnd, snapshot.pid) || !may_inspect(hwnd, &snapshot.process_name)
        {
            return;
        }
        let Some(client_bounds) = client(hwnd) else {
            return;
        };
        append_children(hwnd, snapshot, scopes);
        if has_password(snapshot) || protected_controls(snapshot, forbidden) {
            return;
        }
        // UIA providers can take time or return stale objects. Re-read both pieces of evidence and
        // resolve the actual dismiss control again immediately before invocation.
        if let Some(offer) = detect_controls(snapshot, scopes, forbidden) {
            let (mut fresh, live, mut fresh_scopes) =
                build_window_snapshot(hwnd, snapshot.pid, &snapshot.process_name, uia);
            append_children(hwnd, &mut fresh, &mut fresh_scopes);
            if has_password(&fresh) || protected_controls(&fresh, forbidden) {
                return;
            }
            let Some(verified) = detect_controls(&fresh, &fresh_scopes, forbidden) else {
                return;
            };
            if offer.heading != verified.heading
                || offer.dismiss != verified.dismiss
                || offer.target != verified.target
                || offer.anchor != verified.anchor
            {
                return;
            }
            let Some(index) = verified.node_index else {
                return;
            };
            let Some(node) = fresh.nodes.get(index) else {
                return;
            };
            let Some(frame) = Frame::capture(hwnd, snapshot.pid) else {
                return;
            };
            let method = if let Some(button) = native_id(&node.node_id) {
                Delivery::Button(button, node.name.clone())
            } else if let Some(element) = live.get(&node.node_id) {
                Delivery::Control(element.clone(), node.name.clone())
            } else {
                return;
            };
            self.apply(ctx, hwnd, &fresh, &frame, &verified, method, dry);
            return;
        }
        let key = hwnd.0 as usize;
        if self.receipts.get(&key).is_some_and(|r| !r.was_ocr) {
            self.receipts.remove(&key);
        }
        if editable_surface(snapshot, &client_bounds) {
            return;
        }
        if self
            .last_sample
            .is_some_and(|t| t.elapsed() < Duration::from_millis(750))
        {
            return;
        }
        self.last_sample = Some(Instant::now());
        let Some(frame) = Frame::capture(hwnd, snapshot.pid) else {
            return;
        };
        if let Some(result) = self.result.as_ref() {
            if result.job.pid == snapshot.pid && result.valid_for(&frame) {
                match &result.offer {
                    Ok(Some(offer)) => {
                        let verified = OfferMatch {
                            heading: offer.heading.clone(),
                            dismiss: offer.dismiss.clone(),
                            target: frame.screen_rect(&offer.target),
                            anchor: frame.screen_rect(&offer.anchor),
                            card: offer.card.as_ref().map(|r| frame.screen_rect(r)),
                            node_index: None,
                        };
                        // The captured client including the original offer, decline and protection
                        // text is byte-identical to the recognized input. No desktop mouse movement.
                        self.apply(
                            ctx,
                            hwnd,
                            snapshot,
                            &frame,
                            &verified,
                            Delivery::Pixels,
                            dry,
                        );
                    }
                    Ok(None) => {
                        // This can also be a regular OCR pass that began before the
                        // second clear observation, while its input is still visible.
                        let clear = self.receipts.get(&key).is_some_and(|r| {
                            r.pid == snapshot.pid
                                && result.job.submitted >= r.issued
                                && r.checks_absence(&frame, self.settling.as_ref())
                        });
                        if clear {
                            self.receipts.remove(&key);
                        }
                    }
                    Err(_) => {
                        // A missing model or unavailable helper is allowed to recover. Do not
                        // restart a failed OCR process every sweep on an idle desktop.
                        if self.last_failure_due() {
                            self.result = None;
                        }
                    }
                }
                return;
            }
        }
        if self.busy || self.retry_ocr.is_some_and(|t| t > Instant::now()) {
            return;
        }
        let checks_receipt = self
            .receipts
            .get(&key)
            .filter(|r| {
                r.pid == snapshot.pid
                    && r.checks_absence(&frame, self.settling.as_ref())
                    && receiver(hwnd, snapshot.pid, &r.location(&frame, &r.target)).is_some()
            })
            .map(|r| r.issued);
        // Prioritize a clear frame: waiting for another complete sweep can lose the
        // only screen without the card when an app repeats its promotion quickly.
        let motion = if checks_receipt.is_some() {
            None
        } else {
            match self.settling.as_ref().map(|before| before.change(&frame)) {
                Some(Change::Same) => None,
                Some(Change::Patch(rect)) => Some(rect),
                _ => {
                    self.settling = Some(frame);
                    return;
                }
            }
        };
        self.settling = Some(frame.clone());
        let job = Job {
            hwnd: hwnd.0 as usize,
            pid: snapshot.pid,
            epoch: self.epoch,
            frame,
            motion,
            forbidden: forbidden.to_vec(),
            submitted: Instant::now(),
            checks_receipt,
            popup: false,
        };
        if self.tx.try_send(job).is_ok() {
            self.busy = true;
        }
    }

    fn last_failure_due(&self) -> bool {
        self.result
            .as_ref()
            .is_some_and(|r| r.job.submitted.elapsed() >= Duration::from_secs(20))
    }

    fn apply(
        &mut self,
        ctx: &TrayGlobalContext,
        hwnd: HWND,
        snapshot: &WindowSnapshot,
        frame: &Frame,
        offer: &OfferMatch,
        method: Delivery,
        dry: bool,
    ) {
        let Some(anchor) = frame.crop(&offer.anchor) else {
            return;
        };
        let Some(button_image) = frame.crop(&offer.target) else {
            return;
        };
        let Some(hit) = receiver(hwnd, snapshot.pid, &offer.target) else {
            return;
        };
        if receiver(hwnd, snapshot.pid, &offer.anchor).is_none() || !idle() {
            return;
        }
        if let Some(receipt) = self.receipts.get_mut(&(hwnd.0 as usize)) {
            if receipt.pid == snapshot.pid
                && !(receipt.observed && !dry)
                && receipt.same_card(frame, offer)
            {
                receipt.missing = None;
                receipt.client = frame.screen.clone();
                receipt.anchor = offer.anchor.clone();
                receipt.target = offer.target.clone();
                receipt.heading = offer.heading.clone();
                receipt.dismiss = offer.dismiss.clone();
                receipt.image = anchor;
                receipt.button_image = button_image;
                return;
            }
        }
        let (rule, name) = match method {
            Delivery::Pixels => ("auto:ocr", "自动识别 · 画面文字"),
            _ => ("auto:uia", "自动识别 · 界面控件"),
        };
        if !may_inspect(hwnd, &snapshot.process_name)
            || ctx.quit.load(Ordering::SeqCst)
            || ctx.visual.cached().learning
        {
            return;
        }
        {
            let state = ctx.state.lock().unwrap();
            if !state.config.enabled
                || state.config.dry_run != dry
                || state.picker_active
                || !state.auto_allowed(&snapshot.process_name)
            {
                return;
            }
        }
        let valid = || {
            self.foreground_event == FOREGROUND_SEQUENCE.load(Ordering::Acquire)
                && idle()
                && !ctx.quit.load(Ordering::SeqCst)
                && receiver(hwnd, snapshot.pid, &offer.target) == Some(hit)
                && receiver(hwnd, snapshot.pid, &offer.anchor).is_some()
        };
        if !valid() {
            return;
        }
        let delivery = match method {
            Delivery::Button(button, ref caption) => {
                if hit != button || child_text(button).as_ref() != Some(caption) || !valid() {
                    return;
                }
                if dry {
                    Ok(())
                } else {
                    unsafe { PostMessageW(button, BM_CLICK, WPARAM(0), LPARAM(0)) }.map_err(|_| ())
                }
            }
            Delivery::Control(ref el, ref caption) => unsafe {
                if el.CurrentName().ok().map(|s| s.to_string()).as_ref() != Some(caption)
                    || !el.CurrentIsEnabled().is_ok_and(|v| v.as_bool())
                    || el.CurrentIsOffscreen().is_ok_and(|v| v.as_bool())
                {
                    return;
                }
                let b = el.CurrentBoundingRectangle().unwrap_or_default();
                if as_box(b) != offer.target {
                    return;
                }
                let pattern = el
                    .GetCurrentPattern(UIA_InvokePatternId)
                    .ok()
                    .and_then(|p| p.cast::<IUIAutomationInvokePattern>().ok());
                if !valid() {
                    return;
                }
                if dry {
                    Ok(())
                } else if let Some(invoke) = pattern {
                    invoke.Invoke().map_err(|_| ())
                } else {
                    press_verified(hwnd, snapshot.pid, hit, frame, offer, &valid)
                }
            },
            Delivery::Pixels => {
                if dry {
                    Ok(())
                } else {
                    press_verified(hwnd, snapshot.pid, hit, frame, offer, &valid)
                }
            }
        };
        // A failed provider call may have delivered the action before its reply was lost.
        // Latch the same on-screen promotion even in that case.
        self.receipts.insert(
            hwnd.0 as usize,
            Receipt {
                pid: snapshot.pid,
                observed: dry,
                anchor: offer.anchor.clone(),
                target: offer.target.clone(),
                image: anchor,
                button_image,
                issued: Instant::now(),
                client: frame.screen.clone(),
                missing: None,
                last_probe: Instant::now(),
                heading: offer.heading.clone(),
                dismiss: offer.dismiss.clone(),
                was_ocr: rule == "auto:ocr",
            },
        );
        let (outcome, verb) = if dry {
            (AuditOutcome::DryRunMatched, "试运行识别")
        } else if delivery.is_ok() {
            (AuditOutcome::Attempted, "已尝试关闭")
        } else {
            (AuditOutcome::Notice, "关闭结果未确认")
        };
        ctx.state.lock().unwrap().record_audit(
            rule.into(),
            name.into(),
            snapshot.process_name.clone(),
            snapshot.window_title.clone(),
            snapshot.window_class.clone(),
            verb.into(),
            outcome,
            format!(
                "{}「{}」 · 识别到「{}」",
                verb, offer.dismiss, offer.heading
            ),
        );
    }
}

impl Automatic {
    /// Popup windows whose next examination is due, and the wait until the nearest one.
    pub(super) fn due_popups(&mut self) -> (Vec<usize>, Duration) {
        self.popups.retain(|&h, _| unsafe {
            let hwnd = HWND(h as *mut _);
            IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool()
        });
        let now = Instant::now();
        let mut wait = Duration::from_millis(250);
        let mut due = Vec::new();
        for (&h, w) in &mut self.popups {
            if w.stage == Stage::Done {
                continue;
            }
            if w.next <= now && w.offered {
                // The last offer was not taken up, for example while detection is
                // paused or the window stopped being a candidate. Do not spin on it.
                w.offered = false;
                w.next = now + Duration::from_millis(200);
            }
            if w.next <= now {
                if due.len() < 8 {
                    w.offered = true;
                    due.push(h);
                }
            } else {
                wait = wait.min(w.next - now);
            }
        }
        (due, wait.max(Duration::from_millis(30)))
    }

    /// Starts or continues watching a candidate. Returns whether it is examined now;
    /// the schedule advances here so that a skipped examination cannot spin.
    pub(super) fn popup_due(&mut self, hwnd: usize, pid: u32) -> bool {
        let now = Instant::now();
        let w = self.popups.entry(hwnd).or_insert_with(|| Watch::new(pid));
        if w.pid != pid {
            *w = Watch::new(pid);
        }
        if w.stage == Stage::Done || w.next > now {
            return false;
        }
        w.offered = false;
        w.checks += 1;
        w.next = match (w.stage, POPUP_STEPS_MS.get(w.checks)) {
            (Stage::Looking, Some(&ms)) => (w.seen + Duration::from_millis(ms)).max(now),
            (Stage::Looking, None) => now + POPUP_RECHECK,
            _ => now + Duration::from_millis(400),
        };
        true
    }

    /// Examines one popup candidate. Returns true when the popup is being handled
    /// here, so that no other detector acts on the same window.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn inspect_popup(
        &mut self,
        ctx: &TrayGlobalContext,
        hwnd: HWND,
        snapshot: &mut WindowSnapshot,
        scopes: &mut Vec<Option<RectBox>>,
        live: &HashMap<String, IUIAutomationElement>,
        forbidden: &[String],
        dry: bool,
    ) -> bool {
        let key = hwnd.0 as usize;
        let Some(stage) = self.popups.get(&key).map(|w| w.stage) else {
            return false;
        };
        if stage == Stage::Done {
            return true;
        }
        if !popup_shape(snapshot) || is_any_mouse_button_down() {
            return false;
        }
        append_children(hwnd, snapshot, scopes);
        let offer = if has_password(snapshot) {
            None
        } else {
            detect_popup_controls(snapshot, forbidden)
        };
        if let Stage::Acted(step) = stage {
            // The decline control was used and the same offer is still displayed.
            let w = self.popups.get_mut(&key).unwrap();
            if step == 0 && !dry && offer.is_some() {
                let _ = unsafe { PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)) };
                w.stage = Stage::Acted(1);
                w.next = Instant::now() + Duration::from_millis(500);
            } else {
                w.stage = Stage::Done;
                if step == 1 {
                    ctx.state.lock().unwrap().record_audit(
                        "auto:popup".into(),
                        "自动识别 · 推广弹窗".into(),
                        snapshot.process_name.clone(),
                        snapshot.window_title.clone(),
                        snapshot.window_class.clone(),
                        "弹窗未关闭".into(),
                        AuditOutcome::Notice,
                        "弹窗没有响应关闭请求，已保留。可以用「拾取」为它单独添加规则。".into(),
                    );
                }
            }
            return true;
        }
        if let Some(offer) = offer {
            let exit = offer
                .exit
                .and_then(|i| snapshot.nodes.get(i))
                .and_then(|n| {
                    native_id(&n.node_id)
                        .map(|b| Exit::Button(b, n.name.clone()))
                        .or_else(|| {
                            live.get(&n.node_id)
                                .map(|el| Exit::Control(el.clone(), n.name.clone()))
                        })
                });
            self.popup_act(ctx, hwnd, snapshot, &offer.heading, exit, "界面控件", dry);
            return true;
        }
        if has_password(snapshot) || protected_controls(snapshot, forbidden) {
            return false;
        }
        // Controls that can be read and are not an offer settle the question. Only a
        // window which exposes next to no text is read from its picture.
        let readable: usize = snapshot
            .nodes
            .iter()
            .filter(|n| !n.is_offscreen)
            .map(|n| n.name.trim().chars().count())
            .sum();
        if readable >= 40
            || snapshot
                .nodes
                .iter()
                .any(|n| !n.is_offscreen && matches!(n.control_type.as_str(), "Edit" | "Password"))
        {
            return false;
        }
        let Some(frame) = Frame::capture_window(hwnd) else {
            return false;
        };
        let retry = self.retry_ocr.is_some_and(|t| t > Instant::now());
        let busy = self.busy;
        let known = self.popups.get(&key).and_then(|w| {
            let (seen, verdict) = w.ocr.as_ref()?;
            (!matches!(seen.change(&frame), Change::Scene)).then(|| verdict.clone())
        });
        match known {
            Some(Some(heading)) => {
                self.popup_act(ctx, hwnd, snapshot, &heading, None, "画面文字", dry);
                return true;
            }
            Some(None) => return false,
            None => {}
        }
        let w = self.popups.get_mut(&key).unwrap();
        let allowed =
            w.ocr_runs < 6 || !w.last_ocr.is_some_and(|t| t.elapsed() < POPUP_RECHECK);
        if w.pending || !allowed || retry {
            return false;
        }
        if busy {
            w.next = w.next.min(Instant::now() + Duration::from_millis(150));
            return false;
        }
        let job = Job {
            hwnd: key,
            pid: snapshot.pid,
            epoch: self.epoch,
            frame,
            motion: None,
            forbidden: forbidden.to_vec(),
            submitted: Instant::now(),
            checks_receipt: None,
            popup: true,
        };
        if self.tx.try_send(job).is_ok() {
            self.busy = true;
            w.pending = true;
            w.ocr_runs = w.ocr_runs.saturating_add(1);
            w.last_ocr = Some(Instant::now());
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn popup_act(
        &mut self,
        ctx: &TrayGlobalContext,
        hwnd: HWND,
        snapshot: &WindowSnapshot,
        heading: &str,
        exit: Option<Exit>,
        via: &str,
        dry: bool,
    ) {
        let key = hwnd.0 as usize;
        let mut owner = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
        }
        if owner != snapshot.pid
            || !unsafe { IsWindowVisible(hwnd).as_bool() }
            || is_any_mouse_button_down()
            || !may_inspect(hwnd, &snapshot.process_name)
            || ctx.quit.load(Ordering::SeqCst)
            || ctx.visual.cached().learning
        {
            return;
        }
        {
            let state = ctx.state.lock().unwrap();
            if !state.config.enabled
                || state.config.dry_run != dry
                || state.picker_active
                || !state.auto_allowed(&snapshot.process_name)
            {
                return;
            }
        }
        let audit = |action: &str, outcome: AuditOutcome, detail: String| {
            ctx.state.lock().unwrap().record_audit(
                "auto:popup".into(),
                "自动识别 · 推广弹窗".into(),
                snapshot.process_name.clone(),
                snapshot.window_title.clone(),
                snapshot.window_class.clone(),
                action.into(),
                outcome,
                detail,
            );
        };
        let Some(w) = self.popups.get_mut(&key) else {
            return;
        };
        if dry {
            w.stage = Stage::Done;
            audit(
                "试运行识别",
                AuditOutcome::DryRunMatched,
                format!("通过{via}识别到推广弹窗「{heading}」，试运行模式未关闭"),
            );
            return;
        }
        // An application that reopens its popup at once is left alone for a while.
        let hits = self
            .popup_hits
            .entry(snapshot.process_name.to_ascii_lowercase())
            .or_default();
        hits.retain(|t| t.elapsed() < Duration::from_secs(60));
        if hits.len() >= 6 {
            w.stage = Stage::Done;
            if hits.len() == 6 {
                hits.push(Instant::now());
                audit(
                    "暂停关闭",
                    AuditOutcome::SkippedCircuitBreaker,
                    "该应用一分钟内反复弹出推广窗口，已暂停自动关闭一分钟".into(),
                );
            }
            return;
        }
        hits.push(Instant::now());
        let mut used = None;
        match exit {
            Some(Exit::Button(button, caption)) => {
                if child_text(button).as_ref() == Some(&caption)
                    && unsafe { PostMessageW(button, BM_CLICK, WPARAM(0), LPARAM(0)) }.is_ok()
                {
                    used = Some(caption);
                }
            }
            Some(Exit::Control(el, caption)) => unsafe {
                let current = el.CurrentName().ok().map(|s| s.to_string());
                let pattern = el
                    .GetCurrentPattern(UIA_InvokePatternId)
                    .ok()
                    .and_then(|p| p.cast::<IUIAutomationInvokePattern>().ok());
                if current.as_ref() == Some(&caption)
                    && el.CurrentIsEnabled().is_ok_and(|v| v.as_bool())
                    && pattern.is_some_and(|p| p.Invoke().is_ok())
                {
                    used = Some(caption);
                }
            },
            None => {}
        }
        let (how, step) = match used {
            Some(caption) => (format!("已点按「{}」", caption.trim()), 0),
            None => {
                let _ = unsafe { PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)) };
                ("已请求关闭弹窗".to_string(), 1)
            }
        };
        w.stage = Stage::Acted(step);
        w.next = Instant::now() + Duration::from_millis(350);
        audit(
            "已尝试关闭",
            AuditOutcome::Attempted,
            format!("{how} · 通过{via}识别到推广弹窗「{heading}」"),
        );
    }
}

enum Delivery {
    Button(HWND, String),
    Control(IUIAutomationElement, String),
    Pixels,
}

fn as_box(r: RECT) -> RectBox {
    RectBox {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}
fn native_id(key: &str) -> Option<HWND> {
    usize::from_str_radix(key.strip_prefix("win32:")?, 16)
        .ok()
        .map(|h| HWND(h as *mut _))
}

fn child_text(hwnd: HWND) -> Option<String> {
    let mut text = [0u16; 224];
    let mut used = 0usize;
    let ok = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_GETTEXT,
            WPARAM(text.len()),
            LPARAM(text.as_mut_ptr() as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            30,
            Some(&mut used),
        )
    };
    if ok.0 == 0 || used == 0 || used >= text.len() - 1 {
        return None;
    }
    Some(String::from_utf16_lossy(&text[..used]))
}

unsafe extern "system" fn collect_child(hwnd: HWND, param: LPARAM) -> BOOL {
    let out = &mut *(param.0 as *mut Vec<HWND>);
    if IsWindowVisible(hwnd).as_bool() {
        out.push(hwnd);
    }
    BOOL((out.len() < 160) as i32)
}

fn has_password(snapshot: &WindowSnapshot) -> bool {
    snapshot
        .nodes
        .iter()
        .any(|n| !n.is_offscreen && n.control_type == "Password")
}

fn editable_surface(snapshot: &WindowSnapshot, client: &RectBox) -> bool {
    let area = i64::from(client.width()) * i64::from(client.height());
    snapshot.nodes.iter().any(|n| {
        !n.is_offscreen
            && (n.control_type == "Edit"
                || n.class_name.to_ascii_lowercase().starts_with("richedit"))
            && i64::from(n.bounds.width()) * i64::from(n.bounds.height()) * 4 >= area
    })
}

fn append_children(root: HWND, snapshot: &mut WindowSnapshot, scopes: &mut Vec<Option<RectBox>>) {
    let mut children = Vec::new();
    unsafe {
        let _ = EnumChildWindows(
            root,
            Some(collect_child),
            LPARAM(&mut children as *mut Vec<HWND> as isize),
        );
    }
    let started = Instant::now();
    for hwnd in children {
        if started.elapsed() > Duration::from_millis(100) {
            break;
        }
        let class = get_window_class_name(hwnd);
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) };
        let ct = if class.eq_ignore_ascii_case("Static") {
            "Text"
        } else if class.eq_ignore_ascii_case("Button")
            && matches!(style & 0xf, 0 | 1 | 11 | 12 | 13)
        {
            "Button"
        } else if class.eq_ignore_ascii_case("Edit")
            || class.to_ascii_lowercase().starts_with("richedit")
        {
            if style & 32 != 0 {
                "Password"
            } else {
                "Edit"
            }
        } else {
            continue;
        };
        let mut owner = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
        }
        if owner != snapshot.pid {
            continue;
        }
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rc) }.is_err() {
            continue;
        }
        let bounds = as_box(rc);
        if !inside(&bounds, &snapshot.bounds) {
            continue;
        }
        let text = if ct == "Edit" || ct == "Password" {
            String::new()
        } else {
            let Some(name) = child_text(hwnd) else {
                continue;
            };
            name
        };
        let parent = unsafe { GetParent(hwnd) }.unwrap_or_default();
        let mut rect = RECT::default();
        let scope = if parent != root
            && !parent.0.is_null()
            && unsafe { GetWindowRect(parent, &mut rect) }.is_ok()
        {
            let b = as_box(rect);
            bounded_group(&b, &snapshot.bounds).then_some(b)
        } else {
            None
        };
        let node = UiNode {
            node_id: format!("win32:{:x}", hwnd.0 as usize),
            control_type: ct.into(),
            name: text,
            class_name: class,
            automation_id: String::new(),
            bounds,
            is_enabled: unsafe { IsWindowEnabled(hwnd).as_bool() },
            is_offscreen: false,
            supports_invoke: ct == "Button",
            supports_window_close: false,
            supports_legacy_default: false,
        };
        let duplicate = snapshot.nodes.iter().position(|existing| {
            existing.control_type == node.control_type
                && existing.name.trim() == node.name.trim()
                && existing.bounds == node.bounds
        });
        if let Some(i) = duplicate {
            if ct == "Button" {
                snapshot.nodes[i] = node;
            }
            if scopes[i].is_none() {
                scopes[i] = scope;
            }
        } else {
            snapshot.nodes.push(node);
            scopes.push(scope);
        }
    }
}

// The component never moves the real pointer. Mouse-down can itself remove a card, so do not
// release on a newly exposed control. A missing reply is recorded and the episode stays latched.
fn press_verified(
    root: HWND,
    pid: u32,
    hit: HWND,
    original: &Frame,
    offer: &OfferMatch,
    valid: &impl Fn() -> bool,
) -> Result<(), ()> {
    let fresh = Frame::capture(root, pid).ok_or(())?;
    let stable = match original.change(&fresh) {
        Change::Same => true,
        Change::Patch(area) => offer
            .card
            .as_ref()
            .is_some_and(|c| !touches(&area, &expanded(&original.image_rect(c), 4))),
        Change::Scene => false,
    };
    if !stable || !valid() {
        return Err(());
    }
    let (x, y) = offer.target.center();
    let mut point = POINT { x, y };
    if !unsafe { ScreenToClient(hit, &mut point) }.as_bool()
        || point.x < 0
        || point.y < 0
        || point.x > i16::MAX as i32
        || point.y > i16::MAX as i32
    {
        return Err(());
    }
    let pos = LPARAM(((point.y as isize) << 16) | point.x as isize);
    let send = |msg: u32, wparam: usize| unsafe {
        SendMessageTimeoutW(
            hit,
            msg,
            WPARAM(wparam),
            pos,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            140,
            None,
        )
        .0 != 0
    };
    if !send(WM_LBUTTONDOWN, 1) {
        let _ = unsafe { PostMessageW(hit, WM_CANCELMODE, WPARAM(0), LPARAM(0)) };
        return Err(());
    }
    let stable = Frame::capture(root, pid).is_some_and(|after| {
        after.screen == original.screen
            && after.crop(&offer.anchor) == original.crop(&offer.anchor)
            && after.crop(&offer.target) == original.crop(&offer.target)
            && receiver(root, pid, &offer.target) == Some(hit)
            && foreground(root, pid)
            && !is_any_mouse_button_down()
    });
    if !stable || !send(WM_LBUTTONUP, 0) {
        let _ = unsafe { PostMessageW(hit, WM_CANCELMODE, WPARAM(0), LPARAM(0)) };
        return Err(());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RectBox {
        RectBox {
            left,
            top,
            right,
            bottom,
        }
    }
    fn frame(patches: &[RectBox]) -> Frame {
        let mut image = vec![20; 200 * 160];
        for patch in patches {
            for y in patch.top..patch.bottom {
                for x in patch.left..patch.right {
                    image[y as usize * 200 + x as usize] = 190;
                }
            }
        }
        Frame {
            screen: rect(-200, 20, 0, 180),
            width: 200,
            height: 160,
            gray: Arc::from(image),
        }
    }
    fn offer() -> OfferMatch {
        OfferMatch {
            heading: "Upgrade to Premium".into(),
            dismiss: "Not now".into(),
            anchor: rect(55, 50, 113, 60),
            target: rect(56, 82, 90, 95),
            card: Some(rect(40, 35, 160, 113)),
            node_index: None,
        }
    }
    fn answer(motion: Option<RectBox>) -> Answer {
        Answer {
            job: Job {
                hwnd: 1,
                pid: 23,
                epoch: 2,
                frame: frame(&[]),
                motion,
                forbidden: vec![],
                submitted: Instant::now(),
                checks_receipt: None,
                popup: false,
            },
            popup: None,
            offer: Ok(Some(offer())),
        }
    }

    #[test]
    fn isolated_animation_can_never_make_a_changed_offer_actionable() {
        let spinner = rect(171, 128, 180, 136);
        let result = answer(Some(spinner.clone()));
        assert!(result.valid_for(&frame(&[])));
        assert!(result.valid_for(&frame(&[spinner.clone()])));
        assert!(!answer(None).valid_for(&frame(&[spinner.clone()])));
        assert!(!result.valid_for(&frame(&[rect(57, 83, 58, 84)])));
        assert!(!result.valid_for(&frame(&[spinner, rect(66, 55, 67, 56)])));
        assert!(!result.valid_for(&frame(&[rect(10, 2, 60, 16)])));
        let mut moved = frame(&[]);
        moved.screen.left += 3;
        moved.screen.right += 3;
        assert!(!result.valid_for(&moved));
        let mut unboxed = answer(Some(rect(5, 125, 12, 131)));
        unboxed.offer.as_mut().unwrap().as_mut().unwrap().card = None;
        assert!(!unboxed.valid_for(&frame(&[rect(5, 125, 12, 131)])));
    }
    #[test]
    fn an_intervening_clear_frame_rearms_only_its_own_action() {
        let mut proof = offer();
        let mut bars = Vec::new();
        for region in [&proof.anchor, &proof.target] {
            for x in (region.left..region.right).step_by(3) {
                bars.push(rect(x, region.top, x + 1, region.bottom));
            }
        }
        let original = frame(&bars);
        proof.anchor = original.screen_rect(&proof.anchor);
        proof.target = original.screen_rect(&proof.target);
        let issued = Instant::now();
        let mut receipt = Receipt {
            pid: 23,
            observed: false,
            anchor: proof.anchor.clone(),
            target: proof.target.clone(),
            image: original.crop(&proof.anchor).unwrap(),
            button_image: original.crop(&proof.target).unwrap(),
            client: original.screen.clone(),
            heading: proof.heading,
            dismiss: proof.dismiss,
            issued,
            was_ocr: true,
            missing: Some(issued),
            last_probe: issued,
        };
        let clear = frame(&[]);
        // The recognized click could leave a live card with a changing heading or a spinner.
        let sticky = frame(
            &bars
                .iter()
                .filter(|r| r.top == 82)
                .cloned()
                .collect::<Vec<_>>(),
        );
        assert!(!receipt.checks_absence(&sticky, None));
        assert!(!receipt.checks_absence(&original, None));
        assert!(receipt.checks_absence(&clear, None));
        let mut result = answer(None);
        result.job.checks_receipt = Some(issued);
        result.job.frame = clear;
        result.offer = Ok(None);
        // The same promotion is back before recognition of that intervening frame completed.
        assert!(!result.valid_for(&original));
        assert!(result.clears(&receipt));
        receipt.issued = issued + Duration::from_secs(1);
        assert!(!result.clears(&receipt));
        receipt.issued = issued;
        result.job.pid += 1;
        assert!(!result.clears(&receipt));
        result.job.pid -= 1;
        result.offer = Ok(Some(offer()));
        assert!(!result.clears(&receipt));
        result.offer = Err("reader not ready".into());
        assert!(!result.clears(&receipt));
    }

    #[test]
    fn a_visible_receipt_survives_ocr_spelling_and_window_movement() {
        let f = frame(&[]);
        let proof = offer();
        let receipt = Receipt {
            pid: 23,
            observed: false,
            anchor: proof.anchor.clone(),
            target: proof.target.clone(),
            client: f.screen.clone(),
            image: vec![],
            button_image: vec![],
            issued: Instant::now(),
            heading: proof.heading,
            dismiss: proof.dismiss,
            was_ocr: true,
            missing: None,
            last_probe: Instant::now(),
        };
        let mut reread = offer();
        reread.heading = "Upgrade  to  Premium".into();
        reread.dismiss = "Not  now".into();
        let mut moved = f.clone();
        moved.screen.left += 15;
        moved.screen.right += 15;
        reread.anchor.left += 14;
        reread.anchor.right += 14;
        reread.target.left += 17;
        reread.target.right += 17;
        assert!(receipt.same_card(&moved, &reread));
        reread.anchor.top += 57;
        reread.anchor.bottom += 57;
        assert!(!receipt.same_card(&moved, &reread));
    }
}
