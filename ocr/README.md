# QuietDesk 本地文字识别

`OcrWorker.exe` 读取前台窗口的灰度像素，在本机返回文本、置信度和像素坐标。主程序按需启动组件，每次等待新图像时组件会阻塞在输入管道。程序和模型可以离线使用，画面只通过匿名管道和内存传递。

## 发布与构建

将 `dist/OcrWorker.exe` 和 `dist/tessdata/` 一起放进 QuietDesk 的 `components/`。发布包应包含 `THIRD-PARTY.txt` 和 `licenses/` 中的许可文件。

需要重新编译时，在装有 Python 3、CMake 3.31 或更新版本、Ninja 和 MinGW-w64 x64 GCC 的环境运行 `python build_ocr.py`。在 macOS 或 Linux 交叉编译时，工具前缀为 `x86_64-w64-mingw32-`。脚本下载指定提交、验证 SHA-256，然后静态链接 Tesseract 和 Leptonica。Windows 版使用系统的 Windows 10/11 通用运行库。可用 `--jobs 4` 控制并行度，用 `--build-dir` 和 `--output` 指定位置。在 macOS 或 Linux 传入 `--native` 可以编译相同识别代码以做测试。

## 输入与返回值

工作目录为模型目录 `tessdata` 的父目录。管道协议使用小端整数，输入为 `QDG1`、两个 32 位宽高和连续的 8 位灰度像素。单张图像上限为 360 万像素，单边上限为 4096。输出为 `QDR1`、文字段数，以及各段的左、上、右、下坐标、置信度乘以十、UTF-8 字节数和文本。坐标对应输入图像。每帧最多返回 256 段；超时或过于复杂的画面通过 `0xffffffff` 返回失败。

文字预处理使用局部背景色，使同一窗口里的深色和浅色区域均可识别。Tesseract 使用简体中文和英文模型，间距大的同行控件会分别输出，识别结果交给主程序判定是否属于推广卡片。
