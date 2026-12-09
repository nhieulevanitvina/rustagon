# Build Rustagon on Windows:  .\build.ps1
# Requires: Rust (https://rustup.rs, MSVC toolchain) + Visual Studio Build Tools (C++ workload).
# Optional: NSIS (winget install NSIS.NSIS) to build the installer.

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

cargo test --lib --release
cargo build --release

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
New-Item -ItemType Directory -Force dist | Out-Null

# Portable zip
$p = "dist\Rustagon-$version-portable"
New-Item -ItemType Directory -Force "$p\www" | Out-Null
Copy-Item target\release\rustagon.exe, target\release\rgn.exe, README.md $p -Force
Compress-Archive -Path "$p\*" -DestinationPath "$p.zip" -Force
Write-Host "OK: $p.zip"

# Installer
$nsis = Get-Command makensis -ErrorAction SilentlyContinue
if (-not $nsis -and (Test-Path "C:\Program Files (x86)\NSIS\makensis.exe")) { $nsis = "C:\Program Files (x86)\NSIS\makensis.exe" }
if ($nsis) {
    & $nsis "/INPUTCHARSET" "UTF8" "/DVERSION=$version" installer\rustagon.nsi
    if ($LASTEXITCODE -ne 0) { throw "makensis failed" }
    Write-Host "OK: dist\Rustagon-Setup-$version.exe"
} else {
    Write-Host "Skipping installer: NSIS not found (winget install NSIS.NSIS)"
}
