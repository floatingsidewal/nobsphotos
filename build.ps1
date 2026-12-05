# Builds dist\nbp.exe (one self-contained file). Run from the repo root:
#   pwsh ./build.ps1               builds for this machine (x64 or ARM64)
#   pwsh ./build.ps1 -Arch arm64   cross-builds for Windows on ARM from an x64 PC
#                                  (needs the VS "MSVC ARM64 build tools" component)
param([ValidateSet('', 'x64', 'arm64')][string]$Arch = '')
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH" }
$triple = @{ x64 = 'x86_64-pc-windows-msvc'; arm64 = 'aarch64-pc-windows-msvc' }[$Arch]
if ($triple) {
    rustup target add $triple | Out-Null
    cargo build --release --target $triple
    $out = "target\$triple\release\nbp.exe"
} else {
    cargo build --release
    $out = 'target\release\nbp.exe'
}
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item $out dist\nbp.exe -Force
$mb = (Get-Item dist\nbp.exe).Length / 1MB
Write-Host ("dist\nbp.exe ({0:N1} MB)" -f $mb)
