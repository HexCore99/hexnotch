#pragma once

struct PinView {
    float zoom{1.f}, centerX{.5f}, centerY{.5f};
};

extern "C" bool hexnotch_pin_zoom(PinView *, RECT, SIZE, POINT, float);
extern "C" RECT hexnotch_pin_image_rect(const PinView *, RECT, SIZE);
extern "C" void hexnotch_pin_paint(HWND, const void *, bool (*)(const void *, HDC));

// Included in the capture worker's private namespace after the export helpers.
struct PinnedImage {
    enum Action { ZoomOut, ZoomIn, Copy, Save, TogglePin, Close, Count };
    HWND window{};
    Image image;
    PinView view;
    UINT accent{}, surface{0x29292e}, foreground{0xffffff};
    bool hovered{}, focused{}, topmost{true}, trackingNonClient{};
    int hover{-1}, pressed{-1}, keyboard{-1};
    Shortcuts bindings;

    ~PinnedImage() {
        if (window)
            DestroyWindow(window);
    }

    int px(int value) const {
        const UINT dpi = GetDpiForWindow(window);
        return std::max(1, int(std::round(value * (dpi ? dpi : 96) / 96.f)));
    }

    RECT client() const {
        RECT area{};
        GetClientRect(window, &area);
        return area;
    }

    std::array<RECT, Count> controls(RECT area) const {
        const int inset = std::min(px(8), std::min(width(area), height(area)) / 8);
        const int gap = std::min(px(4), inset / 2);
        const int available = std::max(1, width(area) - 2 * (inset + gap));
        const int columns = std::clamp(available / px(28), 1, int(Count));
        const int rows = (Count + columns - 1) / columns;
        const int cell = std::max(1, std::min({px(28), available / columns,
                         (height(area) - 2 * (inset + gap)) / rows}));
        const int left = area.right - inset - gap - columns * cell;
        std::array<RECT, Count> boxes{};
        for (int i = 0; i < Count; ++i) {
            const int x = left + (i % columns) * cell;
            const int y = area.top + inset + gap + (i / columns) * cell;
            boxes[i] = {x, y, x + cell, y + cell};
        }
        return boxes;
    }

    int controlAt(POINT point) const {
        if (hovered) {
            const auto boxes = controls(client());
            for (int i = 0; i < Count; ++i)
                if (PtInRect(&boxes[i], point))
                    return i;
        }
        return -1;
    }

    const wchar_t *label(int action) const {
        switch (action) {
        case ZoomOut: return L"Zoom out";
        case ZoomIn: return L"Zoom in";
        case Copy: return L"Copy image";
        case Save: return L"Save PNG";
        case TogglePin: return topmost ? L"Unpin from top" : L"Pin on top";
        default: return L"Close";
        }
    }

    void paint(HDC dc, RECT area) const {
        Graphics g(dc);
        const auto source = imageSize();
        const auto destination = hexnotch_pin_image_rect(&view, area, source);
        if (destination.left > area.left || destination.top > area.top ||
            destination.right < area.right || destination.bottom < area.bottom) {
            SolidBrush background(rgb(surface));
            g.FillRectangle(&background, asRect(area));
        }
        g.SetInterpolationMode(width(destination) == source.cx && height(destination) == source.cy
                                   ? InterpolationModeNearestNeighbor
                                   : InterpolationModeHighQualityBicubic);
        g.DrawImage(image.get(), asRect(destination), 0, 0, source.cx, source.cy, UnitPixel);
        if (hovered) {
            const auto boxes = controls(area);
            RECT bar = boxes[0];
            for (auto box : boxes)
                UnionRect(&bar, &bar, &box);
            const int gap = std::min(px(4), std::min(width(area), height(area)) / 16);
            InflateRect(&bar, gap, gap);
            g.SetSmoothingMode(SmoothingModeAntiAlias);
            panel(g, bar, float(px(9)), rgb(surface, 244), rgb(foreground, 65));
            for (int i = 0; i < Count; ++i) {
                auto box = boxes[i];
                const bool hot = hover == i || keyboard == i;
                if (hot || pressed == i)
                    panel(g, box, float(px(6)), rgb(i == Close ? 0xef4761 : accent, pressed == i ? 160 : 85),
                          rgb(foreground, 25));
                const float scale = std::min(float(width(box)), float(height(box))) / 28.f;
                const float x = (box.left + box.right) / 2.f - 10 * scale;
                const float y = (box.top + box.bottom) / 2.f - 10 * scale;
                const auto color = rgb(foreground);
                if (i == ZoomOut || i == ZoomIn) {
                    const auto state = g.Save();
                    g.TranslateTransform(x, y);
                    g.ScaleTransform(scale, scale);
                    Pen pen(color, 1.55f);
                    pen.SetStartCap(LineCapRound);
                    pen.SetEndCap(LineCapRound);
                    g.DrawEllipse(&pen, 3.f, 3.f, 11.f, 11.f);
                    g.DrawLine(&pen, 12.5f, 12.5f, 17.f, 17.f);
                    g.DrawLine(&pen, 5.5f, 8.5f, 11.5f, 8.5f);
                    if (i == ZoomIn)
                        g.DrawLine(&pen, 8.5f, 5.5f, 8.5f, 11.5f);
                    g.Restore(state);
                } else {
                    const Tool tool = i == Copy ? Tool::Copy : i == Save ? Tool::Save :
                                      i == TogglePin ? Tool::Pin : Tool::Close;
                    glyph(g, tool, x, y, scale, color);
                    if (i == TogglePin && topmost) {
                        Pen slash(color, 1.55f * scale);
                        g.DrawLine(&slash, x + 3 * scale, y + 3 * scale, x + 17 * scale, y + 17 * scale);
                    }
                }
            }
            if (hover >= 0 && host && width(area) >= px(180) && height(area) >= height(bar) + px(42)) {
                const auto text = label(hover);
                RECT tip{std::max(area.left + px(4), bar.right - px(112)), bar.bottom + px(5),
                         bar.right, bar.bottom + px(29)};
                panel(g, tip, float(px(6)), rgb(surface, 250), rgb(foreground, 40));
                caption(g, text, tip, 12.f * px(100) / 100.f, rgb(foreground));
            }
        }
        if (hovered || focused) {
            g.SetSmoothingMode(SmoothingModeNone);
            const int stroke = std::min({px(2), width(area), height(area)});
            SolidBrush border(rgb(accent));
            g.FillRectangle(&border, area.left, area.top, width(area), stroke);
            g.FillRectangle(&border, area.left, area.bottom - stroke, width(area), stroke);
            g.FillRectangle(&border, area.left, area.top, stroke, height(area));
            g.FillRectangle(&border, area.right - stroke, area.top, stroke, height(area));
        }
    }

    SIZE imageSize() const {
        return {LONG(image->GetWidth()), LONG(image->GetHeight())};
    }

    void zoomBy(RECT area, POINT focus, float steps) {
        if (hexnotch_pin_zoom(&view, area, imageSize(), focus, steps))
            InvalidateRect(window, nullptr, FALSE);
    }

    void action(int command, bool saveAs = false) {
        if (command == ZoomOut || command == ZoomIn) {
            const auto area = client();
            zoomBy(area, {(area.left + area.right) / 2, (area.top + area.bottom) / 2},
                   command == ZoomOut ? -1.f : 1.f);
        } else if (command == Copy) {
            if (copyImage(window, *image))
                notify(L"Copied to clipboard", L"Pinned snip");
            else
                error(window, L"Could not copy the pinned image.");
        } else if (command == Save) {
            std::wstring saved;
            if (saveImage(window, *image, Preferences::load(), saved, saveAs))
                notifySaved(saved);
        } else if (command == TogglePin) {
            const bool next = !topmost;
            if (SetWindowPos(window, next ? HWND_TOPMOST : HWND_NOTOPMOST, 0, 0, 0, 0,
                             SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE))
                topmost = next;
            InvalidateRect(window, nullptr, FALSE);
        } else if (command == Close) {
            DestroyWindow(window);
        }
    }

    LRESULT hitTest(POINT point) const {
        RECT area{};
        GetWindowRect(window, &area);
        const int edge = std::min({px(6), width(area) / 3, height(area) / 3});
        const bool left = point.x < area.left + edge, right = point.x >= area.right - edge;
        const bool top = point.y < area.top + edge, bottom = point.y >= area.bottom - edge;
        if (top && left) return HTTOPLEFT;
        if (top && right) return HTTOPRIGHT;
        if (bottom && left) return HTBOTTOMLEFT;
        if (bottom && right) return HTBOTTOMRIGHT;
        if (left) return HTLEFT;
        if (right) return HTRIGHT;
        if (top) return HTTOP;
        if (bottom) return HTBOTTOM;
        return HTCLIENT;
    }

    void constrain(RECT &rect, WPARAM edge) const {
        const double ratio = double(image->GetWidth()) / image->GetHeight();
        const bool vertical = edge == WMSZ_TOP || edge == WMSZ_BOTTOM;
        const int w = vertical ? int(std::round(height(rect) * ratio)) : width(rect);
        const double maximum = std::min(6., 16000. / std::max(image->GetWidth(), image->GetHeight()));
        const double minimum = std::min(maximum, std::max(double(px(96)) / image->GetWidth(),
                                                        double(px(64)) / image->GetHeight()));
        const double scale = std::clamp(double(w) / image->GetWidth(), minimum, maximum);
        const int nextW = std::max(1, int(std::round(image->GetWidth() * scale)));
        const int nextH = std::max(1, int(std::round(image->GetHeight() * scale)));
        if (edge == WMSZ_LEFT || edge == WMSZ_TOPLEFT || edge == WMSZ_BOTTOMLEFT)
            rect.left = rect.right - nextW;
        else
            rect.right = rect.left + nextW;
        if (edge == WMSZ_TOP || edge == WMSZ_TOPLEFT || edge == WMSZ_TOPRIGHT)
            rect.top = rect.bottom - nextH;
        else
            rect.bottom = rect.top + nextH;
    }

    LRESULT message(UINT msg, WPARAM wp, LPARAM lp) {
        switch (msg) {
        case WM_NCCALCSIZE: return 0; // Keep the resize frame outside the screenshot pixels.
        case WM_NCPAINT: return 0;
        case WM_NCACTIVATE: return TRUE;
        case WM_ERASEBKGND: return 1;
        case WM_NCHITTEST: return hitTest({GET_X_LPARAM(lp), GET_Y_LPARAM(lp)});
        case WM_SIZING:
            constrain(*reinterpret_cast<RECT *>(lp), wp);
            return TRUE;
        case WM_GETMINMAXINFO: {
            auto &info = *reinterpret_cast<MINMAXINFO *>(lp);
            info.ptMinTrackSize = {px(96), px(64)};
            info.ptMaxTrackSize = {16000, 16000};
            return 0;
        }
        case WM_SIZE:
            hover = keyboard = -1;
            InvalidateRect(window, nullptr, FALSE);
            return 0;
        case WM_PAINT:
            hexnotch_pin_paint(window, this, [](const void *context, HDC dc) noexcept {
                try {
                    const auto &pin = *static_cast<const PinnedImage *>(context);
                    pin.paint(dc, pin.client());
                    return true;
                } catch (...) {
                    return false;
                }
            });
            return 0;
        case WM_NCMOUSEMOVE:
        case WM_MOUSEMOVE: {
            const bool nonClient = msg == WM_NCMOUSEMOVE;
            POINT at{GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
            if (nonClient)
                ScreenToClient(window, &at);
            const int prior = hover;
            const bool entering = !hovered;
            if (entering || trackingNonClient != nonClient) {
                TRACKMOUSEEVENT tracking{sizeof(tracking), TME_LEAVE | (nonClient ? TME_NONCLIENT : 0u), window, 0};
                if (TrackMouseEvent(&tracking)) {
                    hovered = true;
                    trackingNonClient = nonClient;
                }
            }
            hover = controlAt(at);
            keyboard = -1;
            if (entering || prior != hover)
                InvalidateRect(window, nullptr, FALSE);
            return 0;
        }
        case WM_NCMOUSELEAVE:
        case WM_MOUSELEAVE:
            hovered = false;
            hover = keyboard = -1;
            InvalidateRect(window, nullptr, FALSE);
            return 0;
        case WM_SETFOCUS:
        case WM_KILLFOCUS:
            focused = msg == WM_SETFOCUS;
            InvalidateRect(window, nullptr, FALSE);
            break;
        case WM_SETCURSOR:
            if (LOWORD(lp) == HTCLIENT) {
                POINT at{};
                GetCursorPos(&at);
                ScreenToClient(window, &at);
                SetCursor(LoadCursorW(nullptr, controlAt(at) >= 0 ? IDC_HAND : IDC_SIZEALL));
                return TRUE;
            }
            break;
        case WM_LBUTTONDOWN: {
            POINT at{GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
            pressed = controlAt(at);
            if (pressed >= 0) {
                SetCapture(window);
                InvalidateRect(window, nullptr, FALSE);
            } else {
                ClientToScreen(window, &at);
                SendMessageW(window, WM_NCLBUTTONDOWN, HTCAPTION, MAKELPARAM(at.x, at.y));
            }
            return 0;
        }
        case WM_LBUTTONUP:
            if (pressed >= 0) {
                const int clicked = pressed;
                pressed = -1;
                ReleaseCapture();
                if (clicked == controlAt({GET_X_LPARAM(lp), GET_Y_LPARAM(lp)}))
                    action(clicked);
                if (window)
                    InvalidateRect(window, nullptr, FALSE);
            }
            return 0;
        case WM_CAPTURECHANGED:
            pressed = -1;
            InvalidateRect(window, nullptr, FALSE);
            return 0;
        case WM_MOUSEWHEEL: {
            POINT focus{GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
            ScreenToClient(window, &focus);
            zoomBy(client(), focus, GET_WHEEL_DELTA_WPARAM(wp) / float(WHEEL_DELTA));
            return 0;
        }
        case WM_CONTEXTMENU: {
            auto menu = CreatePopupMenu();
            if (!menu)
                return 0;
            for (int i = 0; i < Count; ++i)
                AppendMenuW(menu, MF_STRING, i + 1, label(i));
            POINT at{};
            GetCursorPos(&at);
            const auto chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, 0, window, nullptr);
            DestroyMenu(menu);
            if (chosen >= 1 && chosen <= Count)
                action(int(chosen) - 1);
            return 0;
        }
        case WM_SYSKEYDOWN:
        case WM_KEYDOWN: {
            const auto key = bindings.match(wp);
            if (key == size_t(Tool::Close) || key == Exit) action(Close);
            else if (key == size_t(Tool::Copy)) action(Copy);
            else if (key == size_t(Tool::Save) || key == SaveAs) action(Save, key == SaveAs);
            else if (key == size_t(Tool::Pin)) action(TogglePin);
            else if (wp == VK_ADD || wp == VK_OEM_PLUS) action(ZoomIn);
            else if (wp == VK_SUBTRACT || wp == VK_OEM_MINUS) action(ZoomOut);
            else if (hovered && (key == Next || key == Previous)) {
                keyboard = keyboard < 0 ? (key == Previous ? Count - 1 : 0) :
                           (keyboard + Count + (key == Previous ? -1 : 1)) % Count;
                InvalidateRect(window, nullptr, FALSE);
            } else if (hovered && key == Confirm && keyboard >= 0) action(keyboard);
            else break;
            return 0;
        }
        case WM_DPICHANGED:
            InvalidateRect(window, nullptr, FALSE);
            return 0;
        }
        return DefWindowProcW(window, msg, wp, lp);
    }
};
