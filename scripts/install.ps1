param(
    [string]$Version = "latest",
    [switch]$FromSource,
    [switch]$Uninstall
)

$ErrorActionPreference = "Stop"

$Repo = if ($env:DISCORD_MCP_REPO) { $env:DISCORD_MCP_REPO } else { "Estereg/discord-mcp" }
$BinDir = Join-Path $env:USERPROFILE ".local\bin"
$ExeTarget = Join-Path $BinDir "discord-mcp.exe"

if ($Uninstall) {
    if (Test-Path $ExeTarget) {
        Remove-Item -Force $ExeTarget
        Write-Host "Removed: $ExeTarget" -ForegroundColor Green
    } else {
        Write-Host "No binary found at $ExeTarget" -ForegroundColor Yellow
    }
    Write-Host "Local configuration under %APPDATA%\sunbird-orca was preserved."
    exit 0
}

New-Item -ItemType Directory -Force -Path $BinDir | Out-Null

function Install-FromSource {
    $RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
    $HostCrate = Join-Path $RepoRoot "crates\discord-mcp-host"
    if (-not (Test-Path (Join-Path $HostCrate "Cargo.toml"))) {
        throw "Rust source directory not found at $HostCrate"
    }
    Write-Host "Building discord-mcp from source..." -ForegroundColor Cyan
    Push-Location $HostCrate
    try {
        cargo build --release --locked
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
    Copy-Item -Force (Join-Path $HostCrate "target\release\discord-mcp.exe") $ExeTarget
}

function Install-FromRelease {
    $BaseUrl = if ($Version -eq "latest") {
        "https://github.com/$Repo/releases/latest/download"
    } else {
        "https://github.com/$Repo/releases/download/$Version"
    }

    $TempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("discord-mcp-" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Force -Path $TempDir | Out-Null
    try {
        $ZipPath = Join-Path $TempDir "discord-mcp-windows-x86_64.zip"
        $SumsPath = Join-Path $TempDir "SHA256SUMS.txt"

        Write-Host "Downloading discord-mcp ($Version) for windows-x86_64..." -ForegroundColor Cyan
        Invoke-WebRequest -Uri "$BaseUrl/discord-mcp-windows-x86_64.zip" -OutFile $ZipPath
        Invoke-WebRequest -Uri "$BaseUrl/SHA256SUMS.txt" -OutFile $SumsPath

        $ExpectedLine = Get-Content $SumsPath | Where-Object { $_ -match "discord-mcp-windows-x86_64\.zip" } | Select-Object -First 1
        if (-not $ExpectedLine) {
            throw "SHA256SUMS.txt does not contain discord-mcp-windows-x86_64.zip"
        }
        $ExpectedHash = ($ExpectedLine -split "\s+")[0].ToLowerInvariant()
        $ActualHash = (Get-FileHash -Algorithm SHA256 -Path $ZipPath).Hash.ToLowerInvariant()
        if ($ActualHash -ne $ExpectedHash) {
            throw "SHA-256 mismatch for discord-mcp-windows-x86_64.zip"
        }

        Expand-Archive -Path $ZipPath -DestinationPath $TempDir -Force
        Copy-Item -Force (Join-Path $TempDir "discord-mcp.exe") $ExeTarget
    } finally {
        Remove-Item -Recurse -Force $TempDir -ErrorAction SilentlyContinue
    }
}

if ($FromSource) {
    Install-FromSource
} else {
    try {
        Install-FromRelease
    } catch {
        Write-Host "Prebuilt release download unavailable ($($_.Exception.Message)). Building from source..." -ForegroundColor Yellow
        Install-FromSource
    }
}

$CurrentPath = [Environment]::GetEnvironmentVariable("Path", "User")
$Entries = @()
if ($CurrentPath) {
    $Entries = $CurrentPath.Split(";", [System.StringSplitOptions]::RemoveEmptyEntries)
}
if ($Entries -notcontains $BinDir) {
    $NewPath = ($Entries + $BinDir) -join ";"
    [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
    Write-Host "Added $BinDir to user PATH. Restart your terminal to use 'discord-mcp' globally." -ForegroundColor Yellow
}

Write-Host "Installed: $ExeTarget" -ForegroundColor Green
& $ExeTarget --version
Write-Host "Run 'discord-mcp bridge' to start the localhost bridge, or 'discord-mcp mcp' in your MCP client." -ForegroundColor Green
