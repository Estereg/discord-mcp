param(
    [string]$SunbirdRepo = $env:SUNBIRD_REPO,
    [switch]$Install
)

$ErrorActionPreference = "Stop"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$localSunbird = Join-Path $repoRoot "sunbird-repo"
$siblingFork = Join-Path (Split-Path $repoRoot -Parent) "sunbird"
$siblingSunbird = Join-Path (Split-Path $repoRoot -Parent) "sunbird-orca\sunbird-repo"
if (-not $SunbirdRepo -and (Test-Path $localSunbird)) {
    $SunbirdRepo = $localSunbird
}
if (-not $SunbirdRepo -and (Test-Path $siblingFork)) {
    $SunbirdRepo = $siblingFork
}
if (-not $SunbirdRepo -and (Test-Path $siblingSunbird)) {
    $SunbirdRepo = $siblingSunbird
}
if (-not $SunbirdRepo -or -not (Test-Path $SunbirdRepo)) {
    throw "Set -SunbirdRepo or `$env:SUNBIRD_REPO to your Sunbird checkout (official https://github.com/sunbird-tools/sunbird or enhanced fork https://github.com/Estereg/sunbird)."
}
$pluginDir = Join-Path $repoRoot "plugin\discord-mcp"
$distDir = Join-Path $repoRoot "dist"

New-Item -ItemType Directory -Force -Path $distDir | Out-Null

$workspacePluginDir = Join-Path $SunbirdRepo "plugins\discord-mcp"
$pluginsCargoToml = Join-Path $SunbirdRepo "plugins\Cargo.toml"
$pluginsCargoLock = Join-Path $SunbirdRepo "plugins\Cargo.lock"
$createdPluginDir = -not (Test-Path $workspacePluginDir)
$backupToml = $null
$backupLock = $null

$workspaceSrcDir = Join-Path $workspacePluginDir "src"
if (Test-Path $workspaceSrcDir) {
    Remove-Item -Recurse -Force $workspaceSrcDir
}
New-Item -ItemType Directory -Force -Path $workspaceSrcDir | Out-Null
Copy-Item -Force (Join-Path $pluginDir "Cargo.toml") (Join-Path $workspacePluginDir "Cargo.toml")
Copy-Item -Recurse -Force (Join-Path $pluginDir "src\*") $workspaceSrcDir
# A plugin only loads on a Sunbird that has every function it imports.
if (Select-String -Quiet -SimpleMatch "start-call:" (Join-Path $SunbirdRepo "wit\discord.wit")) {
    $manifest = Join-Path $workspacePluginDir "Cargo.toml"
    $manifestText = (Get-Content -Raw -Encoding UTF8 $manifest) -replace '(?m)^default = \[\]', 'default = ["dm-calls"]'
    [System.IO.File]::WriteAllText($manifest, $manifestText, (New-Object System.Text.UTF8Encoding($false)))
    Write-Host "DM calls: on, this Sunbird has start-call"
} else {
    Write-Host "DM calls: off, this Sunbird has no start-call"
}

Write-Host "Building discord-mcp WASM component..."
Push-Location $SunbirdRepo
try {
    if (Test-Path $pluginsCargoToml) {
        $tomlText = Get-Content -Raw -Encoding UTF8 $pluginsCargoToml
        if ($tomlText -notmatch '"discord-mcp"') {
            $backupToml = $tomlText
            if (Test-Path $pluginsCargoLock) {
                $backupLock = [System.IO.File]::ReadAllBytes($pluginsCargoLock)
            }
            $updatedToml = [regex]::Replace($tomlText, '(members\s*=\s*\[\s*\r?\n)', "`$1  `"discord-mcp`",`n", 1)
            [System.IO.File]::WriteAllText($pluginsCargoToml, $updatedToml, (New-Object System.Text.UTF8Encoding($false)))
        }
    }
    & cargo run --release -p plugin-pack -- plugins/discord-mcp --out $distDir
    if ($LASTEXITCODE -ne 0) { throw "plugin-pack failed with exit code $LASTEXITCODE" }
} finally {
    Pop-Location
    if ($null -ne $backupToml) {
        [System.IO.File]::WriteAllText($pluginsCargoToml, $backupToml, (New-Object System.Text.UTF8Encoding($false)))
    }
    if ($null -ne $backupLock) {
        [System.IO.File]::WriteAllBytes($pluginsCargoLock, $backupLock)
    }
    if ($createdPluginDir -and (Test-Path $workspacePluginDir)) {
        Remove-Item -Recurse -Force $workspacePluginDir
    }
}

$builtWasm = Join-Path $distDir "discord-mcp.wasm"
if (-not (Test-Path $builtWasm)) {
    throw "Could not locate built $builtWasm"
}

if ($Install) {
    if ($env:PHOENIX_HOME) {
        $pluginOutDir = Join-Path $env:PHOENIX_HOME "plugins"
    } elseif ($env:LIBDISCORD_DATA_DIR) {
        $pluginOutDir = Join-Path $env:LIBDISCORD_DATA_DIR "sunbird\plugins"
    } else {
        $localAppData = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { Join-Path $env:USERPROFILE "AppData\Local" }
        $pluginOutDir = Join-Path $localAppData "DiscordPhoenix\sunbird\plugins"
    }
    New-Item -ItemType Directory -Force -Path $pluginOutDir | Out-Null
    $dest = Join-Path $pluginOutDir "discord-mcp.wasm"
    Copy-Item -Force $builtWasm $dest
    Write-Host "Installed to $dest" -ForegroundColor Green
}
