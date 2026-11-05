# Build the SatMasker (Rust) Windows app and installer in one step.
#
#     powershell -ExecutionPolicy Bypass -File packaging\build-windows.ps1
#     powershell -ExecutionPolicy Bypass -File packaging\build-windows.ps1 -NoInstaller
#
# 1. cargo build --release
# 2. stage everything the app needs in dist\SatMasker\
#      SatMasker.exe, satmasker-cli.exe, ONNX Runtime + DirectML DLLs,
#      Models\<default model>, licenses\
# 3. build installer\SatMasker-<version>-setup.exe with Inno Setup 6
#
# The version comes from Cargo.toml and the model from DEFAULT_MODEL_NAME in
# src\support.rs. Needs Rust, the Visual Studio C++ build tools and Inno
# Setup 6 (winget install JRSoftware.InnoSetup).
param([switch]$NoInstaller)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot          # the Rust folder
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$model = (Select-String -Path src\support.rs -Pattern 'DEFAULT_MODEL_NAME: &str = "([^"]+)"').Matches[0].Groups[1].Value
Write-Host "== SatMasker $version, model $model"

Write-Host "== cargo build --release"
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

# The model: Models\ in this repository, or (original project layout) one level up.
$modelSrc = @((Join-Path $root "Models\$model"), (Join-Path (Split-Path -Parent $root) "Models\$model")) |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $modelSrc) { throw "default model not found: put $model in Models\" }
foreach ($dll in 'onnxruntime.dll', 'DirectML.dll', 'onnxruntime_providers_shared.dll') {
    if (-not (Test-Path "runtime\$dll")) { throw "runtime\$dll is missing" }
}

Write-Host "== staging dist\SatMasker"
$stage = Join-Path $root 'dist\SatMasker'
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage, "$stage\Models", "$stage\licenses" | Out-Null
Copy-Item target\release\SatMasker.exe, target\release\satmasker-cli.exe $stage
Copy-Item runtime\onnxruntime.dll, runtime\DirectML.dll, runtime\onnxruntime_providers_shared.dll $stage
Copy-Item $modelSrc "$stage\Models\"
Copy-Item packaging\licenses\* "$stage\licenses\"
Copy-Item LICENSE "$stage\licenses\SatMasker-LICENSE.txt"

# Licenses of the Rust libraries compiled into the app.
$meta = cargo metadata --format-version 1 --locked | ConvertFrom-Json
$lines = @("Open-source Rust libraries used by SatMasker $version", "(name, version, license)", "")
$lines += $meta.packages | Where-Object { $_.name -ne 'satmasker' } | Sort-Object name, version |
    ForEach-Object { "{0} {1}  -  {2}" -f $_.name, $_.version, $(if ($_.license) { $_.license } else { 'see crate' }) }
$lines | Out-File -Encoding utf8 "$stage\licenses\THIRD-PARTY-RUST.txt"

$size = (Get-ChildItem -Recurse $stage | Measure-Object Length -Sum).Sum / 1MB
Write-Host ("== staged {0:N0} MB" -f $size)
if ($NoInstaller) { return }

$iscc = (Get-Command ISCC -ErrorAction SilentlyContinue).Source
if (-not $iscc) {
    $iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
              "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $iscc) { throw "Inno Setup 6 not found (winget install JRSoftware.InnoSetup), or use -NoInstaller" }

Write-Host "== building installer with $iscc"
# Antivirus scanning the freshly written setup.exe sometimes makes Inno
# Setup's final resource update fail ("EndUpdateResource failed (110)");
# a short pause and another attempt gets past it.
for ($attempt = 1; ; $attempt++) {
    & $iscc /Q "/DAppVersion=$version" packaging\SatMasker.iss
    if ($LASTEXITCODE -eq 0) { break }
    if ($attempt -ge 3) { throw "Inno Setup failed" }
    Write-Host "== installer step failed (attempt $attempt), retrying in 5 s"
    Start-Sleep -Seconds 5
}
Write-Host "== installer: $(Join-Path $root "installer\SatMasker-$version-setup.exe")"
