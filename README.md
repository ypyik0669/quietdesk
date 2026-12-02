# QuietDesk 自动拦截版

Windows x64 托盘工具。启动后会自动检测 Windows 软件里的推广卡片。内置规则、通用控件检测和本地 OCR 都可以直接使用。截图学习是为漏掉的提示补充个人规则的入口。

## 运行与构建

- 使用发布包时，解压整个目录并启动 `QuietDesk.exe`。在首页点「测试自动检测」可以打开真实练习卡片。程序优先用 Edge 或 Chrome 的独立小窗显示本地控制面板。
- 在 Windows 的 Visual Studio x64 开发者命令提示符中运行 `build-windows.cmd`。需要 Rust、Windows SDK（含 rc.exe）和 .NET Framework 4.8 桌面 C# 编译器。构建产物位于 `dist`。
- `ocr/dist` 提供可以随主程序复制的 x64 识别程序与两套模型。重新从上游源码构建识别组件的步骤在 `ocr/README.md`。随程序分发的许可与版本信息在 `ocr/THIRD-PARTY.txt`、`ocr/licenses`。
- macOS / Linux 的 `cargo run -- --portable` 提供控制面板和模拟示例。桌面监测、截图与实际点击在 Windows 上运行。

## 自动检测如何工作

Windows 的窗口事件和定时检查会捕捉新窗口，也能发现已经打开的软件后来画出的卡片。专用规则优先。通用检测只为当前可见的前台客户端寻找推广内容与本卡片的关闭控件。UI 自动化树或原生子控件提供语义信息。自绘窗口使用本机 Tesseract 中文与英文模型，结合按钮和卡片边界判定。OCR 的抓图通过进程管道传送，不会写入临时图片。

单独弹出的推广小窗走另一条路径，不要求它是前台窗口。`popup_candidate` 用窗口尺寸、属主和样式挑出候选，窗口出现后按 0、120、350、800 毫秒等时刻复查，之后每 8 秒一次。`detect_popup_controls` 和 `detect_popup_ocr` 对整个小窗判定，命中后优先点按拒绝控件，否则发送 `WM_CLOSE`。登录、付款、更新、入会等内容由 `POPUP_GUARD` 保留。

检测与执行分开。程序会核对前台窗口、规则开关、鼠标操作和关闭目标。试运行只写日志。正常模式下，控件和画面识别的日志记录已尝试的动作。各类拒绝入口不明确、带有受保护内容的画面会保留。同一张仍然显示的卡片会抑制重复点击。旧版本保存的规则与整组暂停设置支持迁移。

- `src/automatic.rs` 定义可测试的通用规则、文案与卡片位置条件。
- `src/platform/auto_windows.rs` 负责前台区域取样、异步 OCR 结果复核与自动关闭。`src/platform/windows_engine.rs` 连接 WinEvent、UI Automation 和原有规则引擎。
- `src/platform/ocr.rs` 和 `ocr/worker.cpp` 实现 Rust 与离线识别程序的进程管道。`visual/` 是手动截图学习和练习窗口。
- `ui/index.html` 是嵌入主程序的 QuietDesk 面板。`rules/builtin_rules.json` 是内置的应用专用规则。

## 验证

在源码目录运行 `cargo test --locked`。Windows 上可以运行 `tests\logic-tests\Run-logic-tests.cmd` 验证截图匹配、存储和重试。构建完成后运行 PowerShell 脚本 `.\tests\panel-smoke.ps1 -PackageDir .\dist` 可检查临时便携副本的控制面板和截图组件。

在装有编译器的 Windows 沙盒中，运行 `.\tests\auto-windows\Test-AutoDetection.ps1 -PackageDir .\dist -ChinesePainted` 可以验证未登记软件的原生控件和中英文自绘卡片、延迟出现的推广、进度动画、普通通知和付款确认。同一个测试窗口也能在卡片消失后再次弹出推广，或让带倒计时的卡片停留在屏幕上，用来检查再次拦截和重复点击。在其他专用测试桌面运行时加 `-DedicatedDesktop`。也可用 `-FixtureExe` 指定已从同目录 `UnlistedClient.c` 编译的测试程序。脚本会为每个案例使用独立的进程名，并同时检查实际窗口状态与 QuietDesk 日志。

操作细节见同目录的《使用说明》。
