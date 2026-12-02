pub use crate::automatic::OcrLine;
use crate::model::RectBox;
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

const MAX_DIMENSION: u32 = 4096;
const MAX_PIXELS: u64 = 3_600_000;
const FRAME_TIMEOUT: Duration = Duration::from_secs(10);

fn components() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let path = exe.parent().ok_or("无法定位 QuietDesk 安装目录")?.join("components");
    for name in ["OcrWorker.exe", "tessdata/chi_sim.traineddata", "tessdata/eng.traineddata"] {
        if !path.join(name).is_file() {
            return Err(format!("本地文字识别缺少 {name}，请完整解压安装包"));
        }
    }
    Ok(path)
}

pub fn bundle_available() -> bool {
    components().is_ok()
}

pub struct OcrEngine {
    directory: PathBuf,
    worker: Option<Worker>,
}

impl OcrEngine {
    pub fn bundled() -> Result<Self, String> {
        Ok(Self { directory: components()?, worker: None })
    }

    // Called on the dedicated OCR thread. Only one frame is ever in flight.
    pub fn recognize(&mut self, width: u32, height: u32, gray: &[u8]) -> Result<Vec<OcrLine>, String> {
        let pixels = u64::from(width) * u64::from(height);
        if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION
            || pixels > MAX_PIXELS || pixels != gray.len() as u64
        {
            return Err("文字识别图像尺寸无效".into());
        }
        if self.worker.is_none() {
            self.worker = Some(Worker::spawn(&self.directory)?);
        }
        let (answer, rx) = mpsc::channel();
        let frame = Frame { width, height, gray: gray.to_vec(), answer };
        let result = self.worker.as_ref().unwrap().send.send(frame)
            .map_err(|_| "文字识别组件已退出".to_string())
            .and_then(|_| rx.recv_timeout(FRAME_TIMEOUT).map_err(|e| match e {
                mpsc::RecvTimeoutError::Timeout => "本次文字识别超时".into(),
                mpsc::RecvTimeoutError::Disconnected => "文字识别组件连接已关闭".into(),
            }))
            .and_then(|r| r.map_err(|e| format!("文字识别未完成：{e}")));
        if result.is_err() {
            // A late response must never be applied to a new foreground frame.
            self.worker.take();
        }
        result
    }
}

struct Frame {
    width: u32,
    height: u32,
    gray: Vec<u8>,
    answer: mpsc::Sender<io::Result<Vec<OcrLine>>>,
}

struct Worker {
    child: Child,
    send: mpsc::Sender<Frame>,
}

impl Worker {
    fn spawn(directory: &Path) -> Result<Self, String> {
        let mut cmd = Command::new(directory.join("OcrWorker.exe"));
        cmd.current_dir(directory).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        let mut child = cmd.spawn().map_err(|e| format!("无法启动本地文字识别：{e}"))?;
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let (send, receive) = mpsc::channel::<Frame>();
        let worker = Self { child, send };
        thread::Builder::new().name("quietdesk-ocr-pipe".into()).spawn(move || {
            for frame in receive {
                let result = (|| {
                    input.write_all(b"QDG1")?;
                    input.write_all(&frame.width.to_le_bytes())?;
                    input.write_all(&frame.height.to_le_bytes())?;
                    input.write_all(&frame.gray)?;
                    input.flush()?;
                    read_result(&mut output, frame.width, frame.height)
                })();
                let failed = result.is_err();
                let _ = frame.answer.send(result);
                if failed { break; }
            }
        }).map_err(|e| e.to_string())?;
        Ok(worker)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn read_u32(input: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_result(input: &mut impl Read, width: u32, height: u32) -> io::Result<Vec<OcrLine>> {
    let mut tag = [0; 4];
    input.read_exact(&mut tag)?;
    if &tag != b"QDR1" { return Err(invalid("组件协议不匹配")); }
    let count = read_u32(input)?;
    if count > 256 { return Err(invalid("画面过于复杂或识别超时")); }
    let mut lines = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let left = read_u32(input)?;
        let top = read_u32(input)?;
        let right = read_u32(input)?;
        let bottom = read_u32(input)?;
        let confidence = read_u32(input)?;
        let size = read_u32(input)?;
        if left >= right || top >= bottom || right > width || bottom > height || confidence > 1000 || !(1..=2048).contains(&size) {
            return Err(invalid("文字识别返回了无效位置"));
        }
        let mut bytes = vec![0; size as usize];
        input.read_exact(&mut bytes)?;
        let text = String::from_utf8(bytes).map_err(|_| invalid("文字识别返回了无效文本"))?;
        lines.push(OcrLine {
            text,
            bounds: RectBox { left: left as i32, top: top as i32, right: right as i32, bottom: bottom as i32 },
            confidence: confidence as f32 / 10.0,
        });
    }
    Ok(lines)
}
