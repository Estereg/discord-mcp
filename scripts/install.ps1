# Windows installer for discord-mcp (pure Rust)
$ErrorActionPreference = "Stop"

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$HostCrate = Join-Path $RepoRoot "crates\discord-mcp-host"
$BinDir = Join-Path $env:USERPROFILE ".local\bin"
$ExeTarget = Join-Path $BinDir "discord-mcp.exe"

Write-Host "Building discord-mcp (Rust release)..." -ForegroundColor Cyan
Push-Location $HostCrate
try {
    cargo build --release --locked
} finally {
    Pop-Location
}

New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
Copy-Item -Force (Join-Path $HostCrate "target\release\discord-mcp.exe") $ExeTarget

$CurrentPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($CurrentPath -notlike "*$BinDir*") {
    [Environment]::SetEnvironmentVariable("Path", "$CurrentPath;$BinDir", "User")
    Write-Host "Added $BinDir to user PATH. Restart your terminal to use 'discord-mcp' globally." -ForegroundColor Yellow
}

Write-Host "Installed: $ExeTarget" -ForegroundColor Green
Write-Host "Run 'discord-mcp bridge' to start the localhost bridge, or 'discord-mcp mcp' in your MCP client." -ForegroundColor Green
