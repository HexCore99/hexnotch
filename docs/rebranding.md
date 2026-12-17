# WiNotch to HexNotch upgrade

Run **HexNotch-Setup-x64.exe** under the same Windows account after quitting WiNotch. The new Start menu shortcut is **HexNotch**. Windows may require you to pin the new shortcut again.

Setup retains the Inno AppId `HexCore99.WiNotch` and updates its existing per-user uninstall entry. Existing installations keep their registered directory, including the historical `Programs\Winoch` spelling where used. New installations default to `Programs\HexNotch`. Setup updates the matching old Run command to point to `HexNotch.exe` using the existing value name, then removes the previous executable and shortcuts from that installation. A portable launch continues to apply the saved startup preference to its current executable path.

## Retained identifiers

| Identifier | Reason |
| --- | --- |
| `%LOCALAPPDATA%\wi-notch` | Shared data directory for settings, clipboard SQLite history, tasks, focus history, screen time, playback state, Windows Settings cache and update notices. No files are renamed or copied. Uninstall leaves them available for a reinstall. |
| `HexCore99.WiNotch` and `HexCore99.WiNotch_is1` | Upgrade and uninstall identity for Inno Setup. The production MSIX also retains its package name and requires the same publisher to upgrade in place. |
| `HexCore99.WiNotch.Dev`, development publisher, `WiNotch` application ID and `WiNotchStartup` | Preserve packaged activation, notification permissions and the existing Startup task and approval. |
| `Local\HexCore99.WiNotch` and its restart handshake | Prevent the old and new binaries from running side by side within the same Windows session. |
| `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\wi-notch` | Reuse the same startup entry and Windows Startup Apps approval. No second Run value or Task Scheduler task is installed. |
| `WI_NOTCH_*`, `.wi-notch-update.lock`, clipboard format, temporary worker prefixes and `winotch-settings:` search targets | Keep helper protocols, build overrides and existing cached targets compatible. |

## Update discovery

WiNotch v1.2.0 disables API redirects and checks the full browser download URL against the old repository path. GitHub responds to that API path with HTTP 301 and emits release assets under the renamed repository. Adding a legacy-named asset alone cannot make that client accept a new release. The [v1.3.0 release notes](releases/v1.3.0.md) direct users to Setup or the portable download for this transition.

HexNotch checks the canonical GitHub API endpoint and uses the exact `hexnotch-v<version>-windows-x64.exe` asset URL. It verifies the SHA-256 digest before replacement and rolls back if the new executable fails startup. The installer and portable updater share single-instance protection with the old executable.
