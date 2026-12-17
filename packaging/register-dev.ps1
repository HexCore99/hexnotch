param(
    [switch] $StageOnly,
    [switch] $Launch,
    [string] $ExecutablePath,
    [string] $PackageDirectory
)

$ErrorActionPreference = 'Stop'
Import-Module Microsoft.PowerShell.Utility
$projectDirectory = Split-Path -Parent $PSScriptRoot
if (!$PackageDirectory) {
    $PackageDirectory = if ($StageOnly) {
        Join-Path $projectDirectory 'target/notifications-dev'
    } else {
        Join-Path $env:LOCALAPPDATA 'wi-notch/development-package'
    }
}
$assetDirectory = Join-Path $packageDirectory 'Assets'

if (!$ExecutablePath) {
    Push-Location -LiteralPath $projectDirectory
    try {
        $rustTarget = rustc --version --verbose | Where-Object { $_ -eq 'host: x86_64-pc-windows-msvc' }
        if (!$rustTarget) { throw 'Use the x64 Windows MSVC Rust toolchain for this package.' }
        cargo build --locked --target-dir target
        if ($LASTEXITCODE -ne 0) { throw 'The HexNotch build failed.' }
    } finally {
        Pop-Location
    }
    $ExecutablePath = Join-Path $projectDirectory 'target/debug/HexNotch.exe'
}

New-Item -ItemType Directory -Path $assetDirectory -Force | Out-Null
$packageDirectory = (Resolve-Path -LiteralPath $packageDirectory).Path
$stagedExe = Join-Path $packageDirectory 'HexNotch.exe'
$previousExe = Join-Path $packageDirectory 'wi-notch.exe'
$running = Get-Process -Name 'wi-notch', 'HexNotch' -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -in $stagedExe, $previousExe }
if (!(Test-Path -LiteralPath $stagedExe) -or
    (Get-FileHash -LiteralPath $ExecutablePath).Hash -ne (Get-FileHash -LiteralPath $stagedExe).Hash) {
    if ($running) {
        throw 'Close HexNotch before running a newly built copy.'
    }
    Copy-Item -LiteralPath $ExecutablePath -Destination $stagedExe -Force
}

$manifest = Join-Path $packageDirectory 'AppxManifest.xml'
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'AppxManifest.xml') -Destination $manifest -Force

Add-Type -AssemblyName System.Drawing
$iconPath = Join-Path $projectDirectory 'assets/icons/wi-notch.png'
$icon = [System.Drawing.Image]::FromFile($iconPath)
try {
    foreach ($logo in @(@{ Name = 'StoreLogo.png'; Size = 50 }, @{ Name = 'Logo150.png'; Size = 150 }, @{ Name = 'Logo44.png'; Size = 44 })) {
        $logoPath = Join-Path $assetDirectory $logo.Name
        $bitmap = [System.Drawing.Bitmap]::new($logo.Size, $logo.Size)
        $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
        try {
            $graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
            $graphics.DrawImage($icon, 0, 0, $logo.Size, $logo.Size)
            $bitmap.Save($logoPath, [System.Drawing.Imaging.ImageFormat]::Png)
        } finally {
            $graphics.Dispose()
            $bitmap.Dispose()
        }
    }
} finally {
    $icon.Dispose()
}

if ($StageOnly) {
    Write-Output $manifest
    return
}

$definition = [xml](Get-Content -LiteralPath $manifest -Raw)
$identity = $definition.Package.Identity
Import-Module Appx
$package = Get-AppxPackage -Name $identity.Name
if (!$package -or $package.InstallLocation -ne $packageDirectory -or
    $package.Version -ne [version]$identity.Version -or $package.Status -ne 'Ok') {
    Add-AppxPackage -Register $manifest
    $package = Get-AppxPackage -Name $identity.Name
}

if (Test-Path -LiteralPath $previousExe) {
    Remove-Item -LiteralPath $previousExe
}

if (!$Launch) {
    Write-Output 'Launch HexNotch from the Start menu.'
} elseif ($running) {
    Write-Output 'HexNotch is already running.'
} else {
    $appId = "$($package.PackageFamilyName)!$($definition.Package.Applications.Application.Id)"
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class HexNotchActivation
{
    [ComImport, Guid("2e941141-7f97-4756-ba1d-9decde894a3d")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IApplicationActivationManager
    {
        [PreserveSig]
        int ActivateApplication([MarshalAs(UnmanagedType.LPWStr)] string appId,
            [MarshalAs(UnmanagedType.LPWStr)] string arguments, uint options, out uint processId);
    }

    public static uint Launch(string appId)
    {
        var managerClass = Type.GetTypeFromCLSID(new Guid("45ba127d-10a8-46ea-8ab7-56ea9078943c"));
        var manager = (IApplicationActivationManager)Activator.CreateInstance(managerClass);
        uint processId;
        Marshal.ThrowExceptionForHR(manager.ActivateApplication(appId, null, 0, out processId));
        return processId;
    }
}
'@
    $appProcessId = [HexNotchActivation]::Launch($appId)
    Write-Output "Launched HexNotch, PID $appProcessId."
}
