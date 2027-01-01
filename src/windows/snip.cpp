#define NOMINMAX
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <windowsx.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <cmath>
#include <commdlg.h>
#include <cstddef>
#include <cstring>
#include <filesystem>
#include <gdiplus.h>
#include <shlobj.h>
#include <stdexcept>
#include <iterator>
#include <memory>
#include <optional>
#include <shellscalingapi.h>
#include <string>
#include <string_view>
#include <uxtheme.h>
#include <vector>

#include "snip_annotations.h"
#include "snip_toolbar.h"
#include "snip_settings.h"

namespace snip {
namespace {
constexpr wchar_t overlayClass[] = L"HexNotch.Snip.Overlay";
constexpr wchar_t pinClass[] = L"HexNotch.Snip.Pin";
std::atomic_bool selecting{};

enum class Drag { None, Region, Move, Resize, Draw, Object, Toolbar };
enum Edge { Left = 1, Top = 2, Right = 4, Bottom = 8 };

void activate(HWND window) {
    if (IsWindow(window) && !SetForegroundWindow(window))
        SwitchToThisWindow(window, TRUE);
}

void notify(const wchar_t *title, const std::wstring &detail) {
    host->notify(title, detail.c_str(), nullptr);
}

void notifySaved(const std::wstring &file, bool shelf = false) {
    const auto name = std::filesystem::path(file).filename().wstring();
    host->notify(shelf ? L"Added to File Shelf" : L"Screenshot saved", name.c_str(), file.c_str());
}

bool copyImage(HWND owner, Bitmap &image) {
    HBITMAP bitmap{};
    if (image.GetHBITMAP(rgb(0), &bitmap) != Ok)
        return false;
    bool copied = false;
    if (OpenClipboard(owner)) {
        copied = EmptyClipboard() && SetClipboardData(CF_BITMAP, bitmap);
        CloseClipboard();
    }
    if (!copied)
        DeleteObject(bitmap);
    return copied;
}

bool saveImage(HWND owner, Bitmap &image, const Preferences &prefs, std::wstring &saved,
               bool forceDialog = false) {
    SYSTEMTIME now{};
    GetLocalTime(&now);
    const SIZE dimensions{LONG(image.GetWidth()), LONG(image.GetHeight())};
    const auto folder = std::filesystem::path(prefs.folder);
    const bool direct = prefs.direct && !forceDialog;
    auto name = fileName(prefs.pattern, dimensions, now, 1);
    std::error_code ec;
    if (direct &&
        (name.empty() || !folder.is_absolute() || !std::filesystem::is_directory(folder, ec))) {
        error(owner, L"Check the folder and file name in HexSnip settings.");
        return false;
    }
    const auto &pattern = name.empty() ? defaultPattern : prefs.pattern;
    int n = 1;
    auto nextPath = [&]() { return folder / fileName(pattern, dimensions, now, n); };
    auto path = nextPath();
    // Suggest a free name in Save As, too. Direct saves also handle concurrent writers on move.
    while (n < 10000 && folder.is_absolute() &&
           GetFileAttributesW(path.c_str()) != INVALID_FILE_ATTRIBUTES) {
        ++n;
        path = nextPath();
    }
    if (!direct) {
        wchar_t chosen[32768]{};
        wcscpy_s(chosen, path.filename().c_str());
        OPENFILENAMEW dialog{sizeof(dialog)};
        dialog.hwndOwner = owner;
        dialog.lpstrInitialDir = folder.is_absolute() ? prefs.folder.c_str() : nullptr;
        dialog.lpstrFile = chosen;
        dialog.nMaxFile = DWORD(std::size(chosen));
        dialog.lpstrFilter = L"PNG image\0*.png\0";
        dialog.lpstrDefExt = L"png";
        dialog.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        if (!GetSaveFileNameW(&dialog)) {
            if (CommDlgExtendedError())
                error(owner, L"Could not open the save dialog.");
            return false;
        }
        path = chosen;
    }
    constexpr CLSID png = {
        0x557cf406, 0x1a04, 0x11d3, {0x9a, 0x73, 0x0, 0x0, 0xf8, 0x1e, 0xF3, 0x2e}};
    // Only a confirmed Save As may replace an existing file.
    wchar_t temp[MAX_PATH]{};
    if (GetTempFileNameW(path.parent_path().c_str(), L"HNS", 0, temp)) {
        if (image.Save(temp, &png, nullptr) == Ok) {
            for (;;) {
                if (MoveFileExW(temp, path.c_str(),
                                MOVEFILE_WRITE_THROUGH |
                                    (direct ? 0 : MOVEFILE_REPLACE_EXISTING))) {
                    saved = path.wstring();
                    return true;
                }
                const auto reason = GetLastError();
                if (!direct || (reason != ERROR_ALREADY_EXISTS && reason != ERROR_FILE_EXISTS) ||
                    ++n > 10000)
                    break;
                path = nextPath();
            }
        }
        DeleteFileW(temp);
    }
    error(owner, L"Could not save the PNG. Check the folder or use Save As.");
    return false;
}

struct PinnedImage {
    HWND window{};
    Image image;
    float zoom{1.f};
    Shortcuts bindings;

    ~PinnedImage() {
        if (window)
            DestroyWindow(window);
    }

    LRESULT message(UINT msg, WPARAM wp, LPARAM lp) {
        switch (msg) {
        case WM_ERASEBKGND:
            return 1;
        case WM_PAINT: {
            PAINTSTRUCT ps{};
            auto dc = BeginPaint(window, &ps);
            RECT client{};
            GetClientRect(window, &client);
            {
                Graphics g(dc);
                g.SetInterpolationMode(zoom == 1.f ? InterpolationModeNearestNeighbor
                                                   : InterpolationModeHighQualityBicubic);
                g.DrawImage(image.get(), asRect(client), 0, 0, image->GetWidth(),
                            image->GetHeight(), UnitPixel);
            }
            EndPaint(window, &ps);
            return 0;
        }
        case WM_LBUTTONDOWN: {
            POINT p{GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
            ClientToScreen(window, &p);
            SendMessageW(window, WM_NCLBUTTONDOWN, HTCAPTION, MAKELPARAM(p.x, p.y));
            return 0;
        }
        case WM_MOUSEWHEEL: {
            const float maximum =
                std::min(6.f, 16000.f / float(std::max(image->GetWidth(), image->GetHeight())));
            zoom = std::clamp(zoom * std::pow(1.15f, GET_WHEEL_DELTA_WPARAM(wp) / 120.f),
                              std::min(.08f, maximum), maximum);
            SetWindowPos(window, nullptr, 0, 0, std::max(1, int(image->GetWidth() * zoom)),
                         std::max(1, int(image->GetHeight() * zoom)),
                         SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
            InvalidateRect(window, nullptr, FALSE);
            return 0;
        }
        case WM_CONTEXTMENU: {
            auto menu = CreatePopupMenu();
            if (!menu)
                return 0;
            AppendMenuW(menu, MF_STRING, 1, L"&Copy image");
            AppendMenuW(menu, MF_STRING, 2, L"&Save PNG…");
            AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
            AppendMenuW(menu, MF_STRING, 3, L"C&lose pin");
            POINT p{};
            GetCursorPos(&p);
            const auto chosen =
                TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, window, nullptr);
            DestroyMenu(menu);
            if (chosen == 1) {
                if (copyImage(window, *image))
                    notify(L"Copied to clipboard", L"Pinned snip");
                else
                    error(window, L"Could not copy the pinned image.");
            } else if (chosen == 2) {
                std::wstring saved;
                if (saveImage(window, *image, Preferences::load(), saved))
                    notifySaved(saved);
            }
            if (chosen == 3)
                DestroyWindow(window);
            return 0;
        }
        case WM_SYSKEYDOWN:
        case WM_KEYDOWN:
            if (auto action = bindings.match(wp); action == size_t(Tool::Close) || action == Exit) {
                DestroyWindow(window);
                return 0;
            }
            break;
        }
        return DefWindowProcW(window, msg, wp, lp);
    }
};

LRESULT CALLBACK pinProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) noexcept {
    try {
        if (msg == WM_NCCREATE) {
            auto *pin =
                static_cast<PinnedImage *>(reinterpret_cast<CREATESTRUCTW *>(lp)->lpCreateParams);
            pin->window = hwnd;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(pin));
        }
        auto *pin = reinterpret_cast<PinnedImage *>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        if (pin && msg == WM_NCDESTROY) {
            pin->window = nullptr;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            PostThreadMessageW(GetCurrentThreadId(), WM_NULL, 0, 0);
        } else if (pin) {
            return pin->message(msg, wp, lp);
        }
        return DefWindowProcW(hwnd, msg, wp, lp);
    } catch (...) {
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
        return 0;
    }
}

using MarkPtr = std::shared_ptr<const Mark>;
struct Edit {
    size_t index;
    MarkPtr before, after;
};

struct Capture {
    HWND window{}, input{};
    HWND previousFocus{GetForegroundWindow()};
    HBRUSH textBackground{};
    HFONT textFont{};
    const Theme theme;
    Shortcuts bindings;
    std::vector<RECT> displays;
    RECT displayButton{}, settingsButton{};
    std::wstring helpText, displayTitle;
    Desktop desktop;
    Toolbar bar;
    RECT crop{}, startingCrop{}, monitor{}, sizeBadge{}, hintBadge{};
    POINT anchor{}, pointer{}, paletteAnchor{};
    std::optional<POINT> toolbarPosition, startingToolbarPosition;
    float scale{1.f};
    Drag drag{Drag::None};
    int edges{};
    bool paletteOpen{}, sampling{}, hideTools{}, tracking{}, gripHover{};
    int hover{-1}, keyboard{-1}, pressed{-1};
    Tool tool{Tool::Region};
    int size{4}, fontSize{20}, wheelRemainder{};
    COLORREF color{swatches[0]};
    COLORREF customColors[16]{};
    std::optional<Mark> draft;
    std::optional<size_t> selected;
    std::vector<MarkPtr> marks;
    std::vector<Edit> edits;
    size_t applied{};
    std::unique_ptr<PinnedImage> pin;

    explicit Capture(Theme theme) : theme(theme) {
        const auto prefs = Preferences::load();
        bar.hidden = prefs.hidden;
        bindings = prefs.shortcuts;
    }

    ~Capture() {
        if (window)
            DestroyWindow(window);
        clearTextResources();
        selecting.store(false);
    }

    void close(bool restoreFocus = true) {
        const bool restore = restoreFocus && GetForegroundWindow() == window;
        DestroyWindow(window);
        if (restore)
            activate(previousFocus);
    }

    POINT mouse() const {
        POINT p{};
        GetCursorPos(&p);
        ScreenToClient(window, &p);
        return p;
    }

    RECT monitorAt(POINT p, float *displayScale = nullptr) const {
        p.x += desktop.screen.left;
        p.y += desktop.screen.top;
        auto handle = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        MONITORINFO info{sizeof(info)};
        if (!GetMonitorInfoW(handle, &info))
            return desktop.local();
        RECT r = info.rcMonitor;
        OffsetRect(&r, -desktop.screen.left, -desktop.screen.top);
        UINT xDpi = 96, yDpi = 96;
        if (displayScale && SUCCEEDED(GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &xDpi, &yDpi)))
            *displayScale = xDpi / 96.f;
        return r;
    }

    bool showsBar() const {
        return hasArea(crop) && drag != Drag::Region && drag != Drag::Move &&
               drag != Drag::Resize && !hideTools;
    }

    int px(int dip) const { return std::max(1, int(std::round(float(dip) * scale))); }

    void invalidate(RECT r, int pad = 3) const {
        InflateRect(&r, pad, pad);
        InvalidateRect(window, &r, FALSE);
    }

    RECT sampleBadgeAt(POINT p) const {
        const RECT screen = monitorAt(p);
        const int w = px(204), h = px(28), gap = px(13);
        const LONG x = std::clamp(p.x + gap, screen.left, std::max(screen.left, screen.right - w));
        const LONG y = std::clamp(p.y + gap, screen.top, std::max(screen.top, screen.bottom - h));
        return {x, y, x + w, y + h};
    }

    void invalidateToolbar() const {
        RECT area = bar.bounds;
        area.left = bar.monitor.left;
        area.right = bar.monitor.right;
        invalidate(area, bar.px(34));
    }

    void listDisplays() {
        // EnumDisplayMonitors returns virtual-screen coordinates; all editing is local to the DIB.
        EnumDisplayMonitors(
            nullptr, nullptr,
            [](HMONITOR handle, HDC, LPRECT rect, LPARAM data) -> BOOL {
                try {
                    auto &session = *reinterpret_cast<Capture *>(data);
                    RECT area = *rect;
                    OffsetRect(&area, -session.desktop.screen.left, -session.desktop.screen.top);
                    RECT local = session.desktop.local(), clipped{};
                    if (IntersectRect(&clipped, &area, &local)) {
                        MONITORINFO info{sizeof(info)};
                        bool primary =
                            GetMonitorInfoW(handle, &info) && (info.dwFlags & MONITORINFOF_PRIMARY);
                        if (primary)
                            session.displays.insert(session.displays.begin(), clipped);
                        else
                            session.displays.push_back(clipped);
                    }
                    return TRUE;
                } catch (...) {
                    return FALSE;
                }
            },
            reinterpret_cast<LPARAM>(this));
        if (displays.empty())
            displays.push_back(desktop.local());
    }

    void selectScreen(RECT area) {
        paletteOpen = sampling = hideTools = false;
        hover = keyboard = -1;
        gripHover = false;
        relayout(area);
        InvalidateRect(window, nullptr, FALSE);
    }

    void pickDisplay(POINT p) {
        if (displays.size() == 1) {
            selectScreen(displays.front());
            return;
        }
        auto menu = CreatePopupMenu();
        if (!menu)
            return;
        for (size_t i = 0; i < displays.size(); ++i) {
            const RECT r = displays[i];
            std::wstring label = L"Display " + std::to_wstring(i + 1) + L"    " +
                                 std::to_wstring(width(r)) + L" × " + std::to_wstring(height(r));
            if (i == 0)
                label += L"  ·  Primary";
            if (i < 9)
                label += bindings.suffix(FirstScreen + i, L"\t");
            AppendMenuW(menu, MF_STRING | (EqualRect(&r, &crop) ? MF_CHECKED : 0), i + 1,
                        label.c_str());
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
        const auto all = L"All displays" + bindings.suffix(AllScreens, L"\t");
        AppendMenuW(menu, MF_STRING, displays.size() + 1, all.c_str());
        if (!hasArea(crop))
            p = {displayButton.left, hintBadge.bottom + px(6)};
        ClientToScreen(window, &p);
        const auto chosen =
            TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, window, nullptr);
        DestroyMenu(menu);
        if (chosen)
            selectScreen(size_t(chosen) <= displays.size() ? displays[chosen - 1]
                                                           : desktop.local());
    }

    void paintHint(Graphics &g) const {
        panel(g, hintBadge, theme.rounded ? 12.f * scale : 0.f, rgb(theme.surface),
              rgb(theme.ink, 55));
        const auto label = [&](RECT r, const wchar_t *title, Color foreground) {
            caption(g, title, r, 14.f * scale, foreground);
        };
        const LONG mid = (hintBadge.top + hintBadge.bottom) / 2;
        label({hintBadge.left, hintBadge.top, displayButton.left, hintBadge.bottom},
              helpText.c_str(), rgb(theme.ink));
        const bool hot = hover >= 0 && commands[hover].tool == Tool::Displays;
        panel(g, displayButton, theme.rounded ? 7.f * scale : 0.f, rgb(theme.accent, hot ? 72 : 38),
              rgb(theme.accent, hot ? 230 : 110));
        glyph(g, Tool::Displays, float(displayButton.left + px(9)), float(mid - px(9)), .9f * scale,
              rgb(theme.ink));
        RECT title = displayButton;
        title.left += px(24);
        label(title, displayTitle.c_str(), rgb(theme.ink));
        if (hover >= 0 && commands[hover].tool == Tool::Settings)
            panel(g, settingsButton, theme.rounded ? 7.f * scale : 0.f, rgb(theme.ink, 28),
                  rgb(theme.ink, 45));
        glyph(g, Tool::Settings, float(settingsButton.left + px(8)), float(mid - px(10)), scale,
              rgb(theme.ink));
    }

    void layout() {
        if (hasArea(crop)) {
            POINT where{(crop.left + crop.right) / 2, (crop.top + crop.bottom) / 2};
            monitor = monitorAt(where, &scale);
            bar.scale = scale;
            const RECT toolbarMonitor =
                toolbarPosition ? monitorAt(*toolbarPosition, &bar.scale) : monitor;
            bar.place(crop, toolbarMonitor, toolbarPosition);
            const int w = px(114), h = px(26), gap = px(7);
            int x = std::clamp(int(crop.left), int(monitor.left) + gap,
                               std::max(int(monitor.left) + gap, int(monitor.right) - w - gap));
            int y = crop.top - h - gap;
            const RECT above{x, y, x + w, y + h};
            RECT overlap{};
            if (y < monitor.top + gap ||
                (showsBar() && IntersectRect(&overlap, &above, &bar.bounds)))
                y = std::clamp(int(crop.top) + gap, int(monitor.top) + gap,
                               std::max(int(monitor.top) + gap, int(monitor.bottom) - h - gap));
            sizeBadge = {x, y, x + w, y + h};
        } else {
            monitor = monitorAt(pointer, &scale);
            // A customized chord can be much wider than the default F2 or Esc.
            helpText = L"Drag to capture";
            if (bindings.keys[size_t(Tool::Close)])
                helpText += bindings.suffix(size_t(Tool::Close)) + L" close";
            displayTitle = (displays.size() > 1 ? L"Displays" : L"Full screen") +
                           bindings.suffix(size_t(Tool::Displays)) + (displays.size() > 1 ? L"  ▾" : L"");
            const auto required = [&](const std::wstring &text, int padding) {
                return int(captionSize(text.c_str(), 14.f * scale).cx) + px(padding);
            };
            const int intro = std::max(px(214), required(helpText, 32));
            const int button = std::max(px(147), required(displayTitle, 40));
            const int w = intro + button + px(49), h = px(46), gap = px(44);
            const int x = int(monitor.left) + (width(monitor) - w) / 2;
            hintBadge = {x, monitor.top + gap, x + w, monitor.top + gap + h};
            const int y = hintBadge.top + px(5);
            displayButton = {x + intro, y, x + intro + button, y + px(36)};
            settingsButton = {x + w - px(42), y, x + w - px(6), y + px(36)};
        }
        if (paletteOpen)
            bar.placePalette(paletteAnchor, monitorAt(paletteAnchor));
    }

    bool overGrip(POINT p) const { return showsBar() && PtInRect(&bar.grip, p); }

    void moveToolbar(POINT p) {
        const RECT previous = bar.bounds;
        RECT display = monitorAt(p, &bar.scale);
        const POINT origin{p.x - anchor.x, p.y - anchor.y};
        bar.place(crop, display, origin);
        toolbarPosition = POINT{bar.bounds.left, bar.bounds.top};
        if (!EqualRect(&previous, &bar.bounds)) {
            invalidate(previous, bar.px(6));
            invalidate(bar.bounds, bar.px(6));
        }
    }

    void relayout(RECT next) {
        if (EqualRect(&crop, &next))
            return;
        const auto repaint = [&] {
            if (hasArea(crop)) {
                invalidate(crop, px(8));
                invalidate(sizeBadge);
                if (showsBar())
                    invalidate(bar.bounds, bar.px(6));
            } else {
                invalidate(hintBadge);
            }
        };
        repaint();
        crop = next;
        layout();
        repaint();
    }

    int buttonAt(POINT p) const {
        if (paletteOpen || drag != Drag::None)
            return -1;
        for (size_t i = 0; i < std::size(commands); ++i) {
            if (!hasArea(crop)) {
                if ((commands[i].tool == Tool::Displays && PtInRect(&displayButton, p)) ||
                    (commands[i].tool == Tool::Settings && PtInRect(&settingsButton, p)))
                    return int(i);
            } else if (showsBar() && bar.visible(i) && PtInRect(&bar.buttons[i], p))
                return int(i);
        }
        return -1;
    }

    POINT clampPoint(POINT p, RECT r) const {
        return {std::clamp(p.x, r.left, r.right), std::clamp(p.y, r.top, r.bottom)};
    }

    int edgeAt(POINT p) const {
        if (!hasArea(crop))
            return 0;
        const int pad = px(6);
        RECT expanded = crop;
        InflateRect(&expanded, pad, pad);
        if (!PtInRect(&expanded, p))
            return 0;
        int hit = 0;
        if (std::abs(p.x - crop.left) <= pad || std::abs(p.x - crop.right) <= pad)
            hit |= std::abs(p.x - crop.left) < std::abs(p.x - crop.right) ? Left : Right;
        if (std::abs(p.y - crop.top) <= pad || std::abs(p.y - crop.bottom) <= pad)
            hit |= std::abs(p.y - crop.top) < std::abs(p.y - crop.bottom) ? Top : Bottom;
        if (tool != Tool::Region && PtInRect(&crop, p)) {
            const bool middleX = std::abs(p.x - (crop.left + crop.right) / 2) <= pad;
            const bool middleY = std::abs(p.y - (crop.top + crop.bottom) / 2) <= pad;
            if (((hit == Left || hit == Right) && !middleY) ||
                ((hit == Top || hit == Bottom) && !middleX))
                return 0;
        }
        return hit;
    }

    RECT moveRegion(RECT source, LONG dx, LONG dy) const {
        const RECT area = desktop.local();
        OffsetRect(&source, std::clamp(dx, -source.left, area.right - source.right),
                   std::clamp(dy, -source.top, area.bottom - source.bottom));
        return source;
    }

    RECT resizeRegion(RECT source, int which, LONG dx, LONG dy) const {
        const RECT area = desktop.local();
        if (which & Left)
            source.left = std::clamp(source.left + dx, area.left, source.right - 1);
        if (which & Right)
            source.right = std::clamp(source.right + dx, source.left + 1, area.right);
        if (which & Top)
            source.top = std::clamp(source.top + dy, area.top, source.bottom - 1);
        if (which & Bottom)
            source.bottom = std::clamp(source.bottom + dy, source.top + 1, area.bottom);
        return source;
    }
    void paintBadge(Graphics &g, RECT rect, const std::wstring &label, float dpiScale) const {
        panel(g, rect, theme.rounded ? 8.f * dpiScale : 0.f, rgb(theme.surface),
              rgb(theme.ink, 55));
        caption(g, label.c_str(), rect, 13.f * dpiScale, rgb(theme.ink));
    }

    void paintAnnotations(Graphics &g, RECT visible, bool preview) const {
        // A solid redaction remains opaque when effects sampling the desktop are added later.
        for (bool covers : {false, true}) {
            for (size_t i = 0; i < marks.size(); ++i) {
                const auto &mark = *marks[i];
                if ((mark.tool == Tool::Cover) != covers || (drag == Drag::Object && selected == i))
                    continue;
                RECT intersection{}, bounds = mark.bounds();
                if (IntersectRect(&intersection, &visible, &bounds))
                    paintMark(g, mark, desktop);
            }
            if (preview && draft && (draft->tool == Tool::Cover) == covers &&
                (draft->tool != Tool::Text || !draft->text.empty()))
                paintMark(g, *draft, desktop);
        }
    }

    void paint(HDC dc, RECT dirty) {
        BitBlt(dc, dirty.left, dirty.top, width(dirty), height(dirty), desktop.dc, dirty.left,
               dirty.top, SRCCOPY);
        Graphics g(dc);
        g.SetClip(asRect(dirty));
        g.SetSmoothingMode(SmoothingModeAntiAlias);
        g.SetTextRenderingHint(TextRenderingHintAntiAliasGridFit);
        const bool area = hasArea(crop);
        Region outside(asRect(dirty));
        if (area)
            outside.Exclude(asRect(crop));
        SolidBrush shade(Color(122, 7, 8, 17));
        g.FillRegion(&shade, &outside);
        if (!area) {
            paintHint(g);
        } else {
            auto clipped = g.Save();
            g.SetClip(asRect(crop), CombineModeIntersect);
            paintAnnotations(g, dirty, true);
            if (selected && drag != Drag::Object) {
                Pen outline(rgb(theme.accent), 1.f);
                outline.SetDashStyle(DashStyleDash);
                g.DrawRectangle(&outline, asRect(marks[*selected]->bounds()));
            }
            g.Restore(clipped);
            const float border = float(px(1));
            Pen shadow(Color(206, 10, 11, 21), border + 2.f);
            Pen edge(rgb(theme.accent), border);
            g.DrawRectangle(&shadow, asRect(crop));
            g.DrawRectangle(&edge, asRect(crop));
            if (drag == Drag::None || drag == Drag::Resize || drag == Drag::Toolbar) {
                const int half = px(3);
                const LONG xs[] = {crop.left, (crop.left + crop.right) / 2, crop.right};
                const LONG ys[] = {crop.top, (crop.top + crop.bottom) / 2, crop.bottom};
                SolidBrush handles(rgb(theme.ink));
                for (int y = 0; y < 3; ++y) {
                    for (int x = 0; x < 3; ++x) {
                        if ((x == 1 && y == 1) || (x == 1 && width(crop) < 6 * half) ||
                            (y == 1 && height(crop) < 6 * half))
                            continue;
                        g.FillRectangle(&handles, int(xs[x]) - half, int(ys[y]) - half, 2 * half,
                                        2 * half);
                    }
                }
            }
            paintBadge(g, sizeBadge,
                       std::to_wstring(width(crop)) + L" × " + std::to_wstring(height(crop)),
                       scale);
        }
        if (showsBar()) {
            paintToolbar(g, bar, theme, tool, hover, keyboard, color, currentSize(), applied > 0,
                         applied < edits.size(), gripHover || drag == Drag::Toolbar);
            const int hint = hover >= 0 ? hover : keyboard;
            if ((hint >= 0 || gripHover) && !paletteOpen && !sampling && drag == Drag::None &&
                !input) {
                const auto label =
                    gripHover ? L"Drag toolbar · right-click to reset" : bindings.hint(hint);
                const auto measured = captionSize(label.c_str(), 13.f * bar.scale);
                const RECT display = bar.monitor;
                const int w = std::min(int(measured.cx) + bar.px(22), width(display) - bar.px(16));
                const int h = bar.px(26), gap = bar.px(6);
                auto r = gripHover ? bar.grip : bar.buttons[hint];
                int x = std::clamp(int((r.left + r.right - w) / 2), int(display.left) + gap,
                                   std::max(int(display.left) + gap, int(display.right) - w - gap));
                int y = bar.bounds.bottom + gap;
                if (y + h > display.bottom)
                    y = bar.bounds.top - h - gap;
                paintBadge(g, {x, y, x + w, y + h}, label, bar.scale);
            }
        }
        if (paletteOpen)
            paintPalette(g);
        if (sampling) {
            wchar_t label[48]{};
            COLORREF sample = desktop.sample(pointer);
            swprintf_s(label, L"#%02X%02X%02X  ·  Shift+click to copy", GetRValue(sample),
                       GetGValue(sample), GetBValue(sample));
            paintBadge(g, sampleBadgeAt(pointer), label, scale);
        }
    }

    void paintPalette(Graphics &g) const {
        panel(g, bar.palette, theme.rounded ? float(bar.px(9)) : 0.f, rgb(theme.surface),
              rgb(theme.ink, 65));
        for (size_t i = 0; i < std::size(bar.colors); ++i) {
            auto r = bar.colors[i];
            const float x = (r.left + r.right) / 2.f, y = (r.top + r.bottom) / 2.f;
            if (i < std::size(swatches)) {
                const float d = float(bar.px(17));
                SolidBrush swatch(ink(swatches[i]));
                Pen ring(rgb(theme.ink, color == swatches[i] ? 255 : 85),
                         color == swatches[i] ? 2.f : 1.f);
                g.FillEllipse(&swatch, x - d / 2, y - d / 2, d, d);
                g.DrawEllipse(&ring, x - d / 2, y - d / 2, d, d);
            } else {
                glyph(g, i == std::size(swatches) ? Tool::Sample : Tool::CustomColor,
                      x - bar.px(10), y - bar.px(10), bar.scale, rgb(theme.ink));
            }
            if (PtInRect(&r, pointer)) {
                InflateRect(&r, -2, -2);
                Pen ring(rgb(theme.accent), 1);
                g.DrawRectangle(&ring, asRect(r));
            }
        }
    }

    void apply(const Edit &edit, bool forward) {
        const auto &prior = forward ? edit.before : edit.after;
        const auto &next = forward ? edit.after : edit.before;
        if (prior && next)
            marks[edit.index] = next;
        else if (next)
            marks.insert(marks.begin() + edit.index, next);
        else
            marks.erase(marks.begin() + edit.index);
    }

    void record(Edit edit) {
        edits.erase(edits.begin() + applied, edits.end());
        apply(edit, true);
        edits.push_back(std::move(edit));
        applied = edits.size();
        // Bound the extra snapshots kept for undo and redo.
        if (applied > 64) {
            edits.erase(edits.begin());
            --applied;
        }
    }

    void commitDraft() {
        if (draft->tool == Tool::Pixelate && !refreshPixelation(*draft, desktop)) {
            error(window, L"Could not render the effect.");
            draft.reset();
            return;
        }
        auto mark = std::make_shared<Mark>(std::move(*draft));
        draft.reset();
        if (drag == Drag::Object && selected)
            record({*selected, marks[*selected], std::move(mark)});
        else
            record({marks.size(), {}, std::move(mark)});
    }

    void clearTextResources() {
        if (textBackground)
            DeleteObject(textBackground);
        if (textFont)
            DeleteObject(textFont);
        textBackground = nullptr;
        textFont = nullptr;
    }

    bool sizesText() const {
        return (draft && draft->tool == Tool::Text) ||
               (selected && marks[*selected]->tool == Tool::Text) || tool == Tool::Text;
    }

    int currentSize() const {
        if (draft && draft->tool == Tool::Text)
            return textSize(*draft);
        if (selected && marks[*selected]->tool == Tool::Text)
            return textSize(*marks[*selected]);
        return tool == Tool::Text ? fontSize : size;
    }

    void changeSize(int next) {
        if (sizesText()) {
            fontSize = std::clamp(next, 8, 96);
            if (draft && draft->tool == Tool::Text) {
                const int previous = draft->size;
                draft->size = fontSize;
                if (input && !updateTextStyle()) {
                    draft->size = fontSize = previous;
                }
            } else if (selected && marks[*selected]->tool == Tool::Text &&
                       marks[*selected]->size != fontSize) {
                auto nextMark = std::make_shared<Mark>(*marks[*selected]);
                nextMark->size = fontSize;
                record({*selected, marks[*selected], std::move(nextMark)});
            }
        } else {
            size = std::clamp(next, 1, 24);
        }
        InvalidateRect(window, nullptr, FALSE);
    }

    void finishText(bool keep) {
        if (!input)
            return;
        if (keep && draft) {
            int n = std::min(8192, GetWindowTextLengthW(input));
            std::wstring value(size_t(n) + 1, L'\0');
            value.resize(GetWindowTextW(input, value.data(), n + 1));
            if (!value.empty()) {
                draft->text = std::move(value);
                const auto index = marks.size();
                commitDraft();
                selected = index;
            }
        }
        draft.reset();
        HWND field = input;
        input = nullptr;
        DestroyWindow(field);
        clearTextResources();
        SetFocus(window);
        InvalidateRect(window, nullptr, FALSE);
    }

    RECT textField(POINT p, int pixels) const {
        RECT field{p.x, p.y, std::min(p.x + 560, crop.right),
                   std::min(p.y + pixels * 4, crop.bottom)};
        RECT overlap{};
        if (showsBar() && IntersectRect(&overlap, &field, &bar.bounds)) {
            if (p.y < bar.bounds.top)
                field.bottom = bar.bounds.top;
            else
                field.right = bar.bounds.left;
        }
        return field;
    }

    bool updateTextStyle() {
        const auto field = textField(draft->points.front(), textSize(*draft));
        // Give the native edit the exact frozen pixels beneath it, including annotations.
        // It can then repaint, scroll and handle its caret and selection over the screenshot.
        auto backdrop = renderImage(field);
        HBITMAP bitmap{};
        HBRUSH background{};
        if (backdrop && backdrop->GetHBITMAP(rgb(0), &bitmap) == Ok) {
            background = CreatePatternBrush(bitmap);
            DeleteObject(bitmap);
        }
        auto font = CreateFontW(-textSize(*draft), 0, 0, 0, FW_MEDIUM, FALSE, FALSE, FALSE,
                                DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
                                CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Segoe UI");
        if (!background || !font) {
            if (background)
                DeleteObject(background);
            if (font)
                DeleteObject(font);
            return false;
        }
        auto oldFont = textFont;
        auto oldBackground = textBackground;
        textBackground = background;
        textFont = font;
        if (input) {
            SendMessageW(input, WM_SETFONT, reinterpret_cast<WPARAM>(textFont), TRUE);
            SetWindowPos(input, nullptr, field.left, field.top, width(field), height(field),
                         SWP_NOZORDER | SWP_NOACTIVATE);
            InvalidateRect(input, nullptr, TRUE);
        }
        if (oldFont)
            DeleteObject(oldFont);
        if (oldBackground)
            DeleteObject(oldBackground);
        return true;
    }

    void beginText(POINT p) {
        const auto field = textField(p, textSize(*draft));
        if (!updateTextStyle()) {
            draft.reset();
            error(window, L"Could not render the text field.");
            return;
        }
        input = CreateWindowExW(
            0, L"EDIT", L"", WS_CHILD | ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL, p.x, p.y,
            width(field), height(field), window, nullptr, GetModuleHandleW(nullptr), nullptr);
        if (!input) {
            clearTextResources();
            draft.reset();
            error(window, L"Could not open the text field.");
            return;
        }
        SendMessageW(input, EM_SETLIMITTEXT, 8192, 0);
        if (textFont)
            SendMessageW(input, WM_SETFONT, reinterpret_cast<WPARAM>(textFont), FALSE);
        SendMessageW(input, EM_SETMARGINS, EC_LEFTMARGIN | EC_RIGHTMARGIN, 0);
        ShowWindow(input, SW_SHOW);
        SetFocus(input);
    }

    void startPalette(POINT p) {
        paletteOpen = !paletteOpen;
        paletteAnchor = p;
        layout();
        InvalidateRect(window, nullptr, FALSE);
    }

    void copyColor() {
        wchar_t value[8]{};
        swprintf_s(value, L"#%02X%02X%02X", GetRValue(color), GetGValue(color), GetBValue(color));
        HGLOBAL buffer = GlobalAlloc(GMEM_MOVEABLE, sizeof(value));
        if (!buffer)
            return;
        auto *data = GlobalLock(buffer);
        if (!data) {
            GlobalFree(buffer);
            return;
        }
        std::memcpy(data, value, sizeof(value));
        GlobalUnlock(buffer);
        bool copied = false;
        if (OpenClipboard(window)) {
            copied = EmptyClipboard() && SetClipboardData(CF_UNICODETEXT, buffer);
            CloseClipboard();
        }
        if (!copied) {
            GlobalFree(buffer);
        } else {
            notify(L"Color copied", value);
        }
    }

    void paletteClick(POINT p) {
        paletteOpen = false;
        for (size_t i = 0; i < std::size(bar.colors); ++i) {
            if (!PtInRect(&bar.colors[i], p))
                continue;
            if (i < std::size(swatches))
                color = swatches[i];
            else if (i == std::size(swatches))
                sampling = true;
            else {
                CHOOSECOLORW choice{sizeof(choice)};
                choice.hwndOwner = window;
                choice.rgbResult = color;
                choice.lpCustColors = customColors;
                choice.Flags = CC_RGBINIT | CC_FULLOPEN;
                if (ChooseColorW(&choice))
                    color = choice.rgbResult;
            }
            break;
        }
        InvalidateRect(window, nullptr, FALSE);
    }

    Image renderImage(RECT area) const {
        auto image = desktop.crop(area);
        if (!image)
            return {};
        Graphics g(image.get());
        g.TranslateTransform(float(-area.left), float(-area.top));
        g.SetSmoothingMode(SmoothingModeAntiAlias);
        g.SetTextRenderingHint(TextRenderingHintAntiAliasGridFit);
        paintAnnotations(g, area, false);
        if (g.GetLastStatus() != Ok)
            return {};
        return image;
    }

    void output(Tool action, bool forceDialog = false) {
        if (!hasArea(crop))
            return;
        auto image = renderImage(crop);
        if (!image) {
            error(window, L"Could not render this snip.");
            return;
        }
        std::wstring saved;
        if (action == Tool::Copy) {
            if (!copyImage(window, *image)) {
                error(window, L"Could not copy the snip. Try again.");
                return;
            }
        } else if (action == Tool::Save || action == Tool::Shelf) {
            auto prefs = Preferences::load();
            if (action == Tool::Shelf) {
                if (!host->shelfEnabled) {
                    error(window, L"Enable File Shelf in HexNotch Settings under Pages.");
                    return;
                }
                prefs.direct = true;
            }
            if (!saveImage(window, *image, prefs, saved, forceDialog))
                return;
            if (action == Tool::Shelf && !host->request(host->events, nullptr, saved.c_str())) {
                error(window, L"The PNG was saved but the Shelf is unavailable.");
                return;
            }
        } else {
            auto next = std::make_unique<PinnedImage>();
            next->image = std::move(image);
            next->bindings = bindings;
            if (!CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW, pinClass, L"HexNotch | Pinned snip", WS_POPUP,
                    desktop.screen.left + crop.left, desktop.screen.top + crop.top, width(crop),
                    height(crop), nullptr, nullptr, GetModuleHandleW(nullptr), next.get())) {
                error(window, L"Could not pin this snip.");
                return;
            }
            pin = std::move(next);
        }
        close(!pin);
        if (pin) {
            SetWindowPos(pin->window, HWND_TOPMOST, 0, 0, 0, 0,
                         SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
            activate(pin->window);
            notify(L"Snip pinned", L"Drag to move  ·  Scroll to zoom");
        } else if (action == Tool::Shelf || action == Tool::Save) {
            notifySaved(saved, action == Tool::Shelf);
        } else {
            notify(L"Copied to clipboard",
                   std::to_wstring(width(crop)) + L" × " + std::to_wstring(height(crop)) + L" px");
        }
    }

    void command(Tool action, POINT p) {
        if (action == Tool::Close) {
            close();
            return;
        }
        if (action == Tool::Size) {
            const int step = sizesText() ? 2 : 1;
            const int limit = sizesText() ? 96 : 24;
            changeSize(currentSize() >= limit ? (sizesText() ? 8 : 1) : currentSize() + step);
            return;
        }
        finishText(true);
        paletteOpen = false;
        if (action == Tool::Displays) {
            pickDisplay(p);
        } else if (action == Tool::Settings) {
            // Keep the frozen desktop and annotations alive while GPUI owns focus.
            ShowWindow(window, SW_HIDE);
            if (!host->request(host->events, window, nullptr))
                ShowWindow(window, SW_SHOW);
            return;
        } else if (action <= Tool::Invert) {
            tool = action;
            selected.reset();
        } else if (action == Tool::Color) {
            startPalette(p);
        } else if (action == Tool::Undo && applied > 0) {
            selected.reset();
            apply(edits[--applied], false);
        } else if (action == Tool::Redo && applied < edits.size()) {
            selected.reset();
            apply(edits[applied++], true);
        } else if (action == Tool::Copy || action == Tool::Save || action == Tool::Pin ||
                   action == Tool::Shelf) {
            output(action);
        }
        if (window)
            InvalidateRect(window, nullptr, FALSE);
    }

    void down(POINT p) {
        keyboard = -1;
        if (sampling) {
            color = desktop.sample(p);
            sampling = false;
            if (GetKeyState(VK_SHIFT) < 0)
                copyColor();
            InvalidateRect(window, nullptr, FALSE);
            return;
        }
        if (paletteOpen) {
            paletteClick(p);
            return;
        }
        // Size changes keep the native editor and its selection alive.
        pressed = buttonAt(p);
        if (pressed >= 0 && commands[pressed].tool == Tool::Size) {
            SetCapture(window);
            return;
        }
        finishText(true);
        SetFocus(window);
        pressed = buttonAt(p);
        if (pressed >= 0) {
            SetCapture(window);
            return;
        }
        if (overGrip(p)) {
            drag = Drag::Toolbar;
            startingToolbarPosition = toolbarPosition;
            anchor = {p.x - bar.bounds.left, p.y - bar.bounds.top};
            hover = -1;
            gripHover = true;
            SetCapture(window);
            invalidateToolbar();
            return;
        }
        if (showsBar() && PtInRect(&bar.bounds, p))
            return;
        anchor = clampPoint(p, desktop.local());
        startingCrop = crop;
        if (PtInRect(&crop, p) && GetKeyState(VK_MENU) < 0) {
            selected.reset();
            for (size_t i = marks.size(); i > 0; --i) {
                RECT r = marks[i - 1]->bounds();
                if (PtInRect(&r, p)) {
                    selected = i - 1;
                    draft = *marks[i - 1];
                    drag = Drag::Object;
                    break;
                }
            }
            if (!selected) {
                InvalidateRect(window, nullptr, FALSE);
                return;
            }
        } else if ((edges = edgeAt(p)) != 0) {
            selected.reset();
            drag = Drag::Resize;
        } else if (!PtInRect(&crop, p)) {
            selected.reset();
            drag = Drag::Region;
        } else if (tool == Tool::Region) {
            selected.reset();
            drag = Drag::Move;
        } else {
            selected.reset();
            draft.emplace();
            draft->tool = tool;
            draft->points.push_back(clampPoint(p, crop));
            draft->color = color;
            draft->size = tool == Tool::Text ? fontSize : size;
            if (tool == Tool::Text) {
                beginText(p);
                return;
            }
            if (tool == Tool::Step) {
                for (const auto &mark : marks)
                    if (mark->tool == Tool::Step)
                        draft->number = std::max(draft->number, mark->number + 1);
                commitDraft();
                InvalidateRect(window, nullptr, FALSE);
                return;
            }
            drag = Drag::Draw;
        }
        hover = -1;
        SetCapture(window);
        InvalidateRect(window, nullptr, FALSE);
    }

    void motion(POINT p) {
        if (!tracking) {
            TRACKMOUSEEVENT tracker{sizeof(tracker), TME_LEAVE, window, 0};
            tracking = TrackMouseEvent(&tracker) != FALSE;
        }
        POINT previous = pointer;
        pointer = p;
        if (sampling) {
            invalidate(sampleBadgeAt(previous));
            invalidate(sampleBadgeAt(p));
            return;
        }
        if (paletteOpen) {
            invalidate(bar.palette);
            return;
        }
        const LONG dx = p.x - anchor.x, dy = p.y - anchor.y;
        switch (drag) {
        case Drag::Toolbar:
            moveToolbar(p);
            return;
        case Drag::Region: {
            POINT end = clampPoint(p, desktop.local());
            if (GetKeyState(VK_SHIFT) < 0) {
                long extent = std::max(std::abs(end.x - anchor.x), std::abs(end.y - anchor.y));
                auto area = desktop.local();
                extent = std::min(extent, end.x < anchor.x ? anchor.x : area.right - anchor.x);
                extent = std::min(extent, end.y < anchor.y ? anchor.y : area.bottom - anchor.y);
                end = {anchor.x + (end.x < anchor.x ? -extent : extent),
                       anchor.y + (end.y < anchor.y ? -extent : extent)};
            }
            RECT next = between(anchor, end);
            relayout(hasArea(next) ? next : startingCrop);
            return;
        }
        case Drag::Move:
            relayout(moveRegion(startingCrop, dx, dy));
            return;
        case Drag::Resize:
            relayout(resizeRegion(startingCrop, edges, dx, dy));
            return;
        case Drag::Object: {
            invalidate(draft->bounds());
            const auto &original = *marks[*selected];
            for (size_t i = 0; i < draft->points.size(); ++i)
                draft->points[i] = {original.points[i].x + dx, original.points[i].y + dy};
            draft->rasterArea = original.rasterArea;
            OffsetRect(&draft->rasterArea, dx, dy);
            invalidate(draft->bounds());
            return;
        }
        case Drag::Draw: {
            POINT at = clampPoint(p, crop);
            auto last = draft->points.back();
            if (at.x == last.x && at.y == last.y)
                return;
            if (tool == Tool::Pen || tool == Tool::Marker) {
                draft->points.push_back(at);
                invalidate(between(last, at), size * 2 + 3);
            } else {
                invalidate(draft->bounds());
                if (draft->points.size() == 1)
                    draft->points.push_back(at);
                else
                    draft->points.back() = at;
                invalidate(draft->bounds());
            }
            return;
        }
        case Drag::None:
            break;
        }
        if (!hasArea(crop)) {
            RECT next = monitorAt(p);
            if (!EqualRect(&next, &monitor)) {
                invalidate(hintBadge);
                layout();
                invalidate(hintBadge);
            }
        }
        int next = buttonAt(p);
        const bool nextGrip = overGrip(p);
        if (next != hover || nextGrip != gripHover) {
            hover = next;
            gripHover = nextGrip;
            if (hasArea(crop))
                invalidateToolbar();
            else
                invalidate(hintBadge);
        }
    }

    void up(POINT p) {
        if (pressed >= 0) {
            const int clicked = pressed;
            pressed = -1;
            ReleaseCapture();
            if (clicked == buttonAt(p))
                command(commands[clicked].tool, p);
            return;
        }
        if (drag == Drag::None)
            return;
        motion(p);
        if (drag == Drag::Draw &&
            (tool == Tool::Pen || tool == Tool::Marker ||
             (draft->points.size() > 1 &&
              (!drawsBox(tool) || hasArea(between(draft->points.front(), draft->points.back()))))))
            commitDraft();
        else if (drag == Drag::Object && (p.x != anchor.x || p.y != anchor.y))
            commitDraft();
        draft.reset();
        drag = Drag::None;
        ReleaseCapture();
        layout();
        gripHover = overGrip(p);
        InvalidateRect(window, nullptr, FALSE);
    }

    void resetSelection() {
        marks.clear();
        edits.clear();
        applied = 0;
        selected.reset();
        paletteOpen = sampling = false;
        tool = Tool::Region;
        hideTools = false;
        toolbarPosition.reset();
        gripHover = false;
        hover = keyboard = -1;
        relayout({});
        InvalidateRect(window, nullptr, FALSE);
    }

    bool key(WPARAM vk) {
        const auto action = bindings.match(vk, input != nullptr);
        const bool cancel = action == size_t(Tool::Close);
        if (input) {
            if (cancel || action == CommitText || action == TextTab) {
                finishText(!cancel);
                return true;
            }
            return false;
        }
        if (action == KeyCount)
            return false;
        if (cancel) {
            if (paletteOpen || sampling) {
                paletteOpen = sampling = false;
                InvalidateRect(window, nullptr, FALSE);
            } else if (drag != Drag::None) {
                ReleaseCapture();
            } else if (selected) {
                selected.reset();
                InvalidateRect(window, nullptr, FALSE);
            } else {
                close();
            }
            return true;
        }
        if (drag != Drag::None || pressed >= 0)
            return true;
        if (action < std::size(commands)) {
            auto where = pointer;
            if (commands[action].tool == Tool::Color && showsBar() && bar.visible(action)) {
                const auto btn = bar.buttons[action];
                where = {(btn.left + btn.right) / 2, btn.bottom};
            }
            command(commands[action].tool, where);
        } else if (action == SaveAs) {
            output(Tool::Save, true);
        } else if (action == AllScreens) {
            selectScreen(desktop.local());
        } else if (action == Adjust) {
            command(Tool::Region, pointer);
        } else if (action == Exit) {
            close();
        } else if (action == Reset) {
            resetSelection();
        } else if (action == RedoAlternate) {
            command(Tool::Redo, pointer);
        } else if (action == Confirm) {
            if (keyboard >= 0 && showsBar()) {
                const auto r = bar.buttons[keyboard];
                command(commands[keyboard].tool, {(r.left + r.right) / 2, (r.top + r.bottom) / 2});
            } else {
                command(Tool::Copy, pointer);
            }
        } else if ((action == Next || action == Previous) && showsBar()) {
            keyboard = bar.nextFocus(keyboard, action == Previous);
            hover = -1;
        } else if (action >= FirstScreen && action < MoveLeft) {
            const auto index = action - FirstScreen;
            if (index < displays.size())
                selectScreen(displays[index]);
        } else if (action >= MoveLeft && hasArea(crop)) {
            const auto direction = (action - MoveLeft) % 4;
            const LONG dx = direction == 0 ? -1 : direction == 2 ? 1 : 0;
            const LONG dy = direction == 1 ? -1 : direction == 3 ? 1 : 0;
            if (action >= CenterLeft) {
                auto next = resizeRegion(crop, Right | Bottom, dx, dy);
                relayout(resizeRegion(next, Left | Top, -dx, -dy));
            } else {
                relayout(action >= GrowLeft ? resizeRegion(crop, Right | Bottom, dx, dy)
                                           : moveRegion(crop, dx, dy));
            }
        } else if (action == DeleteMark && selected) {
            record({*selected, marks[*selected], {}});
            selected.reset();
        } else if (action == ToggleBar && hasArea(crop)) {
            hideTools = !hideTools;
            paletteOpen = false;
            hover = keyboard = -1;
            layout();
        } else if (action == PickColor) {
            paletteOpen = false;
            sampling = !sampling;
        } else if (action == Thicker || action == Thinner) {
            changeSize(currentSize() + (action == Thicker ? 1 : -1) * (sizesText() ? 2 : 1));
        } else {
            return false;
        }
        if (window)
            InvalidateRect(window, nullptr, FALSE);
        return true;
    }

    LPCWSTR cursor(POINT p) const {
        if (sampling)
            return IDC_CROSS;
        if (drag == Drag::Toolbar || (!paletteOpen && overGrip(p)))
            return IDC_SIZEALL;
        if (paletteOpen || buttonAt(p) >= 0 || (showsBar() && PtInRect(&bar.bounds, p)))
            return IDC_HAND;
        int edge = drag == Drag::Resize ? edges : edgeAt(p);
        if (edge == (Left | Top) || edge == (Right | Bottom))
            return IDC_SIZENWSE;
        if (edge == (Left | Bottom) || edge == (Right | Top))
            return IDC_SIZENESW;
        if (edge & (Left | Right))
            return IDC_SIZEWE;
        if (edge & (Top | Bottom))
            return IDC_SIZENS;
        if (PtInRect(&crop, p)) {
            if (tool == Tool::Region || drag == Drag::Object || GetKeyState(VK_MENU) < 0)
                return IDC_SIZEALL;
            if (tool == Tool::Text)
                return IDC_IBEAM;
        }
        return IDC_CROSS;
    }
    LRESULT message(UINT msg, WPARAM wp, LPARAM lp) {
        switch (msg) {
        case WM_ERASEBKGND:
            return 1;
        case WM_PAINT: {
            PAINTSTRUCT ps{};
            auto dc = BeginPaint(window, &ps);
            HDC frame{};
            auto buffered =
                BeginBufferedPaint(dc, &ps.rcPaint, BPBF_COMPATIBLEBITMAP, nullptr, &frame);
            try {
                if (hasArea(ps.rcPaint))
                    paint(buffered ? frame : dc, ps.rcPaint);
            } catch (...) {
                if (buffered)
                    EndBufferedPaint(buffered, FALSE);
                EndPaint(window, &ps);
                throw;
            }
            if (buffered)
                EndBufferedPaint(buffered, TRUE);
            EndPaint(window, &ps);
            return 0;
        }
        case WM_SETCURSOR:
            if (reinterpret_cast<HWND>(wp) == window) {
                SetCursor(LoadCursorW(nullptr, cursor(mouse())));
                return TRUE;
            }
            break;
        case WM_CTLCOLOREDIT:
            if (input && reinterpret_cast<HWND>(lp) == input && textBackground) {
                auto dc = reinterpret_cast<HDC>(wp);
                SetTextColor(dc, color);
                SetBkMode(dc, TRANSPARENT);
                SetBrushOrgEx(dc, 0, 0, nullptr);
                return reinterpret_cast<LRESULT>(textBackground);
            }
            break;
        case WM_LBUTTONDOWN:
            down({GET_X_LPARAM(lp), GET_Y_LPARAM(lp)});
            return 0;
        case WM_MOUSEMOVE:
            motion({GET_X_LPARAM(lp), GET_Y_LPARAM(lp)});
            return 0;
        case WM_LBUTTONUP:
            up({GET_X_LPARAM(lp), GET_Y_LPARAM(lp)});
            return 0;
        case WM_MOUSELEAVE:
            tracking = false;
            if (hover >= 0 || gripHover) {
                hover = -1;
                gripHover = false;
                if (hasArea(crop))
                    invalidateToolbar();
                else
                    invalidate(hintBadge);
            }
            return 0;
        case WM_CAPTURECHANGED:
            pressed = -1;
            if (drag != Drag::None) {
                if (drag == Drag::Region || drag == Drag::Move || drag == Drag::Resize)
                    relayout(startingCrop);
                if (drag == Drag::Toolbar)
                    toolbarPosition = startingToolbarPosition;
                drag = Drag::None;
                draft.reset();
                layout();
                gripHover = overGrip(pointer);
                InvalidateRect(window, nullptr, FALSE);
            }
            return 0;
        case WM_RBUTTONUP:
            if (drag == Drag::None && !sampling) {
                finishText(true);
                POINT p{GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
                if (!paletteOpen && overGrip(p)) {
                    toolbarPosition.reset();
                    layout();
                    gripHover = overGrip(p);
                    InvalidateRect(window, nullptr, FALSE);
                } else {
                    startPalette(p);
                }
            }
            return 0;
        case WM_MOUSEWHEEL:
            if (drag == Drag::None) {
                wheelRemainder += GET_WHEEL_DELTA_WPARAM(wp);
                changeSize(currentSize() + (wheelRemainder / WHEEL_DELTA) * (sizesText() ? 2 : 1));
                wheelRemainder %= WHEEL_DELTA;
                if (showsBar())
                    invalidate(bar.bounds);
            }
            return 0;
        case WM_APP + 1: { // ResumeCapture dropped when HexNotch settings closed.
            if (IsWindowVisible(window))
                return 0;
            const auto prefs = Preferences::load();
            bar.hidden = prefs.hidden;
            bindings = prefs.shortcuts;
            hover = keyboard = -1;
            gripHover = false;
            layout();
            ShowWindow(window, SW_SHOW);
            activate(window);
            InvalidateRect(window, nullptr, FALSE);
            return 0;
        }
        case WM_DISPLAYCHANGE:
        case WM_CLOSE:
            close();
            return 0;
        }
        return DefWindowProcW(window, msg, wp, lp);
    }
};

LRESULT CALLBACK overlayProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) noexcept {
    try {
        if (msg == WM_NCCREATE) {
            auto *capture =
                static_cast<Capture *>(reinterpret_cast<CREATESTRUCTW *>(lp)->lpCreateParams);
            capture->window = hwnd;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(capture));
        }
        auto *capture = reinterpret_cast<Capture *>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        if (capture && msg == WM_NCDESTROY) {
            capture->window = nullptr;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            PostThreadMessageW(GetCurrentThreadId(), WM_NULL, 0, 0);
        } else if (capture) {
            return capture->message(msg, wp, lp);
        }
        return DefWindowProcW(hwnd, msg, wp, lp);
    } catch (...) {
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
        return 0;
    }
}

bool registerWindow(const wchar_t *name, WNDPROC proc, LPCWSTR cursor) {
    WNDCLASSW wc{};
    wc.hInstance = GetModuleHandleW(nullptr);
    wc.lpfnWndProc = proc;
    wc.lpszClassName = name;
    wc.hCursor = LoadCursorW(nullptr, cursor);
    return RegisterClassW(&wc) || GetLastError() == ERROR_CLASS_ALREADY_EXISTS;
}

void run(Theme theme) {
    std::optional<Capture> active(std::in_place, theme);
    if (!registerWindow(overlayClass, overlayProc, IDC_CROSS) ||
        !registerWindow(pinClass, pinProc, IDC_SIZEALL) || !active->desktop.capture()) {
        error(nullptr, L"Could not capture the desktop.");
        return;
    }
    active->listDisplays();
    RECT r = active->desktop.screen;
    if (!CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, overlayClass,
                         L"HexSnip | Screen capture", WS_POPUP | WS_CLIPCHILDREN, r.left, r.top,
                         width(r), height(r), nullptr, nullptr, GetModuleHandleW(nullptr),
                         &*active)) {
        error(nullptr, L"Could not open the screen capture overlay.");
        return;
    }
    active->pointer = active->mouse();
    if (host->fullscreen)
        active->selectScreen(active->desktop.local());
    else
        active->layout();
    ShowWindow(active->window, SW_SHOW);
    activate(active->window);
    std::unique_ptr<PinnedImage> pinned;
    MSG msg{};
    while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
        bool handled = active && active->window && (msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN) &&
                       GetAncestor(msg.hwnd, GA_ROOT) == active->window && active->key(msg.wParam);
        if (active && active->input && msg.hwnd == active->input && msg.message == WM_MOUSEWHEEL) {
            const auto button = active->buttonAt(active->mouse());
            if (button >= 0 && commands[button].tool == Tool::Size) {
                active->message(msg.message, msg.wParam, msg.lParam);
                handled = true;
            }
        }
        if (!handled) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if (active && !active->window) {
            pinned = std::move(active->pin);
            active.reset();
        }
        if (!active && (!pinned || !pinned->window))
            break;
    }
}
} // namespace
} // namespace snip

// Fixed UTF-16 buffers are borrowed only for the synchronous GPUI call.
// No C++ allocations or Win32 handles cross this boundary.
struct SnipFields {
    wchar_t folder[32768], pattern[161];
    unsigned hidden, direct;
    unsigned keys[snip::KeyCapacity];
};

extern "C" int hexnotch_snip_preferences(SnipFields *fields, int write) noexcept {
    using namespace snip;
    try {
        if (!write) {
            const auto prefs = Preferences::load();
            wcscpy_s(fields->folder, prefs.folder.c_str());
            wcsncpy_s(fields->pattern, prefs.pattern.c_str(), _TRUNCATE);
            fields->hidden = prefs.hidden;
            fields->direct = unsigned(prefs.direct);
            std::copy_n(prefs.shortcuts.keys.begin(), KeyCount, fields->keys);
            return 0;
        }
        Preferences next{fields->folder, fields->pattern, fields->hidden & optionalMask,
                         fields->direct != 0};
        std::copy_n(fields->keys, KeyCount, next.shortcuts.keys.begin());
        return int(applyPreferences(next, {1920, 1080}));
    } catch (...) {
        return int(PreferenceResult::Storage);
    }
}

// Rust checks the count before exchanging fields. Return labels from the
// same source that drives the native keyboard and tooltip paths.
extern "C" size_t hexnotch_snip_key_count() noexcept { return snip::KeyCount; }

struct SnipKey {
    wchar_t name[64], group[32], label[64];
    unsigned defaultKey, context;
};

extern "C" void hexnotch_snip_key(size_t index, unsigned code, SnipKey *info) noexcept {
    if (index >= snip::KeyCount)
        return;
    const auto &key = snip::keySpecs[index];
    info->defaultKey = key.defaultKey;
    // Text entry uses its own keyboard context. Cancel also exits the editor.
    info->context = index == size_t(snip::Tool::Close) ? 3 :
                    (index == snip::CommitText || index == snip::TextTab) ? 2 : 1;
    wcsncpy_s(info->name, key.name, _TRUNCATE);
    wcsncpy_s(info->group, key.group, _TRUNCATE);
    try {
        auto label = snip::shortcutName(code);
        wcsncpy_s(info->label, label.c_str(), _TRUNCATE);
    } catch (...) {
        info->label[0] = 0;
    }
}

extern "C" void hexnotch_snip_preview(const wchar_t *pattern, wchar_t *result,
                                      size_t count) noexcept {
    try {
        SYSTEMTIME now{};
        GetLocalTime(&now);
        auto name = snip::fileName(pattern, {1920, 1080}, now, 1);
        wcsncpy_s(result, count, name.c_str(), _TRUNCATE);
    } catch (...) {
        result[0] = 0;
    }
}

// Render the same glyphs as the capture toolbar. The caller owns the BGRA pixels.
struct SnipTool {
    wchar_t name[64];
    unsigned pixels[40 * 40];
};

extern "C" size_t hexnotch_snip_tools(SnipTool *tools, size_t capacity) noexcept {
    using namespace snip;
    GdiplusStartupInput input;
    ULONG_PTR token{};
    if (GdiplusStartup(&token, &input, nullptr) != Ok)
        return 0;
    size_t count = 0;
    try {
        for (; count < std::min(capacity, optionalCount); ++count) {
            auto &item = tools[count];
            wcsncpy_s(item.name, commands[count].hint, _TRUNCATE);
            Bitmap mask(40, 40, 160, PixelFormat32bppPARGB, reinterpret_cast<BYTE *>(item.pixels));
            Graphics g(&mask);
            g.SetSmoothingMode(SmoothingModeAntiAlias);
            glyph(g, commands[count].tool, 0, 0, 2.f, Color(255, 238, 244, 255));
        }
    } catch (...) {
        count = 0;
    }
    GdiplusShutdown(token);
    return count;
}

extern "C" void hexnotch_snip(unsigned surface, unsigned ink, unsigned accent, int rounded,
                              const snip::Host *services) {
    if (!services || snip::selecting.exchange(true))
        return;
    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    const auto com = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    Gdiplus::GdiplusStartupInput input;
    ULONG_PTR token{};
    if (Gdiplus::GdiplusStartup(&token, &input, nullptr) == Gdiplus::Ok) {
        const bool buffered = SUCCEEDED(BufferedPaintInit());
        try {
            snip::host = services;
            snip::run({surface, ink, accent, rounded != 0});
        } catch (...) {
            snip::error(nullptr, L"Could not complete the screen capture.");
        }
        snip::host = nullptr;
        if (buffered)
            BufferedPaintUnInit();
        Gdiplus::GdiplusShutdown(token);
    } else {
        snip::selecting.store(false);
        snip::error(nullptr, L"Could not start the screen capture.");
    }
    if (SUCCEEDED(com))
        CoUninitialize();
}
