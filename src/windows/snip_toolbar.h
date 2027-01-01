#pragma once

namespace snip {
// HexNotch supplies the meter renderer and Windows toast publisher to the native worker.
// The worker borrows the host only for this capture and any pins it owns.
struct Host {
    void *renderer;
    void (*notify)(const wchar_t *, const wchar_t *, const wchar_t *);
    BYTE *(*render)(void *, const wchar_t *, float, unsigned, SIZE *);
    void *events;
    bool (*request)(void *, HWND, const wchar_t *);
    bool shelfEnabled;
    bool fullscreen;
};
inline thread_local const Host *host{};

inline std::optional<RECT> annotationTextBounds(const Mark &mark) {
    if (!host || !host->render || mark.text.empty())
        return {};
    SIZE measured{};
    host->render(host->renderer, mark.text.c_str(), float(textSize(mark)), 0, &measured);
    if (measured.cx <= 0 || measured.cy <= 0)
        return {};
    const auto at = mark.points.front();
    return RECT{at.x - 2, at.y - 1, at.x - 2 + measured.cx, at.y - 1 + measured.cy};
}

inline bool paintAnnotationText(Graphics &g, const Mark &mark) {
    if (!host || !host->render)
        return false;
    SIZE measured{};
    auto pixels = host->render(host->renderer, mark.text.c_str(), float(textSize(mark)),
                               ink(mark.color).GetValue(), &measured);
    if (!pixels || measured.cx <= 0 || measured.cy <= 0)
        return false;
    Bitmap mask(measured.cx, measured.cy, measured.cx * 4, PixelFormat32bppPARGB, pixels);
    const auto at = mark.points.front();
    // Captions include a two-pixel horizontal and one-pixel vertical safety inset.
    g.DrawImage(&mask, Rect(at.x - 2, at.y - 1, measured.cx, measured.cy), 0, 0,
                measured.cx, measured.cy, UnitPixel);
    return true;
}

inline SIZE captionSize(const wchar_t *text, float em) {
    SIZE measured{};
    host->render(host->renderer, text, em, 0, &measured);
    return measured;
}

inline void caption(Graphics &g, const wchar_t *text, RECT area, float em, Color color,
                    bool centered = true) {
    SIZE measured{};
    auto pixels = host->render(host->renderer, text, em, color.GetValue(), &measured);
    if (pixels) {
        // The worker owns the premultiplied mask until its next render call.
        Bitmap mask(measured.cx, measured.cy, measured.cx * 4, PixelFormat32bppPARGB, pixels);
        int x = area.left + (centered ? (width(area) - measured.cx) / 2 : 0);
        int y = area.top + (height(area) - measured.cy) / 2;
        auto state = g.Save();
        g.SetClip(asRect(area), CombineModeIntersect);
        g.DrawImage(&mask, Rect(x, y, measured.cx, measured.cy), 0, 0, measured.cx, measured.cy,
                    UnitPixel);
        g.Restore(state);
    } else {
        // Keep controls readable when DirectWrite cannot initialize.
        Font fallback(L"Segoe UI", em, FontStyleRegular, UnitPixel);
        SolidBrush brush(color);
        StringFormat format;
        format.SetAlignment(centered ? StringAlignmentCenter : StringAlignmentNear);
        format.SetLineAlignment(StringAlignmentCenter);
        g.DrawString(
            text, -1, &fallback,
            RectF(float(area.left), float(area.top), float(width(area)), float(height(area))),
            &format, &brush);
    }
}

struct Theme {
    UINT surface, ink, accent;
    bool rounded;
};

struct Command {
    Tool tool;
    const wchar_t *hint;
    unsigned shortcut{};
    int units{32};
};

// Low byte: virtual key. Upper byte: Win32 MOD_* bits.
constexpr unsigned control = MOD_CONTROL << 8, shiftKey = MOD_SHIFT << 8;

constexpr Command commands[] = {
    {Tool::Region, L"Adjust region", L'S'},
    {Tool::Pen, L"Pencil", L'P'},
    {Tool::Line, L"Line", L'D'},
    {Tool::Arrow, L"Arrow", L'A'},
    {Tool::Rectangle, L"Rectangle", L'R'},
    {Tool::Ellipse, L"Ellipse", L'C'},
    {Tool::Marker, L"Highlighter", L'M'},
    {Tool::Text, L"Text", L'T'},
    {Tool::Step, L"Numbered step", L'N'},
    {Tool::Pixelate, L"Pixelate", L'B'},
    {Tool::Cover, L"Solid redaction", L'X'},
    {Tool::Invert, L"Invert colors", L'I'},
    {Tool::Color, L"Color palette"},
    {Tool::Size, L"Stroke size", 0, 43},
    {Tool::Undo, L"Undo", control | 'Z'},
    {Tool::Redo, L"Redo", control | 'Y'},
    {Tool::Copy, L"Copy snip", control | 'C', 66},
    {Tool::Save, L"Save PNG", control | 'S'},
    {Tool::Pin, L"Pin on desktop", control | 'P'},
    {Tool::Shelf, L"Add to Shelf", control | 'H'},
    {Tool::Displays, L"Choose a display", VK_F2},
    {Tool::Settings, L"Snip settings", control | VK_OEM_COMMA},
    {Tool::Close, L"Cancel", VK_ESCAPE},
};

constexpr COLORREF swatches[] = {
    RGB(244, 72, 97),  RGB(253, 147, 68), RGB(255, 221, 72),  RGB(159, 226, 75),  RGB(61, 209, 157),
    RGB(67, 205, 255), RGB(95, 124, 255), RGB(174, 115, 246), RGB(250, 250, 250), RGB(20, 21, 25),
};

inline void panel(Graphics &g, RECT rect, float radius, Color face, Color border) {
    RectF r(float(rect.left), float(rect.top), float(width(rect)), float(height(rect)));
    radius = std::min(radius, std::min(r.Width, r.Height) * .5f);
    SolidBrush fill(face);
    Pen stroke(border, 1);
    if (radius <= 0) {
        g.FillRectangle(&fill, r);
        g.DrawRectangle(&stroke, r);
        return;
    }
    GraphicsPath path;
    const float d = 2 * radius;
    path.AddArc(r.X, r.Y, d, d, 180.f, 90.f);
    path.AddArc(r.GetRight() - d, r.Y, d, d, 270.f, 90.f);
    path.AddArc(r.GetRight() - d, r.GetBottom() - d, d, d, 0.f, 90.f);
    path.AddArc(r.X, r.GetBottom() - d, d, d, 90.f, 90.f);
    path.CloseFigure();
    g.FillPath(&fill, &path);
    g.DrawPath(&stroke, &path);
}

inline void glyph(Graphics &g, Tool tool, float x, float y, float scale, Color color) {
    const auto state = g.Save();
    g.TranslateTransform(x, y);
    g.ScaleTransform(scale, scale);
    Pen pen(color, 1.55f);
    pen.SetStartCap(LineCapRound);
    pen.SetEndCap(LineCapRound);
    pen.SetLineJoin(LineJoinRound);
    SolidBrush fill(color);
    auto line = [&](float x1, float y1, float x2, float y2) { g.DrawLine(&pen, x1, y1, x2, y2); };
    auto path = [&](std::initializer_list<PointF> points) {
        g.DrawLines(&pen, points.begin(), INT(points.size()));
    };
    switch (tool) {
    case Tool::Region:
        path({{3, 7}, {3, 3}, {7, 3}});
        path({{13, 3}, {17, 3}, {17, 7}});
        path({{17, 13}, {17, 17}, {13, 17}});
        path({{7, 17}, {3, 17}, {3, 13}});
        break;
    case Tool::Pen:
        path({{3, 17}, {4, 12}, {13, 3}, {17, 7}, {8, 16}, {3, 17}});
        line(11, 5, 15, 9);
        break;
    case Tool::Line:
        line(4, 16, 16, 4);
        break;
    case Tool::Arrow:
        line(4, 16, 16, 4);
        path({{9, 4}, {16, 4}, {16, 11}});
        break;
    case Tool::Rectangle:
        g.DrawRectangle(&pen, 3.f, 4.f, 14.f, 12.f);
        break;
    case Tool::Ellipse:
        g.DrawEllipse(&pen, 3.f, 4.f, 14.f, 12.f);
        break;
    case Tool::Marker:
        path({{6, 14}, {6, 11}, {13, 3}, {17, 7}, {10, 15}, {6, 14}, {4, 17}});
        line(3, 17, 10, 17);
        break;
    case Tool::Text:
        path({{4, 6}, {4, 4}, {16, 4}, {16, 6}});
        line(10, 4, 10, 16);
        line(7, 16, 13, 16);
        break;
    case Tool::Step:
        g.DrawEllipse(&pen, 2.5f, 2.5f, 15.f, 15.f);
        path({{8, 8}, {10, 6.5f}, {10, 13.5f}});
        line(8, 13.5f, 12, 13.5f);
        break;
    case Tool::Pixelate:
        for (int row = 0; row < 3; ++row)
            for (int col = 0; col < 3; ++col)
                if ((row + col) % 2 == 0 || row == 2)
                    g.FillRectangle(&fill, 3 + 5 * col, 3 + 5 * row, 4, 4);
        break;
    case Tool::Cover:
        g.DrawRectangle(&pen, 3.f, 5.f, 14.f, 10.f);
        g.FillRectangle(&fill, 5.f, 7.f, 10.f, 6.f);
        break;
    case Tool::Invert:
        g.DrawEllipse(&pen, 3.f, 3.f, 14.f, 14.f);
        g.FillPie(&fill, 3.f, 3.f, 14.f, 14.f, 90.f, 180.f);
        break;
    case Tool::Undo:
        path({{7, 4}, {3, 8}, {7, 12}});
        line(3, 8, 11, 8);
        g.DrawArc(&pen, 6.f, 8.f, 11.f, 8.f, 270.f, 180.f);
        break;
    case Tool::Redo:
        path({{13, 4}, {17, 8}, {13, 12}});
        line(17, 8, 9, 8);
        g.DrawArc(&pen, 3.f, 8.f, 11.f, 8.f, 90.f, 180.f);
        break;
    case Tool::Copy:
        path({{6, 14}, {3, 14}, {3, 3}, {13, 3}, {13, 6}});
        g.DrawRectangle(&pen, 7.f, 7.f, 10.f, 10.f);
        break;
    case Tool::Save:
        path({{3, 12}, {3, 16}, {17, 16}, {17, 12}});
        line(10, 3, 10, 12);
        path({{6, 8}, {10, 12}, {14, 8}});
        break;
    case Tool::Pin:
        path({{7, 3}, {13, 3}, {12, 8}, {15, 12}, {5, 12}, {8, 8}, {7, 3}});
        line(10, 12, 10, 17);
        break;
    case Tool::Shelf:
        g.DrawRectangle(&pen, 2.f, 3.f, 16.f, 4.f);
        path({{4, 7}, {4, 17}, {16, 17}, {16, 7}});
        line(8, 11, 12, 11);
        break;
    case Tool::Color:
        g.FillEllipse(&fill, 3.f, 3.f, 14.f, 14.f);
        break;
    case Tool::Size:
        line(3, 5, 17, 5);
        pen.SetWidth(2.5f);
        line(3, 10, 17, 10);
        pen.SetWidth(4.f);
        line(4, 16, 16, 16);
        break;
    case Tool::Displays:
        g.DrawRectangle(&pen, 2.f, 3.f, 16.f, 11.f);
        line(10, 14, 10, 17);
        line(6, 17, 14, 17);
        break;
    case Tool::Settings:
        g.DrawEllipse(&pen, 4.f, 4.f, 12.f, 12.f);
        g.DrawEllipse(&pen, 8.f, 8.f, 4.f, 4.f);
        for (int i = 0; i < 8; ++i) {
            const float angle = i * .78539816f;
            const float dx = std::cos(angle), dy = std::sin(angle);
            line(10 + 6 * dx, 10 + 6 * dy, 10 + 8 * dx, 10 + 8 * dy);
        }
        break;
    case Tool::Close:
        line(5, 5, 15, 15);
        line(15, 5, 5, 15);
        break;
    case Tool::Sample:
        path({{8, 7}, {13, 2}, {18, 7}, {13, 12}});
        path({{9, 8}, {3, 14}, {3, 17}, {6, 17}, {12, 11}});
        break;
    case Tool::CustomColor:
        line(5, 10, 15, 10);
        line(10, 5, 10, 15);
        break;
    default:
        break;
    }
    g.Restore(state);
}

struct Toolbar {
    RECT bounds{}, grip{}, monitor{};
    RECT buttons[std::size(commands)]{};
    // IDs remain stable when the user hides a button. Shortcuts stay available.
    unsigned hidden{};
    bool visible(size_t i) const {
        return commands[i].tool != Tool::Displays &&
               (commands[i].tool != Tool::Shelf || host->shelfEnabled) && !(hidden & (1u << i));
    }

    int nextFocus(int from, bool back) const {
        const int count = int(std::size(commands));
        if (from < 0)
            from = back ? 0 : -1;
        do {
            from = (from + count + (back ? -1 : 1)) % count;
        } while (!visible(from));
        return from;
    }
    RECT palette{};
    RECT colors[std::size(swatches) + 2]{};
    float scale{1.f};

    int px(int dip) const { return std::max(1, int(std::round(float(dip) * scale))); }

    void place(RECT crop, RECT display, std::optional<POINT> position) {
        monitor = display;
        const int inset = px(9), pad = px(5), row = px(34), gap = px(10), gripWidth = px(23);
        const int space = std::max(px(74), width(monitor) - 2 * inset);
        int left = pad + gripWidth, top = pad, used = 0;
        for (size_t i = 0; i < std::size(commands); ++i) {
            if (!visible(i))
                continue;
            int w = px(commands[i].units);
            if (left + w + pad > space && left > pad) {
                top += row;
                left = pad;
            }
            buttons[i] = {left, top, left + w, top + row};
            left += w + (commands[i].tool == Tool::Size ? px(5) : 0);
            used = std::max(used, left + pad);
        }
        const int h = top + row + pad;
        int x = (crop.left + crop.right - used) / 2;
        int y = crop.bottom + gap;
        if (y + h > monitor.bottom - inset)
            y = crop.top - gap - h;
        if (y < monitor.top + inset)
            y = crop.bottom - gap - h;
        if (position) {
            x = position->x;
            y = position->y;
        }
        x = std::clamp(x, int(monitor.left) + inset,
                       std::max(int(monitor.left) + inset, int(monitor.right) - inset - used));
        y = std::clamp(y, int(monitor.top) + inset,
                       std::max(int(monitor.top) + inset, int(monitor.bottom) - inset - h));
        bounds = {x, y, x + used, y + h};
        grip = {x + pad, y + pad, x + pad + gripWidth, y + pad + row};
        for (auto &button : buttons)
            OffsetRect(&button, x, y);
    }

    void placePalette(POINT anchor, RECT display) {
        const int columns = 6, cell = px(30), pad = px(5), gap = px(8);
        const int w = columns * cell + 2 * pad, h = 2 * cell + 2 * pad;
        int x = std::clamp(int(anchor.x) - w / 2, int(display.left) + gap,
                           std::max(int(display.left) + gap, int(display.right) - w - gap));
        int y = anchor.y + gap;
        if (y + h >= display.bottom)
            y = std::max(int(display.top) + gap, int(anchor.y) - h - gap);
        palette = {x, y, x + w, y + h};
        for (size_t i = 0; i < std::size(colors); ++i) {
            int a = x + pad + int(i % columns) * cell, b = y + pad + int(i / columns) * cell;
            colors[i] = {a, b, a + cell, b + cell};
        }
    }
};

inline void paintToolbar(Graphics &g, const Toolbar &bar, const Theme &theme, Tool active,
                         int hover, int focus, COLORREF color, int size, bool undo, bool redo,
                         bool gripActive) {
    RECT shadow = bar.bounds;
    OffsetRect(&shadow, 0, bar.px(3));
    const float radius = theme.rounded ? float(bar.px(12)) : 0.f;
    panel(g, shadow, radius, Color(110, 0, 0, 0), Color(0, 0, 0, 0));
    panel(g, bar.bounds, radius, rgb(theme.surface), rgb(theme.ink, 48));
    if (gripActive)
        panel(g, bar.grip, theme.rounded ? float(bar.px(7)) : 0.f, rgb(theme.ink, 24),
              rgb(theme.ink, 30));
    SolidBrush dots(rgb(theme.ink, gripActive ? 255 : 165));
    const float gx = (bar.grip.left + bar.grip.right) / 2.f;
    const float gy = (bar.grip.top + bar.grip.bottom) / 2.f;
    for (int y : {-5, 0, 5})
        for (int x : {-4, 1})
            g.FillEllipse(&dots, gx + float(x) * bar.scale, gy + (float(y) - 1.4f) * bar.scale,
                          2.8f * bar.scale, 2.8f * bar.scale);
    for (size_t i = 0; i < std::size(commands); ++i) {
        if (!bar.visible(i))
            continue;
        auto tool = commands[i].tool;
        auto r = bar.buttons[i];
        bool selected = tool == active;
        bool disabled = (tool == Tool::Undo && !undo) || (tool == Tool::Redo && !redo);
        Color foreground = rgb(theme.ink, disabled ? 90 : 255);
        if (tool == Tool::Copy) {
            Color accent = rgb(theme.accent);
            foreground = contrast(RGB(accent.GetR(), accent.GetG(), accent.GetB()));
            panel(g, r, theme.rounded ? float(bar.px(7)) : 0.f, accent,
                  int(i) == focus || int(i) == hover ? rgb(theme.ink) : accent);
        } else if (selected || int(i) == hover || int(i) == focus) {
            panel(g, r, theme.rounded ? float(bar.px(7)) : 0.f,
                  selected ? rgb(theme.accent, 54) : rgb(theme.ink, 24),
                  selected || int(i) == focus ? rgb(theme.accent) : rgb(theme.ink, 30));
        }
        const float cx = (r.left + r.right) / 2.f, cy = (r.top + r.bottom) / 2.f;
        if (tool == Tool::Color) {
            SolidBrush swatch(ink(color));
            Pen ring(rgb(theme.ink, 165), 1);
            float d = float(bar.px(15));
            g.FillEllipse(&swatch, cx - d / 2, cy - d / 2, d, d);
            g.DrawEllipse(&ring, cx - d / 2, cy - d / 2, d, d);
        } else if (tool == Tool::Size) {
            auto label = std::to_wstring(size) + L" px";
            caption(g, label.c_str(), r, 13.f * bar.scale, foreground);
        } else if (tool == Tool::Copy) {
            glyph(g, tool, float(r.left + bar.px(7)), cy - float(bar.px(9)), bar.scale * .9f,
                  foreground);
            r.left += bar.px(24);
            caption(g, L"Copy", r, 13.f * bar.scale, foreground);
        } else {
            glyph(g, tool, cx - 10 * bar.scale, cy - 10 * bar.scale, bar.scale, foreground);
        }
    }
}
} // namespace snip
