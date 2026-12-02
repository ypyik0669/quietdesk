#include <tesseract/baseapi.h>
#include <tesseract/ocrclass.h>
#include <tesseract/resultiterator.h>
#include <leptonica/allheaders.h>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <memory>
#include <string>
#include <vector>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

namespace {
constexpr uint32_t max_dimension = 4096;
constexpr uint32_t max_pixels = 3600000;
constexpr size_t max_runs = 256;
constexpr size_t max_text = 2048;

struct DeletePix {
    void operator()(Pix *pix) const { pixDestroy(&pix); }
};
using Image = std::unique_ptr<Pix, DeletePix>;

struct Run {
    std::string text;
    int left = 0, top = 0, right = 0, bottom = 0;
    float confidence_sum = 0;
    size_t words = 0;
};

bool read_u32(uint32_t &out) {
    uint8_t bytes[4];
    if (std::fread(bytes, 1, 4, stdin) != 4) return false;
    out = uint32_t(bytes[0]) | (uint32_t(bytes[1]) << 8) | (uint32_t(bytes[2]) << 16) | (uint32_t(bytes[3]) << 24);
    return true;
}

void write_u32(uint32_t value) {
    uint8_t bytes[4] = {uint8_t(value), uint8_t(value >> 8), uint8_t(value >> 16), uint8_t(value >> 24)};
    std::fwrite(bytes, 1, 4, stdout);
}

// Estimate the local background, so dark and light controls on the same screen
// both have dark strokes on white paper for Tesseract's layout analysis.
Image prepare(const std::vector<uint8_t> &gray, int width, int height) {
    Image page(pixCreate(width, height, 8));
    if (!page) return {};
    constexpr int step = 12;
    int columns = (width + step - 1) / step;
    int rows = (height + step - 1) / step;
    std::vector<uint8_t> paper(size_t(columns) * rows);
    for (int ty = 0; ty < rows; ++ty) {
        for (int tx = 0; tx < columns; ++tx) {
            int cx = tx * step + step / 2, cy = ty * step + step / 2;
            int histogram[64]{};
            for (int y = std::max(0, cy - 15); y < std::min(height, cy + 16); y += 2)
                for (int x = std::max(0, cx - 15); x < std::min(width, cx + 16); x += 2)
                    ++histogram[gray[size_t(y) * width + x] / 4];
            int peak = int(std::max_element(histogram, histogram + 64) - histogram);
            paper[size_t(ty) * columns + tx] = uint8_t(4 * peak + 2);
        }
    }
    l_uint32 *data = pixGetData(page.get());
    int words = pixGetWpl(page.get());
    for (int y = 0; y < height; ++y) {
        l_uint32 *out = data + size_t(y) * words;
        const uint8_t *background = &paper[size_t(y / step) * columns];
        for (int x = 0; x < width; ++x) {
            int value = gray[size_t(y) * width + x];
            int contrast = std::max(0, std::abs(value - background[x / step]) - 3);
            SET_DATA_BYTE(out, x, std::max(0, 255 - contrast * 9 / 5));
        }
    }
    float scale = std::min(1.4f, std::sqrt(3600000.0f / (float(width) * height)));
    if (scale < 1.12f) return page;
    return Image(pixScaleGrayLI(page.get(), scale, scale));
}

bool recognize(tesseract::TessBaseAPI &api, const std::vector<uint8_t> &pixels, int width, int height,
               std::vector<Run> &runs) {
    Image page = prepare(pixels, width, height);
    if (!page) return false;
    api.SetImage(page.get());
    api.SetSourceResolution(220);
    tesseract::ETEXT_DESC monitor;
    monitor.set_deadline_msecs(6500);
    if (api.Recognize(&monitor) != 0 || monitor.deadline_exceeded()) return false;
    std::unique_ptr<tesseract::ResultIterator> it(api.GetIterator());
    if (!it) return true;
    float sx = float(pixGetWidth(page.get())) / width;
    float sy = float(pixGetHeight(page.get())) / height;
    Run run;
    auto finish = [&] {
        if (!run.words) return;
        run.left = std::clamp(int(std::floor(run.left / sx)), 0, width);
        run.right = std::clamp(int(std::ceil(run.right / sx)), 0, width);
        run.top = std::clamp(int(std::floor(run.top / sy)), 0, height);
        run.bottom = std::clamp(int(std::ceil(run.bottom / sy)), 0, height);
        if (run.left < run.right && run.top < run.bottom) runs.push_back(std::move(run));
        run = Run{};
    };
    do {
        int left, top, right, bottom;
        if (!it->BoundingBox(tesseract::RIL_WORD, &left, &top, &right, &bottom)) continue;
        std::unique_ptr<char[]> word(it->GetUTF8Text(tesseract::RIL_WORD));
        if (!word || !word[0]) continue;
        std::string text(word.get());
        if (text.size() > max_text) continue;
        for (auto &c : text) if (static_cast<unsigned char>(c) < 32) c = ' ';
        int height_px = std::max(bottom - top, run.bottom - run.top);
        if (run.words && (it->IsAtBeginningOf(tesseract::RIL_TEXTLINE)
                || left - run.right > std::max(int(12 * sx), int(1.15f * height_px))
                || run.text.size() + 1 + text.size() > max_text)) finish();
        if (runs.size() >= max_runs) return false; // never classify a truncated result
        if (!run.words) {
            run.left = left; run.top = top; run.right = right; run.bottom = bottom;
        } else {
            run.left = std::min(run.left, left); run.top = std::min(run.top, top);
            run.right = std::max(run.right, right); run.bottom = std::max(run.bottom, bottom);
            run.text.push_back(' ');
        }
        run.text += text;
        run.confidence_sum += std::clamp(it->Confidence(tesseract::RIL_WORD), 0.0f, 100.0f);
        ++run.words;
    } while (it->Next(tesseract::RIL_WORD));
    finish();
    return true;
}
} // namespace

int main() {
#ifdef _WIN32
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
#endif
    setLeptDebugOK(0);
    setMsgSeverity(L_SEVERITY_NONE);
    tesseract::TessBaseAPI api;
    // The parent sets the working directory to the bundle, including Unicode installations.
    if (api.Init("tessdata", "chi_sim+eng", tesseract::OEM_LSTM_ONLY) != 0) return 2;
    api.SetPageSegMode(tesseract::PSM_SPARSE_TEXT);
    char tag[4];
    while (std::fread(tag, 1, 4, stdin) == 4) {
        uint32_t width, height;
        if (std::memcmp(tag, "QDG1", 4) || !read_u32(width) || !read_u32(height)) return 3;
        if (!width || !height || width > max_dimension || height > max_dimension || uint64_t(width) * height > max_pixels) return 3;
        std::vector<uint8_t> pixels(size_t(width) * height);
        if (std::fread(pixels.data(), 1, pixels.size(), stdin) != pixels.size()) return 3;
        std::vector<Run> runs;
        bool ok = recognize(api, pixels, int(width), int(height), runs);
        api.Clear();
        std::fwrite("QDR1", 1, 4, stdout);
        write_u32(ok ? uint32_t(runs.size()) : UINT32_MAX);
        if (ok) for (const auto &r : runs) {
            write_u32(r.left); write_u32(r.top); write_u32(r.right); write_u32(r.bottom);
            write_u32(uint32_t(std::lround(r.confidence_sum * 10 / r.words)));
            write_u32(uint32_t(r.text.size()));
            std::fwrite(r.text.data(), 1, r.text.size(), stdout);
        }
        if (std::fflush(stdout) != 0) return 4;
    }
    return 0;
}
