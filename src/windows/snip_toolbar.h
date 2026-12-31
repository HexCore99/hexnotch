#pragma once

namespace snip {
struct Theme {
    UINT surface, ink, accent;
    bool rounded;
};

struct Command {
    Tool tool;
    const wchar_t *hint;
    wchar_t shortcut{};
    int units{32};
};

constexpr Command commands[] = {
    {Tool::Region, L"Adjust region · S · Alt+drag to move an annotation", L'S'},
    {Tool::Pen, L"Pencil · P", L'P'},
    {Tool::Line, L"Line · D", L'D'},
    {Tool::Arrow, L"Arrow · A", L'A'},
    {Tool::Rectangle, L"Rectangle · R", L'R'},
    {Tool::Ellipse, L"Ellipse · C", L'C'},
    {Tool::Marker, L"Highlighter · M", L'M'},
    {Tool::Text, L"Text · T · Ctrl+Enter to place", L'T'},
    {Tool::Step, L"Numbered step · N", L'N'},
    {Tool::Pixelate, L"Pixelate · B", L'B'},
    {Tool::Cover, L"Solid redaction · X", L'X'},
    {Tool::Invert, L"Invert colors · I", L'I'},
    {Tool::Color, L"Color palette · right-click"},
    {Tool::Size, L"Stroke size · scroll or use + and −", 0, 43},
    {Tool::Undo, L"Undo · Ctrl+Z"},
    {Tool::Redo, L"Redo · Ctrl+Y"},
    {Tool::Copy, L"Copy snip · Ctrl+C or Enter", 0, 66},
    {Tool::Save, L"Save PNG · Ctrl+S"},
    {Tool::Pin, L"Pin on desktop · Ctrl+P"},
    {Tool::Close, L"Cancel · Esc"},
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
        path({{8, 3}, {14, 3}, {13, 8}, {16, 12}, {6, 12}, {9, 8}, {8, 3}});
        line(10, 12, 8, 17);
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
    RECT bounds{};
    RECT buttons[std::size(commands)]{};
    RECT palette{};
    RECT colors[std::size(swatches) + 2]{};
    float scale{1.f};

    int px(int dip) const { return std::max(1, int(std::round(float(dip) * scale))); }

    void place(RECT crop, RECT monitor) {
        const int inset = px(9), pad = px(5), row = px(34), gap = px(10);
        const int space = std::max(px(74), width(monitor) - 2 * inset);
        int left = pad, top = pad, used = 0;
        for (size_t i = 0; i < std::size(commands); ++i) {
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
        int x = std::clamp(int((crop.left + crop.right - used) / 2), int(monitor.left) + inset,
                           std::max(int(monitor.left) + inset, int(monitor.right) - inset - used));
        int y = crop.bottom + gap;
        if (y + h > monitor.bottom - inset)
            y = crop.top - gap - h;
        if (y < monitor.top + inset)
            y = std::clamp(int(crop.bottom) - gap - h, int(monitor.top) + inset,
                           std::max(int(monitor.top) + inset, int(monitor.bottom) - inset - h));
        bounds = {x, y, x + used, y + h};
        for (auto &button : buttons)
            OffsetRect(&button, x, y);
    }

    void placePalette(POINT anchor, RECT monitor) {
        const int columns = 6, cell = px(30), pad = px(5), gap = px(8);
        const int w = columns * cell + 2 * pad, h = 2 * cell + 2 * pad;
        int x = std::clamp(int(anchor.x) - w / 2, int(monitor.left) + gap,
                           std::max(int(monitor.left) + gap, int(monitor.right) - w - gap));
        int y = anchor.y + gap;
        if (y + h >= monitor.bottom)
            y = std::max(int(monitor.top) + gap, int(anchor.y) - h - gap);
        palette = {x, y, x + w, y + h};
        for (size_t i = 0; i < std::size(colors); ++i) {
            int a = x + pad + int(i % columns) * cell, b = y + pad + int(i / columns) * cell;
            colors[i] = {a, b, a + cell, b + cell};
        }
    }
};

inline void paintToolbar(Graphics &g, const Toolbar &bar, const Theme &theme, Tool active,
                         int hover, int focus, COLORREF color, int size, bool undo, bool redo) {
    RECT shadow = bar.bounds;
    OffsetRect(&shadow, 0, bar.px(3));
    const float radius = theme.rounded ? float(bar.px(12)) : 0.f;
    panel(g, shadow, radius, Color(110, 0, 0, 0), Color(0, 0, 0, 0));
    panel(g, bar.bounds, radius, rgb(theme.surface), rgb(theme.ink, 48));
    Font font(L"Segoe UI", 12.f * bar.scale, FontStyleBold, UnitPixel);
    StringFormat centered;
    centered.SetAlignment(StringAlignmentCenter);
    centered.SetLineAlignment(StringAlignmentCenter);
    for (size_t i = 0; i < std::size(commands); ++i) {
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
            SolidBrush text(foreground);
            RectF area(float(r.left), float(r.top), float(width(r)), float(height(r)));
            g.DrawString(label.c_str(), -1, &font, area, &centered, &text);
        } else if (tool == Tool::Copy) {
            glyph(g, tool, float(r.left + bar.px(7)), cy - float(bar.px(9)), bar.scale * .9f,
                  foreground);
            SolidBrush text(foreground);
            RectF area(float(r.left + bar.px(24)), float(r.top), float(width(r) - bar.px(24)),
                       float(height(r)));
            g.DrawString(L"Copy", -1, &font, area, &centered, &text);
        } else {
            glyph(g, tool, cx - 10 * bar.scale, cy - 10 * bar.scale, bar.scale, foreground);
        }
    }
}
} // namespace snip
