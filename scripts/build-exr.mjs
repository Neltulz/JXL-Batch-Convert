import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, copyFileSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const vcpkg = join(root, '.native-vcpkg');
// Keep downloaded archives and binary caches in this checkout, not the user profile.
process.env.VCPKG_DOWNLOADS = join(root, '.vcpkg-downloads');
process.env.VCPKG_DEFAULT_BINARY_CACHE = join(root, '.vcpkg-cache');
mkdirSync(process.env.VCPKG_DOWNLOADS, { recursive: true });
mkdirSync(process.env.VCPKG_DEFAULT_BINARY_CACHE, { recursive: true });
const baseline = 'a883d1219da1209e38c5bec577673ae309788a89';
const run = (command, args, options = {}) =>
  execFileSync(command, args, { cwd: root, stdio: 'inherit', windowsHide: true, ...options });
if (!existsSync(join(vcpkg, '.git'))) run('git', ['init', vcpkg]);
let actual;
try {
  actual = execFileSync('git', ['-C', vcpkg, 'rev-parse', '--verify', 'HEAD'], {
    encoding: 'utf8',
    windowsHide: true,
    stdio: ['ignore', 'pipe', 'ignore']
  }).trim();
} catch {
  // A previous fetch or checkout can be interrupted after git init. Git's
  // ordinary checkout refuses to overwrite conflicting local files.
  run('git', [
    '-C',
    vcpkg,
    'fetch',
    '--depth',
    '1',
    'https://github.com/microsoft/vcpkg.git',
    baseline
  ]);
  run('git', ['-C', vcpkg, 'checkout', '--detach', 'FETCH_HEAD']);
  actual = execFileSync('git', ['-C', vcpkg, 'rev-parse', 'HEAD'], {
    encoding: 'utf8',
    windowsHide: true
  }).trim();
}
if (actual !== baseline)
  throw new Error('The local vcpkg checkout does not match the pinned baseline.');
const modified = execFileSync(
  'git',
  ['-C', vcpkg, 'status', '--porcelain', '--untracked-files=normal'],
  {
    encoding: 'utf8',
    windowsHide: true
  }
).trim();
if (modified) throw new Error('The pinned vcpkg checkout contains modified or untracked files.');
if (!existsSync(join(vcpkg, 'vcpkg.exe')))
  run('cmd.exe', ['/d', '/c', join(vcpkg, 'bootstrap-vcpkg.bat'), '-disableMetrics']);
run(join(vcpkg, 'vcpkg.exe'), ['install', '--triplet', 'x64-windows-static']);
const vswhere = join(
  process.env['ProgramFiles(x86)'],
  'Microsoft Visual Studio/Installer/vswhere.exe'
);
const installation = execFileSync(
  vswhere,
  [
    '-latest',
    '-products',
    '*',
    '-requires',
    'Microsoft.VisualStudio.Component.VC.Tools.x86.x64',
    '-property',
    'installationPath'
  ],
  { encoding: 'utf8', windowsHide: true }
).trim();
const cmake = join(
  installation,
  'Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin/cmake.exe'
);
if (!existsSync(cmake))
  throw new Error('Visual Studio CMake and C++ build tools are required for OpenEXR.');
const build = join(root, '.exr-build');
run(cmake, [
  '-S',
  'native',
  '-B',
  build,
  '-A',
  'x64',
  `-DCMAKE_PREFIX_PATH=${join(root, 'vcpkg_installed/x64-windows-static')}`
]);
run(cmake, ['--build', build, '--config', 'Release']);
mkdirSync(join(root, 'bin', 'openexr-licenses'), { recursive: true });
copyFileSync(join(build, 'Release/exr-alpha.exe'), join(root, 'bin/exr-alpha.exe'));
const oiioSource = join(root, 'vcpkg_installed/x64-windows-static/tools/openimageio/oiiotool.exe');
const oiioDestination = join(root, 'bin/oiiotool.exe');
// An unchanged tool may be serving preview workers while the native helper builds.
if (!existsSync(oiioDestination) || !readFileSync(oiioSource).equals(readFileSync(oiioDestination)))
  copyFileSync(oiioSource, oiioDestination);
mkdirSync(join(root, 'bin', 'openimageio-licenses'), { recursive: true });
for (const dependency of [
  'openimageio',
  'opencolorio',
  'fmt',
  'libjpeg-turbo',
  'libpng',
  'tiff',
  'zlib',
  'liblzma',
  'bzip2',
  'minizip-ng',
  'expat',
  'yaml-cpp',
  'pystring',
  'robin-map'
])
  copyFileSync(
    join(root, 'vcpkg_installed/x64-windows-static/share', dependency, 'copyright'),
    join(root, 'bin/openimageio-licenses', `${dependency}.txt`)
  );
for (const dependency of [
  'openexr',
  'imath',
  'libdeflate',
  'openjph',
  'zstd',
  'libjxl',
  'brotli',
  'highway',
  'lcms'
])
  copyFileSync(
    join(root, 'vcpkg_installed/x64-windows-static/share', dependency, 'copyright'),
    join(root, 'bin/openexr-licenses', `${dependency}.txt`)
  );
