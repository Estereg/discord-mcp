param(
    [string]$SunbirdRepo = $env:SUNBIRD_REPO,
    [switch]$Install
)

$ErrorActionPreference = "Stop"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$siblingSunbird = Join-Path (Split-Path $repoRoot -Parent) "sunbird-orca\sunbird-repo"
if (-not $SunbirdRepo -and (Test-Path $siblingSunbird)) {
    $SunbirdRepo = $siblingSunbird
}
if (-not $SunbirdRepo -or -not (Test-Path $SunbirdRepo)) {
    throw "Set -SunbirdRepo or `$env:SUNBIRD_REPO to your Sunbird checkout path."
}
$pluginDir = Join-Path $repoRoot "plugin\discord-mcp"
$distDir = Join-Path $repoRoot "dist"

New-Item -ItemType Directory -Force -Path $distDir | Out-Null

$workspacePluginDir = Join-Path $SunbirdRepo "plugins\discord-mcp"
New-Item -ItemType Directory -Force -Path (Join-Path $workspacePluginDir "src") | Out-Null
Copy-Item -Force (Join-Path $pluginDir "Cargo.toml") (Join-Path $workspacePluginDir "Cargo.toml")
Copy-Item -Recurse -Force (Join-Path $pluginDir "src\*") (Join-Path $workspacePluginDir "src")

Write-Host "Building discord-mcp WASM component..."
Push-Location $SunbirdRepo
try {
    & cargo run --release -p plugin-pack -- plugins/discord-mcp --out $distDir
    if ($LASTEXITCODE -ne 0) { throw "plugin-pack failed with exit code $LASTEXITCODE" }
} finally {
    Pop-Location
}

$builtWasm = Join-Path $distDir "discord-mcp.wasm"
if (-not (Test-Path $builtWasm)) {
    throw "Could not locate built $builtWasm"
}

if ($Install) {
    $localAppData = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { Join-Path $env:USERPROFILE "AppData\Local" }
    $pluginOutDir = Join-Path $localAppData "discord-phoenix\sunbird\plugins"
    New-Item -ItemType Directory -Force -Path $pluginOutDir | Out-Null
    $dest = Join-Path $pluginOutDir "discord-mcp.wasm"
    Copy-Item -Force $builtWasm $dest
    Write-Host "Installed to $dest" -ForegroundColor Green
}
