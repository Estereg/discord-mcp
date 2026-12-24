param(
    [switch]$ConfigureT3Code,
    [switch]$NoStart
)

$ErrorActionPreference = "Stop"

Write-Host "discord-mcp Windows installer" -ForegroundColor Cyan

# Check Node.js 22+
$node = Get-Command node -ErrorAction SilentlyContinue
if (-not $node) {
    throw "Node.js 22+ is required. Install it from https://nodejs.org/"
}
$nodeVersionRaw = (& node -v).Trim()
$nodeMajor = [int]($nodeVersionRaw -replace '^v(\d+).*$', '$1')
if ($nodeMajor -lt 22) {
    throw "Node.js 22+ is required (found $nodeVersionRaw)."
}
Write-Host "Node.js: $nodeVersionRaw"

# Resolve repo root
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path

# Create config dir & generate/protect Bearer token
$configDir = if ($env:SUNBIRD_ORCA_CONFIG_DIR) { $env:SUNBIRD_ORCA_CONFIG_DIR } else { Join-Path $env:APPDATA "sunbird-orca" }
New-Item -ItemType Directory -Force -Path $configDir | Out-Null

$tokenPath = Join-Path $configDir "bridge.token"
if (-not (Test-Path $tokenPath)) {
    $bytes = New-Object byte[] 32
    [System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
    $token = ($bytes | ForEach-Object { $_.ToString("x2") }) -join ""
    Set-Content -Path $tokenPath -Value $token -Encoding ASCII -NoNewline
    Add-Content -Path $tokenPath -Value "`n" -NoNewline
    Write-Host "Generated bridge token at $tokenPath"
} else {
    Write-Host "Using existing bridge token at $tokenPath"
}

# Restrict token ACL to current user
try {
    & icacls $tokenPath /inheritance:r /grant:r "$($env:USERNAME):(R,W)" | Out-Null
} catch {
    Write-Warning "Could not update ACL on $tokenPath automatically."
}

# Optional T3 Code MCP registration
if ($ConfigureT3Code) {
    $t3Dir = Join-Path $env:USERPROFILE ".t3\userdata"
    $t3Settings = Join-Path $t3Dir "settings.json"
    New-Item -ItemType Directory -Force -Path $t3Dir | Out-Null
    $settings = if (Test-Path $t3Settings) { Get-Content $t3Settings -Raw | ConvertFrom-Json } else { [pscustomobject]@{} }
    if (-not $settings.PSObject.Properties["mcpServers"]) {
        $settings | Add-Member -NotePropertyName "mcpServers" -NotePropertyValue ([pscustomobject]@{})
    }
    $mcpEntry = [pscustomobject]@{
        command = $node.Source
        args    = @(Join-Path $repoRoot "mcp\server.mjs")
    }
    if ($settings.mcpServers.PSObject.Properties["discord-mcp"]) {
        $settings.mcpServers."discord-mcp" = $mcpEntry
    } else {
        $settings.mcpServers | Add-Member -NotePropertyName "discord-mcp" -NotePropertyValue $mcpEntry
    }
    $settings | ConvertTo-Json -Depth 10 | Set-Content -Path $t3Settings -Encoding UTF8
    Write-Host "Registered discord-mcp in $t3Settings"
}

Write-Host ""
Write-Host "Next steps:" -ForegroundColor Green
Write-Host "1. Start the bridge:  node `"$repoRoot\bridge\server.mjs`""
Write-Host "2. Copy token from:   $tokenPath"
Write-Host "3. In Discord Phoenix -> Settings -> Sunbird -> Plugins -> orca-control, paste it into Bridge Token."
Write-Host "4. Optional CLI:      Add `"$repoRoot\bin`" to your PATH to run 'orca-discord'."
