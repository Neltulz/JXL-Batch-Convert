param([switch]$Check)

$ErrorActionPreference = 'Stop'
$projectDir = $PSScriptRoot

foreach ($command in @('node', 'cargo')) {
    if (-not (Get-Command $command -ErrorAction SilentlyContinue)) {
        Write-Error "Required command '$command' was not found in PATH. Install the Tauri development prerequisites."
        exit 1
    }
}

if (-not (Test-Path -LiteralPath (Join-Path $projectDir 'node_modules\@tauri-apps\cli\tauri.js'))) {
    Write-Error 'JavaScript dependencies are missing. Run npm ci in the project folder first.'
    exit 1
}
if (-not (Test-Path -LiteralPath (Join-Path $projectDir 'bin\cjxl.exe'))) {
    Write-Error 'Bundled image tools are missing. Run npm run tools:install in the project folder first.'
    exit 1
}

if ($Check) {
    Write-Host 'Tauri development launcher prerequisites are present.'
    exit 0
}

# Refuse an already-running server: Tauri could otherwise connect to an older
# checkout on the same dev URL. Vite itself also uses strictPort.
$probe = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 1420)
try { $probe.Start() }
catch { throw 'Port 1420 is already in use. Close the other development server and try again.' }
finally { $probe.Stop() }
$version = (Get-Content -LiteralPath (Join-Path $projectDir 'package.json') -Raw | ConvertFrom-Json).version
Write-Host "Starting JXL Batch Convert $version from $projectDir"

Push-Location -LiteralPath $projectDir
try {
    & node (Join-Path $projectDir 'scripts\tauri.mjs') dev
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
