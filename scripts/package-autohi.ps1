#Requires -Version 7.0
[CmdletBinding()]
param([switch]$SkipBuild)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $root
try {
    if (-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
        throw 'Run with PowerShell 7 on Windows x64.'
    }

    $config = Get-Content -Raw -LiteralPath src-tauri/tauri.conf.json | ConvertFrom-Json
    $version = $config.version
    $package = Get-Content -Raw -LiteralPath package.json | ConvertFrom-Json
    $release = Get-Content -Raw -LiteralPath autohi-release.json | ConvertFrom-Json
    $releaseVersion = $release.releaseVersion
    $expectedReleaseVersion = "$version-ah$($release.revision)"
    $cargo = Get-Content -Raw -LiteralPath src-tauri/Cargo.toml
    $crateVersion = [regex]::Match($cargo, '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
    if ($version -notmatch '^\d+\.\d+\.\d+$' -or $package.version -ne $version -or $crateVersion -ne $version -or
        $release.baseVersion -ne $version -or $release.revision -notmatch '^\d+$' -or [int]$release.revision -lt 1 -or
        $release.label -ne "AutoHi.$($release.revision)" -or $releaseVersion -ne $expectedReleaseVersion -or
        $release.tag -ne "autohi-v$releaseVersion") {
        throw 'Match the x.y.z version in package.json, Cargo.toml and tauri.conf.json.'
    }
    if ($config.productName -ne 'CC Switch AutoHi' -or $config.identifier -ne 'io.github.baituoo.cc-switch-autohi' -or
        $config.bundle.createUpdaterArtifacts -ne $false -or $config.plugins.updater.endpoints) {
        throw 'Check the AutoHi app identity and disable upstream updater settings.'
    }

    if (-not $SkipBuild) {
        # Pass the separator directly to Tauri so Cargo receives --locked.
        $oldRoot = $env:AUTOHI_PROJECT_ROOT
        try {
            $env:AUTOHI_PROJECT_ROOT = $root
            & "$root/node_modules/.bin/tauri.cmd" build --bundles msi --ci '--' '--locked'
            if ($LASTEXITCODE -ne 0) { throw 'Tauri build failed.' }
        } finally {
            $env:AUTOHI_PROJECT_ROOT = $oldRoot
        }
    }

    # Target the exact version. A developer checkout may also contain upstream builds.
    $target = Join-Path $root 'src-tauri/target/release'
    $exe = Get-Item -LiteralPath (Join-Path $target 'cc-switch.exe')
    $msi = Get-Item -LiteralPath (Join-Path $target "bundle/msi/CC Switch AutoHi_${version}_x64_en-US.msi")
    if ($exe.VersionInfo.ProductVersion -ne $version -or $exe.VersionInfo.ProductName -ne $config.productName) {
        throw 'Unexpected executable metadata. Rebuild AutoHi before packaging.'
    }

    $installer = New-Object -ComObject WindowsInstaller.Installer
    $db = $installer.OpenDatabase($msi.FullName, 0)
    $view = $db.OpenView('SELECT * FROM `Property`')
    $view.Execute()
    $properties = @{}
    while ($row = $view.Fetch()) { $properties[$row.StringData(1)] = $row.StringData(2) }
    $view.Close()
    if ($properties.ProductName -ne $config.productName -or $properties.ProductVersion -ne $version -or
        $properties.REBOOT -ne 'ReallySuppress' -or
        $properties.UpgradeCode -ne "{$($config.bundle.windows.wix.upgradeCode)}" -or
        $properties.UpgradeCode -eq '{55F90CA4-617A-5350-A7CF-F6F24252866B}') {
        throw 'Unexpected MSI identity, version, upgrade code or reboot policy.'
    }
    # AutoHi revisions share a three-part MSI version. Check the generated
    # upgrade rule, including the same-version case, before publishing files.
    if ([int]$release.revision -gt 1) {
        $view = $db.OpenView('SELECT `UpgradeCode`, `VersionMin`, `VersionMax`, `Attributes`, `ActionProperty` FROM `Upgrade`')
        $view.Execute()
        $upgradeFound = $false
        $baseVersion = [version]$version
        # Windows Installer Upgrade table attribute bits.
        $onlyDetect = 0x002
        $minInclusive = 0x100
        $maxInclusive = 0x200
        while ($row = $view.Fetch()) {
            if ($row.StringData(1) -ne $properties.UpgradeCode -or
                $row.StringData(5) -ne 'WIX_UPGRADE_DETECTED') { continue }
            $min = $row.StringData(2)
            $max = $row.StringData(3)
            $flags = $row.IntegerData(4)
            if ($flags -band $onlyDetect) { continue }
            if ($min -and $min -ne '0' -and ([version]$min -gt $baseVersion -or
                ([version]$min -eq $baseVersion -and !($flags -band $minInclusive)))) { continue }
            if ($max -and ([version]$max -lt $baseVersion -or
                ([version]$max -eq $baseVersion -and !($flags -band $maxInclusive)))) { continue }
            $upgradeFound = $true
        }
        $view.Close()
        if (-not $upgradeFound -or $properties.REINSTALLMODE -cnotmatch 'a') {
            throw 'The MSI must replace an earlier AutoHi revision with the same base version.'
        }
    }
    $view = $db.OpenView('SELECT `FileName` FROM `File`')
    $view.Execute()
    $installed = while ($row = $view.Fetch()) { ($row.StringData(1) -split '\|')[-1] }
    $view.Close()
    foreach ($name in 'cc-switch.exe', 'LICENSE.txt', 'README.md', 'NOTICE.md') {
        if ($name -notin $installed) { throw "Missing MSI file: $name" }
    }

    $out = New-Item -ItemType Directory -Force -Path "release/$releaseVersion"
    $stem = "CC-Switch-AutoHi-$releaseVersion-windows-x64"
    $setup = Join-Path $out.FullName "$stem.msi"
    $zip = Join-Path $out.FullName "$stem-portable.zip"
    Copy-Item -LiteralPath $msi.FullName -Destination $setup -Force

    # Explicit allowlist. Never include a local profile or an entire build folder.
    $files = @($exe.FullName, 'LICENSE', 'README.md', 'NOTICE.md')
    Compress-Archive -LiteralPath $files -DestinationPath $zip -Force
    $archive = [IO.Compression.ZipFile]::Open($zip, 'Update')
    try {
        $marker = [IO.StreamWriter]::new($archive.CreateEntry('portable.ini').Open())
        try { $marker.WriteLine('portable=true') } finally { $marker.Dispose() }
    } finally {
        $archive.Dispose()
    }
    Get-FileHash -Algorithm SHA256 -LiteralPath $setup, $zip |
        ForEach-Object { '{0}  {1}' -f $_.Hash.ToLowerInvariant(), [IO.Path]::GetFileName($_.Path) } |
        Set-Content -Encoding ascii -LiteralPath (Join-Path $out.FullName 'SHA256SUMS.txt')
    Write-Host "AutoHi $releaseVersion artifacts ready in $($out.FullName)"
} finally {
    Pop-Location
}
