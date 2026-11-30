# Uses only this project's pinned pnpm. Does not install globally or change shims.
$ErrorActionPreference = 'Stop'
$projectManifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'package.json') -Raw | ConvertFrom-Json
$projectPnpm = $projectManifest.packageManager
if ($projectPnpm -notmatch '^pnpm@\d+\.\d+\.\d+$') { throw 'Expected an exact pnpm version in package.json.' }
# Bootstrap outside the project: npm does not understand pnpm's onFail=download
# runtime pin. pnpm then enters this project and installs its private Node runtime.
Push-Location -LiteralPath ([System.IO.Path]::GetTempPath())
try {
    & npx.cmd --yes $projectPnpm --dir $PSScriptRoot @args
    $projectExitCode = $LASTEXITCODE
} finally {
    Pop-Location
}
exit $projectExitCode
