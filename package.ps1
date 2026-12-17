$ErrorActionPreference = "Continue"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$cargo = Get-Content (Join-Path $root "src-tauri\Cargo.toml") -Raw
if ($cargo -notmatch '(?m)^version\s*=\s*"([^"]+)"') { throw "Could not read version from Cargo.toml" }
$version = $Matches[1]
Push-Location (Join-Path $root "src-tauri")
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
} finally {
    Pop-Location
}
$dist = Join-Path $root "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$out = Join-Path $dist "archielauncher-setup-$version.exe"
Copy-Item (Join-Path $root "src-tauri\target\release\archie-launcher.exe") $out -Force
Write-Host "Built $out"
