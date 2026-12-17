[CmdletBinding(DefaultParameterSetName = 'Package')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Package')]
    [string] $Publisher,
    [Parameter(Mandatory, ParameterSetName = 'Package')]
    [version] $PackageVersion,
    [Parameter(Mandatory, ParameterSetName = 'Package')]
    [string] $NoticesDirectory,
    [Parameter(Mandatory, ParameterSetName = 'Installer')]
    [string] $SignedPackage
)

$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent $PSScriptRoot
$output = Join-Path $project 'target/installer'
$sdkRoot = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits/10/bin'
$sdk = Get-ChildItem -LiteralPath $sdkRoot -Directory |
    Where-Object { $_.Name -match '^\d+(\.\d+){3}$' -and (Test-Path (Join-Path $_.FullName 'x64/makeappx.exe')) } |
    Sort-Object { [version]$_.Name } -Descending |
    Select-Object -First 1

if (!$sdk) { throw 'Install the Windows SDK with MakeAppx and SignTool.' }
$makeAppx = Join-Path $sdk.FullName 'x64/makeappx.exe'
$signTool = Join-Path $sdk.FullName 'x64/signtool.exe'
New-Item -ItemType Directory -Path $output -Force | Out-Null

if ($PSCmdlet.ParameterSetName -eq 'Package') {
    if ($PackageVersion.Revision -lt 0) { throw 'Use a four-part Windows package version.' }
    $notices = (Resolve-Path -LiteralPath $NoticesDirectory).Path
    if (!(Test-Path -LiteralPath $notices -PathType Container)) { throw 'Supply a directory of third-party notices.' }

    $previousFlags = $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS
    Push-Location -LiteralPath $project
    try {
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
        cargo build --locked --release --target x86_64-pc-windows-msvc --target-dir target --bin HexNotch
        if ($LASTEXITCODE -ne 0) { throw 'The HexNotch build failed.' }
    } finally {
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = $previousFlags
        Pop-Location
    }

    $layout = Join-Path $output ([guid]::NewGuid().ToString('N'))
    $binary = Join-Path $project 'target/x86_64-pc-windows-msvc/release/HexNotch.exe'
    $manifestPath = & (Join-Path $PSScriptRoot 'register-dev.ps1') -StageOnly -ExecutablePath $binary -PackageDirectory $layout
    Copy-Item -LiteralPath $notices -Destination (Join-Path $layout 'licenses') -Recurse
    [xml] $manifest = Get-Content -LiteralPath $manifestPath -Raw
    $identity = $manifest.Package.Identity
    $identity.SetAttribute('Name', 'HexCore99.WiNotch')
    $identity.SetAttribute('Publisher', $Publisher)
    $identity.SetAttribute('Version', $PackageVersion.ToString())
    $manifest.Package.Properties.DisplayName = 'HexNotch'
    $manifest.Package.Properties.PublisherDisplayName = 'HexCore99'
    $manifest.SelectSingleNode('//*[local-name()="VisualElements"]').SetAttribute('DisplayName', 'HexNotch')
    $manifest.SelectSingleNode('//*[local-name()="StartupTask"]').SetAttribute('DisplayName', 'HexNotch')
    $manifest.Save($manifestPath)

    $package = Join-Path $output 'hexnotch-x64.msix'
    $packLog = Join-Path $output 'makeappx.log'
    & $makeAppx pack /d $layout /p $package /o *> $packLog
    if ($LASTEXITCODE -ne 0) { throw "MakeAppx could not create the MSIX package. See $packLog." }
    Write-Output $package
    return
}

$package = (Resolve-Path -LiteralPath $SignedPackage).Path
& $signTool verify /pa $package
if ($LASTEXITCODE -ne 0) { throw 'The MSIX signature must be trusted before it can be bundled.' }

Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [IO.Compression.ZipFile]::OpenRead($package)
try {
    $entry = $archive.GetEntry('AppxManifest.xml')
    if (!$entry) { throw 'The MSIX is missing its manifest.' }
    $reader = [IO.StreamReader]::new($entry.Open())
    try {
        [xml] $manifest = $reader.ReadToEnd()
    } finally {
        $reader.Dispose()
    }
} finally {
    $archive.Dispose()
}

$identity = $manifest.Package.Identity
if ($identity.GetAttribute('Name') -ne 'HexCore99.WiNotch' -or $identity.GetAttribute('ProcessorArchitecture') -ne 'x64') {
    throw 'Expected a signed Windows x64 package for HexCore99.WiNotch.'
}

$setup = Join-Path $output 'HexNotch-MSIX-Setup-x64.exe'
$previousPackage = $env:WI_NOTCH_SETUP_PACKAGE
$previousPublisher = $env:WI_NOTCH_SETUP_PUBLISHER
try {
    $env:WI_NOTCH_SETUP_PACKAGE = $package
    $env:WI_NOTCH_SETUP_PUBLISHER = $identity.GetAttribute('Publisher')
    rustc --edition 2024 --target x86_64-pc-windows-msvc -C opt-level=2 -C target-feature=+crt-static (Join-Path $PSScriptRoot 'setup.rs') -o $setup
    if ($LASTEXITCODE -ne 0) { throw 'The setup executable build failed.' }
} finally {
    $env:WI_NOTCH_SETUP_PACKAGE = $previousPackage
    $env:WI_NOTCH_SETUP_PUBLISHER = $previousPublisher
}
Write-Output $setup
