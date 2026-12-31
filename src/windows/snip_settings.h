#pragma once

namespace snip {
inline void error(HWND owner, const wchar_t *message) {
    MessageBoxW(owner, message, L"HexNotch Snip", MB_OK | MB_ICONERROR | MB_TOPMOST);
}

// GPUI settings and capture workers share these preferences.
constexpr wchar_t defaultPattern[] = L"Snip_{date}_{time}";
constexpr size_t optionalCount = size_t(Tool::Displays);
static_assert(optionalCount < 32);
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

// Keep the native dispatch order and the GPUI recorder on one binding table.
// The first entries are the toolbar commands, including hidden tools.
enum Extra : size_t {
    SaveAs = std::size(commands), AllScreens, Reset, Adjust, Exit, Confirm, Next, Previous,
    CommitText, TextTab, RedoAlternate, ToggleBar, DeleteMark, PickColor, Thicker, Thinner,
    FirstScreen, MoveLeft = FirstScreen + 9, GrowLeft = MoveLeft + 4, CenterLeft = GrowLeft + 4,
    KeyCount = CenterLeft + 4
};

struct KeySpec {
    const wchar_t *name;
    unsigned defaultKey;
    const wchar_t *group;
};

constexpr auto keySpecs = [] {
    std::array<KeySpec, KeyCount> entries{};
    for (size_t i = 0; i < std::size(commands); ++i) {
        const auto item = commands[i];
        auto group = item.tool <= Tool::Size ? L"Tools" : item.tool <= Tool::Redo ? L"Editing"
                           : item.tool <= Tool::Shelf ? L"Export" : L"Capture";
        entries[i] = {item.hint, item.shortcut, group};
    }
    entries[SaveAs] = {L"Save As", control | shiftKey | 'S', L"Export"};
    entries[AllScreens] = {L"Full screen · all displays", control | 'A', L"Capture"};
    entries[Reset] = {L"Reset selection", control | VK_BACK, L"Capture"};
    entries[Adjust] = {L"Adjust selection", control | 'M', L"Capture"};
    entries[Exit] = {L"Exit capture", control | 'Q', L"Capture"};
    entries[Confirm] = {L"Copy or activate focused tool", VK_RETURN, L"Capture"};
    entries[Next] = {L"Focus next tool", VK_TAB, L"Editing"};
    entries[Previous] = {L"Focus previous tool", shiftKey | VK_TAB, L"Editing"};
    entries[CommitText] = {L"Place text", control | VK_RETURN, L"Editing"};
    entries[TextTab] = {L"Place text (alternate)", VK_TAB, L"Editing"};
    entries[RedoAlternate] = {L"Redo (alternate)", control | shiftKey | 'Z', L"Editing"};
    entries[ToggleBar] = {L"Toggle toolbar", VK_SPACE, L"Editing"};
    entries[DeleteMark] = {L"Delete annotation", VK_DELETE, L"Editing"};
    entries[PickColor] = {L"Sample color", 'G', L"Editing"};
    entries[Thicker] = {L"Increase stroke size", VK_OEM_PLUS, L"Editing"};
    entries[Thinner] = {L"Decrease stroke size", VK_OEM_MINUS, L"Editing"};
    constexpr const wchar_t *screens[] = {L"Display 1", L"Display 2", L"Display 3", L"Display 4",
        L"Display 5", L"Display 6", L"Display 7", L"Display 8", L"Display 9"};
    for (unsigned i = 0; i < std::size(screens); ++i)
        entries[FirstScreen + i] = {screens[i], '1' + i, L"Displays"};
    constexpr const wchar_t *directions[] = {L"Left", L"Up", L"Right", L"Down"};
    for (unsigned i = 0; i < 4; ++i) {
        const unsigned key = VK_LEFT + i;
        entries[MoveLeft + i] = {directions[i], key, L"Move selection"};
        entries[GrowLeft + i] = {directions[i], shiftKey | key, L"Resize selection"};
        entries[CenterLeft + i] = {directions[i], control | shiftKey | key, L"Resize from center"};
    }
    return entries;
}();

constexpr size_t KeyCapacity = 80; // mirrors snip.rs::KEY_CAPACITY
static_assert(KeyCount <= KeyCapacity);
static_assert([] {
    for (size_t i = 0; i < std::size(commands); ++i)
        if (size_t(commands[i].tool) != i) return false;
    return true;
}());

inline unsigned chord(WPARAM key) {
    unsigned mods = 0;
    if (GetKeyState(VK_CONTROL) < 0)
        mods |= MOD_CONTROL;
    if (GetKeyState(VK_SHIFT) < 0)
        mods |= MOD_SHIFT;
    if (GetKeyState(VK_MENU) < 0)
        mods |= MOD_ALT;
    // Both the numpad and the shifted main-keyboard + adjust the same stroke.
    if (key == VK_OEM_PLUS && mods == MOD_SHIFT) mods = 0;
    if (key == VK_ADD) key = VK_OEM_PLUS;
    if (key == VK_SUBTRACT) key = VK_OEM_MINUS;
    return (mods << 8) | unsigned(key);
}

inline std::wstring shortcutName(unsigned code) {
    if (!code)
        return {};
    std::wstring label;
    if (code & control) label += L"Ctrl+";
    if (code & (MOD_ALT << 8)) label += L"Alt+";
    if (code & shiftKey) label += L"Shift+";
    const auto vk = code & 255;
    switch (vk) {
    case VK_LEFT: return label + L"Left";
    case VK_RIGHT: return label + L"Right";
    case VK_UP: return label + L"Up";
    case VK_DOWN: return label + L"Down";
    case VK_DELETE: return label + L"Delete";
    case VK_INSERT: return label + L"Insert";
    case VK_HOME: return label + L"Home";
    case VK_END: return label + L"End";
    case VK_PRIOR: return label + L"Page Up";
    case VK_NEXT: return label + L"Page Down";
    case VK_ESCAPE: return label + L"Esc";
    case VK_RETURN: return label + L"Enter";
    case VK_OEM_PLUS: return label + L"=";
    case VK_OEM_MINUS: return label + L"−";
    case VK_OEM_COMMA: return label + L",";
    }
    auto scan = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX);
    wchar_t buffer[64]{};
    GetKeyNameTextW(LONG((scan & 255) << 16) | ((scan & 0xff00) ? 1 << 24 : 0), buffer, 64);
    return label + buffer;
}

struct Shortcuts {
    std::array<unsigned, KeyCount> keys{};
    Shortcuts() {
        for (size_t i = 0; i < KeyCount; ++i)
            keys[i] = keySpecs[i].defaultKey;
    }

    std::wstring hint(size_t i) const {
        auto text = std::wstring(keySpecs[i].name) + suffix(i);
        switch (commands[i].tool) {
        case Tool::Save: if (keys[SaveAs]) text += L"   ·   Save As" + suffix(SaveAs); break;
        case Tool::Text: if (keys[CommitText]) text += suffix(CommitText) + L" to place"; break;
        case Tool::Region: text += L" · Alt+drag to move an annotation"; break;
        case Tool::Color: text += L" · right-click"; break;
        case Tool::Size: text += L" · scroll" + suffix(Thicker) + suffix(Thinner); break;
        case Tool::Copy: if (keys[Confirm]) text += suffix(Confirm, L" or "); break;
        default: break;
        }
        return text;
    }
    std::wstring suffix(size_t i, const wchar_t *separator = L" · ") const {
        return keys[i] ? separator + shortcutName(keys[i]) : L"";
    }
    size_t match(WPARAM vk, bool editing = false) const {
        const auto code = chord(vk);
        // Text entry has its own shortcuts so regular tool keys can still type.
        if (editing) {
            for (auto id : {size_t(Tool::Close), size_t(CommitText), size_t(TextTab)})
                if (code == keys[id]) return id;
            return KeyCount;
        }
        for (size_t i = 0; i < KeyCount; ++i)
            if (i != CommitText && i != TextTab && keys[i] == code)
                return i;
        return KeyCount;
    }
    static std::wstring settingName(size_t index) {
        return std::wstring(keySpecs[index].group) + L"." + keySpecs[index].name;
    }
    void load(const std::wstring &file) {
        // Read the section once. Shortcut edits are independent of the filename and folder.
        wchar_t section[8192]{};
        GetPrivateProfileSectionW(L"Shortcuts", section, DWORD(std::size(section)), file.c_str());
        for (wchar_t *at = section; *at; at += wcslen(at) + 1) {
            const auto sep = wcschr(at, L'=');
            if (!sep) continue;
            wchar_t *end{};
            auto value = wcstoul(sep + 1, &end, 10);
            if (*end || end == sep + 1 || value > 0x7ff)
                continue;
            for (size_t i = 0; i < KeyCount; ++i) {
                if (std::wstring_view(at, sep - at) == settingName(i)) {
                    keys[i] = value;
                    break;
                }
            }
        }
    }
    std::wstring serialize() const {
        std::wstring section = L"\r\n[Shortcuts]\r\n";
        for (size_t i = 0; i < KeyCount; ++i) {
            if (keys[i] != keySpecs[i].defaultKey)
                section += settingName(i) + L"=" + std::to_wstring(keys[i]) + L"\r\n";
        }
        return section;
    }
};

struct Preferences {
    std::wstring folder{downloads()}, pattern{defaultPattern};
    unsigned hidden{};
    bool direct{};
    Shortcuts shortcuts;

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
        prefs.shortcuts.load(file);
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
                                  std::to_wstring(int(direct)) + L"\r\n" + shortcuts.serialize();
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
} // namespace snip
