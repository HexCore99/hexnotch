#pragma once

// Shared between the overlay and the pixel-exact export path.
namespace snip {
using namespace Gdiplus;
using Image = std::unique_ptr<Bitmap>;

enum class Tool {
    Region,
    Pen,
    Line,
    Arrow,
    Rectangle,
    Ellipse,
    Marker,
    Text,
    Step,
    Pixelate,
    Cover,
    Invert,
    Color,
    Size,
    Undo,
    Redo,
    Copy,
    Save,
    Pin,
    Shelf,
    Displays,
    Settings,
    Close,
    Sample,
    CustomColor
};

inline bool drawsBox(Tool tool) {
    return tool == Tool::Rectangle || tool == Tool::Ellipse || tool == Tool::Pixelate ||
           tool == Tool::Cover || tool == Tool::Invert;
}

inline int width(RECT rect) { return rect.right - rect.left; }
inline int height(RECT rect) { return rect.bottom - rect.top; }
inline bool hasArea(RECT rect) { return width(rect) > 0 && height(rect) > 0; }
inline RECT between(POINT a, POINT b) {
    return {std::min(a.x, b.x), std::min(a.y, b.y), std::max(a.x, b.x), std::max(a.y, b.y)};
}
inline Rect asRect(RECT r) { return {r.left, r.top, width(r), height(r)}; }
inline PointF asPoint(POINT p) { return {float(p.x), float(p.y)}; }
inline Color rgb(UINT color, BYTE alpha = 255) {
    return Color(alpha, BYTE(color >> 16), BYTE(color >> 8), BYTE(color));
}
inline Color ink(COLORREF color, BYTE opacity = 255) {
    return Color(opacity, GetRValue(color), GetGValue(color), GetBValue(color));
}

// A top-down DIB keeps screen coordinates and physical pixels aligned.
struct Desktop {
    RECT screen{};
    HDC dc{};
    HBITMAP bitmap{};
    HGDIOBJ original{};
    DWORD *pixels{};

    ~Desktop() {
        if (original)
            SelectObject(dc, original);
        if (bitmap)
            DeleteObject(bitmap);
        if (dc)
            DeleteDC(dc);
    }

    bool capture() {
        const LONG x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        const LONG y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        screen = {x, y, x + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                  y + GetSystemMetrics(SM_CYVIRTUALSCREEN)};
        if (!hasArea(screen))
            return false;
        HDC source = GetDC(nullptr);
        if (!source)
            return false;
        dc = CreateCompatibleDC(source);
        BITMAPINFO info{};
        info.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        info.bmiHeader.biWidth = width(screen);
        info.bmiHeader.biHeight = -height(screen);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        void *data{};
        bitmap = CreateDIBSection(source, &info, DIB_RGB_COLORS, &data, nullptr, 0);
        pixels = static_cast<DWORD *>(data);
        if (dc && bitmap) {
            original = SelectObject(dc, bitmap);
            if (original == HGDI_ERROR)
                original = nullptr;
        }
        bool copied = original && BitBlt(dc, 0, 0, width(screen), height(screen), source, x, y,
                                         SRCCOPY | CAPTUREBLT);
        GdiFlush();
        ReleaseDC(nullptr, source);
        return copied;
    }

    RECT local() const { return {0, 0, width(screen), height(screen)}; }

    const DWORD *row(int y) const { return pixels + size_t(y) * width(screen); }

    COLORREF sample(POINT p) const {
        DWORD pixel = row(std::clamp(
            p.y, 0L, long(height(screen) - 1)))[std::clamp(p.x, 0L, long(width(screen) - 1))];
        return RGB(BYTE(pixel >> 16), BYTE(pixel >> 8), BYTE(pixel));
    }

    Image crop(RECT r) const {
        auto image = std::make_unique<Bitmap>(width(r), height(r), PixelFormat32bppRGB);
        Rect area(0, 0, width(r), height(r));
        BitmapData data{};
        if (image->LockBits(&area, ImageLockModeWrite, PixelFormat32bppRGB, &data) != Ok)
            return {};
        for (int y = 0; y < area.Height; ++y) {
            auto *destination = static_cast<BYTE *>(data.Scan0) + ptrdiff_t(y) * data.Stride;
            std::memcpy(destination, row(r.top + y) + r.left, size_t(area.Width) * sizeof(DWORD));
        }
        if (image->UnlockBits(&data) != Ok)
            return {};
        return image;
    }
};

struct Mark;
inline std::optional<RECT> annotationTextBounds(const Mark &mark);

struct Mark {
    Tool tool{Tool::Pen};
    std::vector<POINT> points;
    std::wstring text;
    COLORREF color{RGB(244, 72, 97)};
    int size{4};
    int number{1};
    std::shared_ptr<Bitmap> raster;
    RECT rasterArea{};
    // The stroke is built as input arrives and shared by moved undo snapshots.
    std::shared_ptr<GraphicsPath> stroke;
    RECT strokeBounds{};
    POINT strokeOffset{};

    bool isStroke() const { return tool == Tool::Pen || tool == Tool::Marker; }

    void extendStroke(POINT at) {
        const POINT last = points.back();
        if (!stroke) {
            stroke = std::make_shared<GraphicsPath>();
            strokeBounds = between(last, at);
            points.push_back(at);
        } else {
            strokeBounds.left = std::min(strokeBounds.left, at.x);
            strokeBounds.top = std::min(strokeBounds.top, at.y);
            strokeBounds.right = std::max(strokeBounds.right, at.x);
            strokeBounds.bottom = std::max(strokeBounds.bottom, at.y);
            points.back() = at;
        }
        stroke->AddLine(float(last.x), float(last.y), float(at.x), float(at.y));
    }

    RECT bounds() const {
        RECT r = between(points.front(), points.back());
        if (tool == Tool::Text) {
            if (auto measured = annotationTextBounds(*this)) {
                InflateRect(&*measured, 3, 3);
                return *measured;
            }
            // An upper bound for invalidation and hit testing, including multiline input.
            int lines = 1, widest = 0, line = 0;
            for (wchar_t ch : text) {
                if (ch == L'\n') {
                    widest = std::max(widest, line);
                    line = 0;
                    ++lines;
                } else {
                    ++line;
                }
            }
            r.right += std::max(widest, line) * size;
            r.bottom += lines * (size * 2 + 4);
        } else if (isStroke()) {
            if (stroke)
                r = strokeBounds;
            OffsetRect(&r, strokeOffset.x, strokeOffset.y);
        }
        int pad = tool == Tool::Arrow                          ? size * 4 + 6
                  : tool == Tool::Step || tool == Tool::Marker ? size * 2 + 12
                                                               : size + 6;
        InflateRect(&r, pad, pad);
        return r;
    }
};

// Pixelation uses whole blocks. The reduced bitmap stores one average per block.
inline bool refreshPixelation(Mark &mark, const Desktop &desktop) {
    RECT requested = between(mark.points.front(), mark.points.back());
    const RECT area = desktop.local();
    if (!IntersectRect(&mark.rasterArea, &requested, &area)) {
        mark.raster.reset();
        return true;
    }
    const RECT r = mark.rasterArea;
    const int block = std::max(4, mark.size * 3);
    const int cols = (width(r) + block - 1) / block, rows = (height(r) + block - 1) / block;
    auto image = std::make_shared<Bitmap>(cols, rows, PixelFormat32bppRGB);
    Rect bitmapArea(0, 0, cols, rows);
    BitmapData data{};
    if (image->LockBits(&bitmapArea, ImageLockModeWrite, PixelFormat32bppRGB, &data) != Ok)
        return false;
    for (int y = 0; y < rows; ++y) {
        auto *out =
            reinterpret_cast<DWORD *>(static_cast<BYTE *>(data.Scan0) + ptrdiff_t(y) * data.Stride);
        for (int x = 0; x < cols; ++x) {
            const int left = r.left + x * block, top = r.top + y * block;
            unsigned red = 0, green = 0, blue = 0;
            const int right = std::min(int(r.right), left + block);
            const int bottom = std::min(int(r.bottom), top + block);
            for (int yy = top; yy < bottom; ++yy) {
                const DWORD *row = desktop.row(yy);
                for (int xx = left; xx < right; ++xx) {
                    red += BYTE(row[xx] >> 16);
                    green += BYTE(row[xx] >> 8);
                    blue += BYTE(row[xx]);
                }
            }
            unsigned count = (right - left) * (bottom - top);
            out[x] = ((red / count) << 16) | ((green / count) << 8) | (blue / count);
        }
    }
    if (image->UnlockBits(&data) != Ok)
        return false;
    mark.raster = std::move(image);
    return true;
}

inline Color contrast(COLORREF color) {
    int luma = 299 * GetRValue(color) + 587 * GetGValue(color) + 114 * GetBValue(color);
    return luma >= 145000 ? Color(255, 16, 17, 23) : rgb(0xffffff);
}

// Annotation sizes are physical pixels, matching the frozen desktop and export.
inline int textSize(const Mark &mark) { return mark.size; }
inline bool paintAnnotationText(Graphics &g, const Mark &mark);

inline void paintMark(Graphics &g, const Mark &mark, const Desktop &desktop) {
    PointF a = asPoint(mark.points.front()), b = asPoint(mark.points.back());
    Rect box = asRect(between(mark.points.front(), mark.points.back()));
    const Color color = ink(mark.color, mark.tool == Tool::Marker ? 99 : 255);
    const float size = mark.tool == Tool::Marker ? mark.size * 3.f : float(mark.size);
    Pen pen(color, size);
    pen.SetStartCap(LineCapRound);
    pen.SetEndCap(LineCapRound);
    pen.SetLineJoin(LineJoinRound);
    SolidBrush brush(color);

    switch (mark.tool) {
    case Tool::Pen:
    case Tool::Marker:
        if (mark.stroke) {
            if (mark.strokeOffset.x || mark.strokeOffset.y) {
                const auto before = g.Save();
                g.TranslateTransform(float(mark.strokeOffset.x), float(mark.strokeOffset.y));
                g.DrawPath(&pen, mark.stroke.get());
                g.Restore(before);
            } else {
                g.DrawPath(&pen, mark.stroke.get());
            }
        } else {
            g.FillEllipse(&brush, a.X + mark.strokeOffset.x - size / 2,
                          a.Y + mark.strokeOffset.y - size / 2, size, size);
        }
        break;
    case Tool::Rectangle:
        g.DrawRectangle(&pen, box);
        break;
    case Tool::Ellipse:
        g.DrawEllipse(&pen, box);
        break;
    case Tool::Line:
        g.DrawLine(&pen, a, b);
        break;
    case Tool::Arrow: {
        float length = std::hypot(b.X - a.X, b.Y - a.Y);
        if (length < 1)
            break;
        float dx = (b.X - a.X) / length, dy = (b.Y - a.Y) / length;
        float head = std::min(length, size * 3 + 8);
        PointF base(b.X - head * dx, b.Y - head * dy);
        g.DrawLine(&pen, a, PointF(base.X + head * .12f * dx, base.Y + head * .12f * dy));
        const float half = head * .42f;
        PointF triangle[] = {
            b, {base.X + half * dy, base.Y - half * dx}, {base.X - half * dy, base.Y + half * dx}};
        g.FillPolygon(&brush, triangle, 3);
        break;
    }
    case Tool::Step: {
        float radius = std::max(11.f, size + 8.f);
        auto label = std::to_wstring(mark.number);
        radius += label.size() > 2 ? 6.f : 0.f;
        RectF circle(a.X - radius, a.Y - radius, 2 * radius, 2 * radius);
        g.FillEllipse(&brush, circle);
        SolidBrush number(contrast(mark.color));
        Font font(L"Segoe UI", radius * .98f, FontStyleBold, UnitPixel);
        StringFormat center;
        center.SetAlignment(StringAlignmentCenter);
        center.SetLineAlignment(StringAlignmentCenter);
        g.DrawString(label.c_str(), -1, &font, circle, &center, &number);
        break;
    }
    case Tool::Text: {
        if (paintAnnotationText(g, mark))
            break;
        Font font(L"Segoe UI", float(textSize(mark)), FontStyleRegular, UnitPixel);
        const auto format = StringFormat::GenericTypographic();
        g.DrawString(mark.text.c_str(), -1, &font, a, format, &brush);
        break;
    }
    case Tool::Cover: {
        SolidBrush mask(Color(255, 12, 13, 16));
        g.FillRectangle(&mask, box);
        break;
    }
    case Tool::Invert: {
        RECT requested = between(mark.points.front(), mark.points.back());
        RECT bounds = desktop.local(), r{};
        if (!IntersectRect(&r, &requested, &bounds))
            break;
        // Read the original desktop in place. Invert marks need no full-size undo buffers.
        Bitmap source(width(bounds), height(bounds), width(bounds) * 4, PixelFormat32bppRGB,
                      reinterpret_cast<BYTE *>(desktop.pixels));
        constexpr ColorMatrix matrix = {{
            {-1, 0, 0, 0, 0},
            {0, -1, 0, 0, 0},
            {0, 0, -1, 0, 0},
            {0, 0, 0, 1, 0},
            {1, 1, 1, 0, 1},
        }};
        ImageAttributes attributes;
        attributes.SetColorMatrix(&matrix);
        g.DrawImage(&source, asRect(r), r.left, r.top, width(r), height(r), UnitPixel, &attributes);
        break;
    }
    case Tool::Pixelate:
        if (mark.raster) {
            auto mode = g.GetInterpolationMode();
            auto offset = g.GetPixelOffsetMode();
            g.SetInterpolationMode(InterpolationModeNearestNeighbor);
            g.SetPixelOffsetMode(PixelOffsetModeHalf);
            g.DrawImage(mark.raster.get(), asRect(mark.rasterArea), 0, 0, mark.raster->GetWidth(),
                        mark.raster->GetHeight(), UnitPixel);
            g.SetPixelOffsetMode(offset);
            g.SetInterpolationMode(mode);
        } else {
            Pen guide(ink(mark.color), 2.f);
            guide.SetDashStyle(DashStyleDash);
            SolidBrush shade(Color(115, 12, 13, 16));
            g.FillRectangle(&shade, box);
            g.DrawRectangle(&guide, box);
        }
        break;
    default:
        break;
    }
}
} // namespace snip
