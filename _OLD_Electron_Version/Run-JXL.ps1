[CmdletBinding()]
param(
    # Validate this checkout without opening Electron.
    [switch]$Check
)

$ErrorActionPreference = 'Stop'
$projectDirectory = Join-Path $PSScriptRoot 'app'
$projectWrapper = Join-Path $projectDirectory 'pnpm.ps1'

try {
    if (-not (Test-Path -LiteralPath $projectWrapper -PathType Leaf)) {
        throw 'The app folder is missing. Keep this launcher beside the app folder.'
    }
    if (-not (Get-Command npx.cmd -ErrorAction SilentlyContinue)) {
        throw 'Node.js with npm/npx is required. Install Node.js 22.12 or newer, then run this launcher again.'
    }
    if (-not (Test-Path -LiteralPath (Join-Path $projectDirectory 'node_modules/.bin/electron-vite.cmd') -PathType Leaf)) {
        throw 'Dependencies are missing. From this folder, run: .\app\pnpm.ps1 install --frozen-lockfile'
    }
    if (-not (Test-Path -LiteralPath (Join-Path $projectDirectory 'node_modules/electron/dist/electron.exe') -PathType Leaf)) {
        throw 'Electron is missing. From this folder, run: .\app\pnpm.ps1 exec node node_modules/electron/install.js'
    }
    $missingTools = @('cjxl.exe', 'djxl.exe', 'avifdec.exe', 'jxlinfo.exe', 'imagemagick/magick.exe') | Where-Object {
        -not (Test-Path -LiteralPath (Join-Path $projectDirectory "bin/$_") -PathType Leaf)
    }
    if ($missingTools) {
        Write-Warning 'Some image tools are missing. Install them with: .\app\pnpm.ps1 tools:install'
    }
    if ($Check) {
        Write-Host 'Launcher check passed. Project-local pnpm wrapper, dependencies and Electron are available. No GUI launched.'
        exit 0
    }

    Write-Host 'Starting JXL Batch Convert with the project-local pnpm version...'
    Write-Host 'This terminal runs the development server with hot reload. Press Ctrl+C to stop it.'
    & $projectWrapper dev
    exit $LASTEXITCODE
} catch {
    Write-Host "Could not start JXL Batch Convert: $($_.Exception.Message)" -ForegroundColor Red
    exit 1
}
