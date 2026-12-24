param(
    [string]$SunbirdRepo = $env:SUNBIRD_REPO,
    [switch]$Install
)

$ErrorActionPreference = "Stop"

if (-not $SunbirdRepo -or -not (Test-Path $SunbirdRepo)) {
    throw "Set -SunbirdRepo or `$env:SUNBIRD_REPO to your Sunbird checkout path."
}

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$pluginSrc = Join-Path $repoRoot "plugin\orca-control"
$dest = Join-Path $SunbirdRepo "plugins\orca-control"

Write-Host "Copying plugin source to $dest"
if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
Copy-Item -Recurse -Force $pluginSrc $dest

Push-Location $SunbirdRepo
try {
    Write-Host "Building orca-control WASM component..."
    & cargo run -p plugin-pack -- --dev orca-control
    if ($LASTEXITCODE -ne 0) { throw "plugin-pack failed with exit code $LASTEXITCODE" }
    if ($Install) {
        $localAppData = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { Join-Path $env:USERPROFILE "AppData\Local" }
        $pluginDir = Join-Path $localAppData "discord-phoenix\sunbird\plugins"
        New-Item -ItemType Directory -Force -Path $pluginDir | Out-Null
        $built = Get-ChildItem -Path $SunbirdRepo -Filter "orca-control.wasm" -Recurse | Select-Object -First 1
        if (-not $built) { throw "Could not locate built orca-control.wasm" }
        Copy-Item -Force $built.FullName (Join-Path $pluginDir "orca-control.wasm")
        Write-Host "Installed to $(Join-Path $pluginDir 'orca-control.wasm')" -ForegroundColor Green
    }
} finally {
    Pop-Location
}
