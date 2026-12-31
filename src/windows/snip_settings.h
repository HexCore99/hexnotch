#pragma once

namespace snip {
inline void error(HWND owner, const wchar_t *message) {
    MessageBoxW(owner, message, L"HexNotch Snip", MB_OK | MB_ICONERROR | MB_TOPMOST);
}

// Settings are scoped to the capture worker. A newly opened pin can outlive its capture.
constexpr wchar_t defaultPattern[] = L"Snip_{date}_{time}";
constexpr size_t optionalCount =
    size_t(Tool::Displays); // Region through Pin. Display, settings and close stay reachable.
static_assert(optionalCount <= 20, "Update the settings grid before adding more checkboxes.");
static_assert(commands[optionalCount].tool == Tool::Displays);
constexpr unsigned optionalMask = (1u << optionalCount) - 1;

inline std::wstring downloads() {
    PWSTR path{};
    if (FAILED(SHGetKnownFolderPath(FOLDERID_Downloads, 0, nullptr, &path)))
        return {};
    std::wstring folder(path);
    CoTaskMemFree(path);
    return folder;
}

inline std::wstring settingsFile() {
    wchar_t root[32768]{};
    auto length = GetEnvironmentVariableW(L"LOCALAPPDATA", root, DWORD(std::size(root)));
    if (!length || length >= std::size(root))
        return {};
    return std::wstring(root) + L"\\wi-notch\\snip.ini";
}

struct Preferences {
    std::wstring folder{downloads()}, pattern{defaultPattern};
    unsigned hidden{};
    bool direct{};

    static Preferences load() {
        Preferences prefs;
        const auto file = settingsFile();
        if (file.empty() || GetFileAttributesW(file.c_str()) == INVALID_FILE_ATTRIBUTES)
            return prefs;
        auto read = [&](const wchar_t *key, std::wstring &value) {
            wchar_t buffer[32768]{};
            if (GetPrivateProfileStringW(L"Snip", key, L"", buffer, DWORD(std::size(buffer)),
                                         file.c_str()))
                value = buffer;
        };
        read(L"Folder", prefs.folder);
        read(L"Pattern", prefs.pattern);
        prefs.hidden = GetPrivateProfileIntW(L"Snip", L"Hidden", 0, file.c_str()) & optionalMask;
        prefs.direct = GetPrivateProfileIntW(L"Snip", L"Direct", 0, file.c_str()) != 0;
        return prefs;
    }

    bool persist() const {
        const auto file = settingsFile();
        if (file.empty())
            return false;
        auto directory = file.substr(0, file.find_last_of(L'\\'));
        if (!CreateDirectoryW(directory.c_str(), nullptr) && GetLastError() != ERROR_ALREADY_EXISTS)
            return false;
        // A UTF-16 BOM keeps non-ASCII folder and file names intact in profile APIs.
        const std::wstring data = L"\ufeff[Snip]\r\nFolder=" + folder + L"\r\nPattern=" + pattern +
                                  L"\r\nHidden=" + std::to_wstring(hidden) + L"\r\nDirect=" +
                                  std::to_wstring(int(direct)) + L"\r\n";
        auto temp = file + L".tmp";
        HANDLE out = CreateFileW(temp.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS,
                                 FILE_ATTRIBUTE_NORMAL, nullptr);
        if (out == INVALID_HANDLE_VALUE)
            return false;
        DWORD bytes = DWORD(data.size() * sizeof(wchar_t)), written{};
        bool ok = WriteFile(out, data.data(), bytes, &written, nullptr) && written == bytes;
        CloseHandle(out);
        if (!ok || !MoveFileExW(temp.c_str(), file.c_str(),
                                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
            DeleteFileW(temp.c_str());
            return false;
        }
        return true;
    }
};

inline std::wstring fileName(const std::wstring &pattern, SIZE dimensions, SYSTEMTIME date, int n) {
    if (pattern.empty() || pattern.size() > 160 || pattern.front() == L' ' ||
        pattern.find_first_of(L"\\/:*?\"<>|\r\n") != std::wstring::npos || pattern.back() == L'.' ||
        pattern.back() == L' ')
        return {};
    wchar_t day[16]{}, time[16]{};
    swprintf_s(day, L"%04u-%02u-%02u", date.wYear, date.wMonth, date.wDay);
    swprintf_s(time, L"%02u-%02u-%02u", date.wHour, date.wMinute, date.wSecond);
    std::wstring name = pattern;
    auto replace = [&](const wchar_t *token, const std::wstring &value) {
        for (size_t i = 0; (i = name.find(token, i)) != std::wstring::npos; i += value.size())
            name.replace(i, wcslen(token), value);
    };
    replace(L"{date}", day);
    replace(L"{time}", time);
    replace(L"{width}", std::to_wstring(dimensions.cx));
    replace(L"{height}", std::to_wstring(dimensions.cy));
    replace(L"{n}", std::to_wstring(n));
    if (name.find_first_of(L"{}") != std::wstring::npos || name.size() > 235)
        return {};
    if (name.size() >= 4 && !_wcsicmp(name.c_str() + name.size() - 4, L".png"))
        name.resize(name.size() - 4);
    auto base = name.substr(0, name.find(L'.'));
    if (base.empty() || name.back() == L'.' || name.back() == L' ' ||
        !_wcsicmp(base.c_str(), L"CON") || !_wcsicmp(base.c_str(), L"PRN") ||
        !_wcsicmp(base.c_str(), L"AUX") || !_wcsicmp(base.c_str(), L"NUL") ||
        (base.size() == 4 &&
         (!_wcsnicmp(base.c_str(), L"COM", 3) || !_wcsnicmp(base.c_str(), L"LPT", 3)) &&
         iswdigit(base[3])))
        return {};
    if (n > 1 && pattern.find(L"{n}") == std::wstring::npos)
        name += L" (" + std::to_wstring(n) + L")";
    return name + L".png";
}

inline std::wstring chooseFolder(HWND owner, const std::wstring &current) {
    IFileOpenDialog *dialog{};
    if (FAILED(CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(&dialog))))
        return {};
    std::wstring result;
    FILEOPENDIALOGOPTIONS flags{};
    dialog->GetOptions(&flags);
    dialog->SetOptions(flags | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST);
    dialog->SetTitle(L"Choose screenshot folder");
    IShellItem *item{};
    if (SUCCEEDED(SHCreateItemFromParsingName(current.c_str(), nullptr, IID_PPV_ARGS(&item)))) {
        dialog->SetFolder(item);
        item->Release();
    }
    if (SUCCEEDED(dialog->Show(owner)) && SUCCEEDED(dialog->GetResult(&item))) {
        PWSTR path{};
        if (SUCCEEDED(item->GetDisplayName(SIGDN_FILESYSPATH, &path))) {
            result = path;
            CoTaskMemFree(path);
        }
        item->Release();
    }
    dialog->Release();
    return result;
}

// Both the standalone dialog and HexNotch's GPUI page use these names, rules and file.
inline std::wstring toolName(size_t index) {
    std::wstring label = commands[index].hint;
    return label.substr(0, label.find(L" ·"));
}

enum class PreferenceResult { Ok, Folder, Pattern, Storage };
inline PreferenceResult applyPreferences(const Preferences &next, SIZE dimensions) {
    const auto attr = GetFileAttributesW(next.folder.c_str());
    if (attr == INVALID_FILE_ATTRIBUTES || !(attr & FILE_ATTRIBUTE_DIRECTORY) ||
        !std::filesystem::path(next.folder).is_absolute() ||
        next.folder.find_first_of(L"\r\n") != std::wstring::npos)
        return PreferenceResult::Folder;
    SYSTEMTIME now{};
    GetLocalTime(&now);
    if (fileName(next.pattern, dimensions, now, 1).empty())
        return PreferenceResult::Pattern;
    return next.persist() ? PreferenceResult::Ok : PreferenceResult::Storage;
}

struct SnipSettings {
    enum { Folder = 100, Browse, Pattern, Preview, Direct, DefaultTools, FirstTool = 200 };
    const Theme &theme;
    Preferences &prefs;
    SIZE dimensions;
    RECT work;
    float scale;
    HWND dialog{};
    HFONT font{}, bold{};
    HBRUSH surface{};

    SnipSettings(const Theme &theme, Preferences &prefs, SIZE dimensions, RECT work, float dpi)
        : theme(theme), prefs(prefs), dimensions(dimensions), work(work),
          scale(std::min({dpi, width(work) / 612.f, height(work) / 535.f})) {}
    ~SnipSettings() {
        DeleteObject(font);
        DeleteObject(bold);
        DeleteObject(surface);
    }

    int px(int units) const { return int(std::round(scale * float(units))); }

    // Let Windows own focus, keyboard toggles, accessibility state and the checkbox
    // indicator. Only replace its GDI caption with the same mask as the overlay.
    static LRESULT CALLBACK checkbox(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR,
                                     DWORD_PTR data) noexcept {
        if (msg != WM_PAINT)
            return DefSubclassProc(hwnd, msg, wp, lp);
        auto &self = *reinterpret_cast<SnipSettings *>(data);
        PAINTSTRUCT ps{};
        HDC dc = BeginPaint(hwnd, &ps);
        RECT r{};
        GetClientRect(hwnd, &r);
        FillRect(dc, &r, self.surface);
        int inset = self.px(20);
        int saved = SaveDC(dc);
        IntersectClipRect(dc, 0, 0, inset, r.bottom);
        DefSubclassProc(hwnd, WM_PRINTCLIENT, WPARAM(dc), PRF_CLIENT);
        RestoreDC(dc, saved);
        r.left = inset;
        wchar_t value[128]{};
        GetWindowTextW(hwnd, value, int(std::size(value)));
        {
            Graphics g(dc);
            caption(g, value, r, 13.5f * self.scale, rgb(self.theme.ink), false);
        }
        if (GetFocus() == hwnd && !(SendMessageW(hwnd, WM_QUERYUISTATE, 0, 0) & UISF_HIDEFOCUS))
            DrawFocusRect(dc, &r);
        EndPaint(hwnd, &ps);
        return 0;
    }

    HWND control(int id, const wchar_t *type, const wchar_t *label, DWORD style, int x, int y,
                 int w, int h, bool strong = false) const {
        if (!_wcsicmp(type, L"STATIC"))
            style = SS_OWNERDRAW;
        HWND child = CreateWindowExW(0, type, label, WS_VISIBLE | WS_CHILD | style, px(x), px(y),
                                     px(w), px(h), dialog, reinterpret_cast<HMENU>(INT_PTR(id)),
                                     GetModuleHandleW(nullptr), nullptr);
        if (!child)
            throw std::runtime_error("snip settings control");
        // Visual styles otherwise force black checkbox captions over a dark HexNotch surface.
        if ((style & BS_TYPEMASK) == BS_AUTOCHECKBOX && !_wcsicmp(type, L"BUTTON")) {
            SetWindowTheme(child, L"", L"");
            SetWindowSubclass(child, checkbox, 1, reinterpret_cast<DWORD_PTR>(this));
        }
        SendMessageW(child, WM_SETFONT, WPARAM(strong ? bold : font), FALSE);
        if (!_wcsicmp(type, L"EDIT"))
            SendMessageW(child, EM_SETMARGINS, EC_LEFTMARGIN | EC_RIGHTMARGIN,
                         MAKELPARAM(px(7), px(7)));
        return child;
    }

    std::wstring field(int id) const {
        auto edit = GetDlgItem(dialog, id);
        std::wstring text(size_t(GetWindowTextLengthW(edit)) + 1, L'\0');
        text.resize(GetWindowTextW(edit, text.data(), int(text.size())));
        return text;
    }

    void preview() const {
        SYSTEMTIME date{};
        GetLocalTime(&date);
        auto name = fileName(field(Pattern), dimensions, date, 1);
        SetDlgItemTextW(dialog, Preview,
                        name.empty() ? L"Enter a valid file name and check the tokens."
                                     : (L"Preview    " + name).c_str());
    }

    void init() {
        auto makeFont = [&](int weight) {
            return CreateFontW(-px(15), 0, 0, 0, weight, FALSE, FALSE, FALSE, DEFAULT_CHARSET,
                               OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
                               DEFAULT_PITCH, L"Segoe UI Variable Text");
        };
        font = makeFont(FW_NORMAL);
        bold = makeFont(FW_SEMIBOLD);
        Color face = rgb(theme.surface);
        surface = CreateSolidBrush(RGB(face.GetR(), face.GetG(), face.GetB()));
        const COLORREF caption = RGB(face.GetR(), face.GetG(), face.GetB());
        const Color ink = rgb(theme.ink);
        const COLORREF title = RGB(ink.GetR(), ink.GetG(), ink.GetB());
        // Windows 11 supports themed title bars. Earlier versions retain system chrome.
        DwmSetWindowAttribute(dialog, DWMWA_CAPTION_COLOR, &caption, sizeof(caption));
        DwmSetWindowAttribute(dialog, DWMWA_TEXT_COLOR, &title, sizeof(title));
        RECT r{0, 0, px(582), px(486)};
        AdjustWindowRectExForDpi(&r, GetWindowLongW(dialog, GWL_STYLE), FALSE,
                                 GetWindowLongW(dialog, GWL_EXSTYLE), GetDpiForWindow(dialog));
        SetWindowPos(dialog, HWND_TOP, work.left + (width(work) - width(r)) / 2,
                     work.top + (height(work) - height(r)) / 2, width(r), height(r),
                     SWP_NOACTIVATE);
        constexpr DWORD button = WS_TABSTOP | BS_PUSHBUTTON;
        constexpr DWORD check = WS_TABSTOP | BS_AUTOCHECKBOX;
        constexpr DWORD edit = WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL;
        control(-1, L"STATIC", L"Save folder", 0, 22, 16, 486, 21, true);
        auto path = control(Folder, L"EDIT", prefs.folder.c_str(), edit, 22, 42, 436, 27);
        SendMessageW(path, EM_SETLIMITTEXT, 32700, 0);
        control(Browse, L"BUTTON", L"Browse…", button, 466, 41, 94, 29);
        control(-1, L"STATIC", L"File name", 0, 22, 84, 490, 20, true);
        auto pattern = control(Pattern, L"EDIT", prefs.pattern.c_str(), edit, 22, 109, 538, 27);
        SendMessageW(pattern, EM_SETLIMITTEXT, 160, 0);
        control(-1, L"STATIC", L"Use {date}, {time}, {width}, {height} or {n} for a sequence.", 0,
                22, 142, 538, 21);
        control(Preview, L"STATIC", L"", SS_ENDELLIPSIS | SS_NOPREFIX, 22, 165, 538, 22);
        preview();
        control(Direct, L"BUTTON", L"Save directly to this folder without asking", check, 22, 194,
                538, 26);
        CheckDlgButton(dialog, Direct, prefs.direct ? BST_CHECKED : BST_UNCHECKED);
        control(-1, L"STATIC", L"Toolbar", 0, 22, 240, 320, 23, true);
        control(DefaultTools, L"BUTTON", L"Show all", button, 468, 233, 92, 29);
        for (size_t i = 0; i < optionalCount; ++i) {
            auto name = toolName(i);
            control(FirstTool + int(i), L"BUTTON", name.c_str(), check, 22 + int(i % 4) * 135,
                    273 + int(i / 4) * 29, 132, 27);
            CheckDlgButton(dialog, FirstTool + int(i),
                           (prefs.hidden & (1u << i)) ? BST_UNCHECKED : BST_CHECKED);
        }
        control(-1, L"STATIC", L"Hidden tools keep their shortcuts.", 0, 22, 439, 270, 23);
        control(IDCANCEL, L"BUTTON", L"Cancel", button, 358, 431, 90, 34);
        control(IDOK, L"BUTTON", L"Apply", WS_TABSTOP | BS_DEFPUSHBUTTON, 456, 431, 104, 34, true);
    }

    void apply() {
        Preferences next = prefs;
        next.folder = field(Folder);
        next.pattern = field(Pattern);
        next.direct = IsDlgButtonChecked(dialog, Direct) == BST_CHECKED;
        next.hidden = 0;
        for (size_t i = 0; i < optionalCount; ++i)
            if (IsDlgButtonChecked(dialog, FirstTool + int(i)) != BST_CHECKED)
                next.hidden |= 1u << i;
        switch (applyPreferences(next, dimensions)) {
        case PreferenceResult::Folder:
            error(dialog, L"Choose an existing folder with an absolute path.");
            SetFocus(GetDlgItem(dialog, Folder));
            return;
        case PreferenceResult::Pattern:
            error(dialog, L"Enter a valid file name using the listed tokens.");
            SetFocus(GetDlgItem(dialog, Pattern));
            return;
        case PreferenceResult::Storage:
            error(dialog, L"Could not store the snipping preferences.");
            return;
        case PreferenceResult::Ok:
            break;
        }
        prefs = std::move(next);
        EndDialog(dialog, IDOK);
    }

    static INT_PTR CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) noexcept {
        auto *self = reinterpret_cast<SnipSettings *>(GetWindowLongPtrW(hwnd, DWLP_USER));
        try {
            if (msg == WM_INITDIALOG) {
                self = reinterpret_cast<SnipSettings *>(lp);
                SetWindowLongPtrW(hwnd, DWLP_USER, lp);
                self->dialog = hwnd;
                self->init();
                return TRUE;
            }
            if (!self)
                return FALSE;
            if (msg == WM_DRAWITEM) {
                auto &item = *reinterpret_cast<DRAWITEMSTRUCT *>(lp);
                if (item.CtlType != ODT_STATIC)
                    return FALSE;
                // Several labels share ID -1. Read the specific control being painted.
                wchar_t value[512]{};
                GetWindowTextW(item.hwndItem, value, int(std::size(value)));
                FillRect(item.hDC, &item.rcItem, self->surface);
                Graphics g(item.hDC);
                caption(g, value, item.rcItem, 14.f * self->scale, rgb(self->theme.ink), false);
                return TRUE;
            }
            if (msg == WM_CTLCOLORSTATIC || msg == WM_CTLCOLORBTN || msg == WM_CTLCOLORDLG) {
                auto dc = reinterpret_cast<HDC>(wp);
                auto color = rgb(self->theme.ink);
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, RGB(color.GetR(), color.GetG(), color.GetB()));
                return reinterpret_cast<INT_PTR>(self->surface);
            }
            if (msg == WM_COMMAND) {
                switch (LOWORD(wp)) {
                case IDCANCEL:
                    EndDialog(hwnd, IDCANCEL);
                    return TRUE;
                case IDOK:
                    self->apply();
                    return TRUE;
                case Pattern:
                    if (HIWORD(wp) == EN_CHANGE)
                        self->preview();
                    return TRUE;
                case Browse: {
                    auto path = chooseFolder(hwnd, self->field(Folder));
                    if (!path.empty())
                        SetDlgItemTextW(hwnd, Folder, path.c_str());
                    return TRUE;
                }
                case DefaultTools:
                    for (int i = 0; i < int(optionalCount); ++i)
                        CheckDlgButton(hwnd, FirstTool + i, BST_CHECKED);
                    return TRUE;
                }
            }
        } catch (...) {
            EndDialog(hwnd, IDCANCEL);
            error(GetParent(hwnd), L"Could not open the snip settings.");
        }
        return FALSE;
    }

    bool show(HWND owner) {
        // Use a real modal dialog for Tab navigation, default actions and screen readers.
        struct Template {
            DLGTEMPLATE dialog;
            WORD menu, windowClass;
            wchar_t title[32];
        };
        alignas(DWORD) Template data{};
        data.dialog.style = WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME;
        data.dialog.dwExtendedStyle = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        wcscpy_s(data.title, L"HexNotch | Snip settings");
        auto result = DialogBoxIndirectParamW(GetModuleHandleW(nullptr), &data.dialog, owner, proc,
                                              reinterpret_cast<LPARAM>(this));
        if (result == -1)
            error(owner, L"Could not open the snip settings.");
        return result == IDOK;
    }
};
} // namespace snip
