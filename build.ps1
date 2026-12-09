# Build Rustagon trên Windows: .\build.ps1
# Yêu cầu: Rust (https://rustup.rs, toolchain MSVC) + Visual Studio Build Tools (C++).
# Tuỳ chọn: NSIS (winget install NSIS.NSIS) để đóng gói bộ cài.

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

cargo test --lib
cargo build --release

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
New-Item -ItemType Directory -Force dist | Out-Null

# Bản portable
$p = "dist\Rustagon-$version-portable"
New-Item -ItemType Directory -Force "$p\www" | Out-Null
Copy-Item target\release\rustagon.exe, target\release\rgn.exe, README.md $p -Force
Compress-Archive -Path "$p\*" -DestinationPath "$p.zip" -Force
Write-Host "✔ $p.zip"

# Bộ cài
$nsis = Get-Command makensis -ErrorAction SilentlyContinue
if (-not $nsis -and (Test-Path "C:\Program Files (x86)\NSIS\makensis.exe")) { $nsis = "C:\Program Files (x86)\NSIS\makensis.exe" }
if ($nsis) {
    & $nsis "/DVERSION=$version" installer\rustagon.nsi
    Write-Host "✔ dist\Rustagon-Setup-$version.exe"
} else {
    Write-Host "Bỏ qua bộ cài: chưa có NSIS (winget install NSIS.NSIS)"
}
