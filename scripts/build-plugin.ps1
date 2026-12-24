param(
    [string]$SunbirdRepo = $env:SUNBIRD_REPO,
    [switch]$Install
)

$ErrorActionPreference = "Stop"

if (-not $SunbirdRepo -or -not (Test-Path $SunbirdRepo)) {
    throw "Set -SunbirdRepo or `$env:SUNBIRD_REPO to your Sunbird checkout path."
}

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$pluginDir = Join-Path $repoRoot "plugin\orca-control"
$distDir = Join-Path $repoRoot "dist"
$manifestPath = Join-Path $SunbirdRepo "Cargo.toml"

New-Item -ItemType Directory -Force -Path $distDir | Out-Null

Write-Host "Building orca-control WASM component..."
& cargo run --manifest-path $manifestPath -p plugin-pack -- $pluginDir --out $distDir
if ($LASTEXITCODE -ne 0) { throw "plugin-pack failed with exit code $LASTEXITCODE" }

$builtWasm = Join-Path $distDir "orca-control.wasm"
if (-not (Test-Path $builtWasm)) {
    throw "Could not locate built $builtWasm"
}

if ($Install) {
    $localAppData = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { Join-Path $env:USERPROFILE "AppData\Local" }
    $pluginOutDir = Join-Path $localAppData "discord-phoenix\sunbird\plugins"
    New-Item -ItemType Directory -Force -Path $pluginOutDir | Out-Null
    $dest = Join-Path $pluginOutDir "orca-control.wasm"
    Copy-Item -Force $builtWasm $dest
    Write-Host "Installed to $dest" -ForegroundColor Green
}
