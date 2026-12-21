# Run from PowerShell on Windows with Visual Studio C++ Build Tools and Windows SDK.
$ErrorActionPreference = 'Stop'
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'MSVC x64 tools required' }
$temp = [IO.DirectoryInfo]::new([IO.Path]::GetTempPath())
if ([IO.DriveInfo]::new($temp.Root.FullName).DriveType -ne 'Fixed') { throw 'Local temp required' }
for ($dir = $temp; $dir; $dir = $dir.Parent) {
    if ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Redirected temp rejected' }
}
$build = Join-Path $temp.FullName ("jxl-cf-build-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $build | Out-Null
Push-Location -LiteralPath $build
try {
    $dev = Join-Path $vs 'Common7\Tools\VsDevCmd.bat'
    $locator = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer"
    $source = Join-Path $PSScriptRoot 'provider.cpp'
    & cmd.exe /d /c "set `"PATH=$locator;%PATH%`" && call `"$dev`" -no_logo -arch=x64 && cl /nologo /std:c++17 /EHsc /W4 `"$source`" CldApi.lib Ole32.lib"
    if ($LASTEXITCODE) { throw 'Provider build failed' }
    & .\provider.exe
    if ($LASTEXITCODE) { throw 'Provider test failed' }
    $manifest = Join-Path $PSScriptRoot '..\..\src-tauri\Cargo.toml'
    $previous = $env:JXL_SYNTHETIC_PROVIDER
    try {
        $env:JXL_SYNTHETIC_PROVIDER = Join-Path $build 'provider.exe'
        & cargo test --manifest-path $manifest --lib -- --ignored --exact --nocapture --test-threads=1 windows_cloud::tests::synthetic_provider windows_cloud::batch_tests::online_png_converts_and_moves_once
        if ($LASTEXITCODE) { throw 'Rust cloud integration tests failed' }
    } finally {
        $env:JXL_SYNTHETIC_PROVIDER = $previous
    }
} finally {
    Pop-Location
    foreach ($file in 'provider.obj','provider.exe') {
        $path = Join-Path $build $file
        if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path }
    }
    [IO.Directory]::Delete($build)
}
