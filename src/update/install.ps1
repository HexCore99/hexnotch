$ErrorActionPreference = 'Stop'
$target = $env:WI_NOTCH_UPDATE_TARGET
$transaction = $env:WI_NOTCH_UPDATE_TRANSACTION
$directory = [IO.Path]::GetDirectoryName($target)
$candidate = [IO.Path]::Combine($transaction, 'new.exe')
$backup = [IO.Path]::Combine($transaction, 'previous.exe')
$ready = [IO.Path]::Combine($transaction, 'app-ready')
$lockPath = [IO.Path]::Combine($directory, '.wi-notch-update.lock')
$parentExited = $false
$helperReady = $false
$replaceAttempted = $false
$keepBackup = $false
$reportedByApp = $false
$failure = $null
$lock = $null
$parent = $null
$child = $null

function Get-ExecutableDigest([string] $path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $stream = [IO.File]::OpenRead($path)
        try {
            [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '')
        } finally {
            $stream.Dispose()
        }
    } finally {
        $sha.Dispose()
    }
}

function Start-HexNotch([string] $marker, [string] $failureMessage) {
    $start = [Diagnostics.ProcessStartInfo]::new($target)
    $start.UseShellExecute = $false
    if ($marker) {
        $start.EnvironmentVariables['WI_NOTCH_UPDATE_STARTUP_MARKER'] = $marker
    }
    if ($failureMessage) {
        $start.EnvironmentVariables['WI_NOTCH_UPDATE_FAILURE'] = $failureMessage
    }
    [Diagnostics.Process]::Start($start)
}

try {
    try {
        $lock = [IO.FileStream]::new($lockPath, 'OpenOrCreate', 'ReadWrite', 'None', 1, 'DeleteOnClose')
    } catch [IO.IOException] {
        throw 'Another update is running or the app folder is locked. Try again.'
    }
    $parent = [Diagnostics.Process]::GetProcessById([int] $env:WI_NOTCH_UPDATE_PARENT_PID)
    # Open and retain the process handle before asking the running app to exit.
    $null = $parent.Handle
    if ((Get-ExecutableDigest $candidate) -ne $env:WI_NOTCH_UPDATE_NEW_DIGEST) {
        throw 'The staged update failed its SHA-256 check.'
    }
    [IO.File]::WriteAllText([IO.Path]::Combine($transaction, 'helper-ready'), '')
    $helperReady = $true
    if (!$parent.WaitForExit(30000)) {
        throw 'HexNotch did not close for the update. Try again.'
    }
    $parentExited = $true
    if ((Get-ExecutableDigest $target) -ne $env:WI_NOTCH_UPDATE_ORIGINAL_DIGEST) {
        throw 'The running executable changed during the download. Check for updates again.'
    }
    [IO.File]::Copy($target, $backup)
    $replaceAttempted = $true
    # ReplaceFile preserves the original path and file metadata.
    [IO.File]::Replace($candidate, $target, [NullString]::Value)
    $child = Start-HexNotch $ready ''
    $deadline = [Diagnostics.Stopwatch]::StartNew()
    while (![IO.File]::Exists($ready)) {
        $stoppedWaiting = $child.WaitForExit(100) -or $deadline.Elapsed.TotalSeconds -ge 30
        if ($stoppedWaiting -and ![IO.File]::Exists($ready)) {
            throw 'The new version did not open its notch window.'
        }
    }
    # Keep Installed apps current only for the copy registered by Inno Setup.
    # A metadata error must never roll back a successful executable update.
    try {
        $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\HexCore99.WiNotch_is1'
        if (Test-Path -LiteralPath $key) {
            $location = Get-ItemPropertyValue -LiteralPath $key -Name InstallLocation
            $installedNames = 'HexNotch.exe', 'wi-notch.exe'
            if ($installedNames | Where-Object { [IO.Path]::Combine($location, $_) -eq $target }) {
                Set-ItemProperty -LiteralPath $key -Name DisplayVersion -Value $env:WI_NOTCH_UPDATE_VERSION
            }
        }
    } catch { Write-Warning $_.Exception.Message }
} catch {
    $failure = $_.Exception.Message
    if (!$helperReady) {
        [IO.File]::WriteAllText([IO.Path]::Combine($transaction, 'helper-error'), $failure)
        exit 1
    }
    try {
        if ($child -and !$child.HasExited) {
            $child.Kill()
            if (!$child.WaitForExit(5000)) {
                throw 'The new version did not exit.'
            }
        }
        if ($replaceAttempted) {
            if (![IO.File]::Exists($target)) {
                [IO.File]::Move($backup, $target)
            } elseif ((Get-ExecutableDigest $target) -ne $env:WI_NOTCH_UPDATE_ORIGINAL_DIGEST) {
                [IO.File]::Replace($backup, $target, [NullString]::Value)
            }
        }
        if ($parentExited) {
            $relaunched = Start-HexNotch '' $failure
            $relaunched.Dispose()
            $reportedByApp = $true
        }
    } catch {
        $keepBackup = [IO.File]::Exists($backup)
        $failure = "$failure`nRecovery failed: $($_.Exception.Message)"
        if ($keepBackup) {
            $failure += "`nPrevious executable: $backup"
        }
    }
} finally {
    if ($child) { $child.Dispose() }
    if ($parent) { $parent.Dispose() }
    if ($helperReady -and !$keepBackup) {
        try { [IO.Directory]::Delete($transaction, $true) } catch {}
    }
    if ($lock) { $lock.Dispose() }
}

if ($failure) {
    if (!$reportedByApp) {
        $null = [Reflection.Assembly]::Load('System.Windows.Forms, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089')
        [void] [Windows.Forms.MessageBox]::Show(
            $failure, 'HexNotch update failed', 'OK', 'Error'
        )
    }
    exit 1
}
