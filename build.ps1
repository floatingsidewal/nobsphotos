# Builds dist\nbp.exe (one self-contained file). Run from the repo root: pwsh ./build.ps1
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH" }
cargo build --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\release\nbp.exe dist\nbp.exe -Force
$mb = (Get-Item dist\nbp.exe).Length / 1MB
Write-Host ("dist\nbp.exe ({0:N1} MB)" -f $mb)
