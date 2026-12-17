param(
    [Parameter(Mandatory)]
    [string] $PortableExe,
    [string] $Setup = 'target/HexNotch-Setup-x64.exe'
)

$ErrorActionPreference = 'Stop'
$Setup = (Resolve-Path -LiteralPath $Setup).Path
$portable = (Resolve-Path -LiteralPath $PortableExe).Path
$hash = (Get-FileHash -LiteralPath $portable).Hash
$version = [Diagnostics.FileVersionInfo]::GetVersionInfo($portable).ProductVersion
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\HexCore99.WiNotch_is1'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$programs = [Environment]::GetFolderPath('Programs')
$shortcut = Join-Path $programs 'HexNotch.lnk'
$profile = Join-Path $env:LOCALAPPDATA 'wi-notch'
$root = (New-Item -ItemType Directory -Path (Join-Path $env:TEMP "hexnotch-test-$([guid]::NewGuid())")).FullName

if ((Test-Path -LiteralPath $key) -or (Test-Path -LiteralPath $profile) -or
    (Get-ItemProperty -LiteralPath $runKey -Name 'wi-notch' -ErrorAction SilentlyContinue)) {
    throw 'Run the installer smoke test under a clean, disposable Windows user.'
}

function Invoke-Installer([string] $path, [string] $phase) {
    $log = Join-Path $root "$phase.log"
    $process = Start-Process -FilePath $path -ArgumentList @(
        '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', ('/LOG="' + $log + '"')
    ) -Wait -PassThru
    if ($process.ExitCode) {
        Get-Content -LiteralPath $log -ErrorAction SilentlyContinue | Select-Object -Last 60
        throw "$phase failed ($($process.ExitCode))."
    }
}

function Assert-Installed([string] $directory) {
    $install = Get-ItemProperty -LiteralPath $key
    $exe = Join-Path $directory 'HexNotch.exe'
    if ($install.DisplayName -ne 'HexNotch' -or $install.DisplayVersion -ne $version -or
        $install.InstallLocation.TrimEnd('\') -ne $directory.TrimEnd('\')) {
        throw 'Unexpected Installed Apps metadata.'
    }
    if ((Get-FileHash -LiteralPath $exe).Hash -ne $hash) { throw 'Unexpected payload.' }
    if (!(Test-Path -LiteralPath $shortcut) -or
        (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut).TargetPath -ne $exe) {
        throw 'Unexpected Start menu shortcut.'
    }
}

function Remove-Installed([string] $directory, [string] $phase) {
    Invoke-Installer (Get-ItemPropertyValue -LiteralPath $key -Name UninstallString).Trim('"') $phase
    if ((Test-Path -LiteralPath $key) -or (Test-Path -LiteralPath $shortcut) -or
        (Test-Path -LiteralPath (Join-Path $directory 'HexNotch.exe')) -or
        (Get-ItemProperty -LiteralPath $runKey -Name 'wi-notch' -ErrorAction SilentlyContinue)) {
        throw 'Uninstall left an executable, registry entry, shortcut or startup command.'
    }
}

$clean = Join-Path $env:LOCALAPPDATA 'Programs\HexNotch'
Invoke-Installer $Setup 'clean-install'
Assert-Installed $clean
$inputPath = (New-TemporaryFile).FullName
$outputPath = (New-TemporaryFile).FullName
$worker = Start-Process (Join-Path $clean 'HexNotch.exe') '--task-manager-worker' -PassThru -RedirectStandardInput $inputPath -RedirectStandardOutput $outputPath
if (!$worker.WaitForExit(30000)) { $worker.Kill(); throw 'Release worker timed out.' }
if ($worker.ExitCode -or (Get-Content $outputPath -First 1) -ne 'ready') { throw 'Release worker failed.' }
Remove-Installed $clean 'clean-uninstall'
Write-Host 'Clean installation, executable loader and uninstall passed.'

$legacySetup = Join-Path $root 'WiNotch-Setup-x64.exe'
Invoke-WebRequest 'https://github.com/HexCore99/hexnotch/releases/download/v1.2.0/WiNotch-Setup-x64.exe' -OutFile $legacySetup
if ((Get-FileHash $legacySetup).Hash -ne '9A20852100F9C0BE769B7ED5921E76E04D81ED0E81483DECB9ECB63B1BD0B4A0') {
    throw 'The published v1.2.0 installer does not match the pinned digest.'
}
Invoke-Installer $legacySetup 'install-v1.2.0'
$legacy = Get-ItemProperty -LiteralPath $key
$legacyDir = $legacy.InstallLocation.TrimEnd('\')
$legacyExe = Join-Path $legacyDir 'wi-notch.exe'
if ($legacy.DisplayVersion -ne '1.2.0' -or !(Test-Path -LiteralPath $legacyExe)) {
    throw 'The baseline installation is missing.'
}
New-Item -ItemType Directory -Path $profile -Force | Out-Null
if (!(Test-Path -LiteralPath $runKey)) { New-Item -Path $runKey | Out-Null }
Set-ItemProperty -LiteralPath $runKey -Name 'wi-notch' -Value ('"' + $legacyExe + '"')
Set-Content -LiteralPath (Join-Path $profile 'settings.json') -Value '{"open_on_startup":true,"top_gap":7}'
Set-Content -LiteralPath (Join-Path $profile 'calendar-tasks.json') -Value '{"2026-12-18":[{"text":"Keep this task","done":false}]}'
Set-Content -LiteralPath (Join-Path $profile 'pomodoro-focus.json') -Value '{"2026-12-18":{"Design":1500}}'
@'
import sqlite3, sys
with sqlite3.connect(sys.argv[1]) as db:
    db.executescript("""
        CREATE TABLE history (id INTEGER PRIMARY KEY, position INTEGER, pinned INTEGER);
        CREATE TABLE items (id INTEGER PRIMARY KEY, text_value TEXT, paths TEXT, png BLOB, dib_v5 BLOB, dib BLOB);
        INSERT INTO history VALUES (1, 1, 1);
        INSERT INTO items (id, text_value) VALUES (1, 'Pinned clipboard history');
    """)
'@ | python - (Join-Path $profile 'clipboard-history.sqlite3')
if ($LASTEXITCODE) { throw 'Could not create the clipboard history fixture.' }
$files = Get-ChildItem -LiteralPath $profile -File | Get-FileHash

foreach ($phase in 'upgrade-v1.2.0', 'reinstall') {
    Invoke-Installer $Setup $phase
    Assert-Installed $legacyDir
    $expectedRun = '"' + (Join-Path $legacyDir 'HexNotch.exe') + '"'
    if ((Get-ItemPropertyValue -LiteralPath $runKey -Name 'wi-notch') -ne $expectedRun) {
        throw 'The existing startup command was not updated in place.'
    }
    if ((Test-Path -LiteralPath $legacyExe) -or (Test-Path -LiteralPath $clean) -or
        (Test-Path -LiteralPath (Join-Path $programs 'WiNotch.lnk')) -or
        (Test-Path -LiteralPath (Join-Path $programs 'Winoch.lnk'))) {
        throw 'The upgrade left a duplicate installation or old shortcut.'
    }
}
Remove-Installed $legacyDir 'upgraded-uninstall'
foreach ($fixture in $files) {
    if ((Get-FileHash -LiteralPath $fixture.Path).Hash -ne $fixture.Hash) {
        throw "The installer or uninstaller changed persisted data at $($fixture.Path)."
    }
}
Write-Host 'Published WiNotch v1.2.0 upgraded and reinstalled in place. Application data remained byte-for-byte intact.'
