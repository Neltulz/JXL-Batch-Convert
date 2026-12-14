import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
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
if (!installation)
  throw new Error('Visual Studio C++ build tools are required to build the JPEG XR decoder.');
mkdirSync(join(root, 'bin'), { recursive: true });
const work = mkdtempSync(join(tmpdir(), 'jxl-native-'));
try {
  const command = `"${join(installation, 'VC/Auxiliary/Build/vcvars64.bat')}" && cl.exe /nologo /std:c++17 /O2 /EHsc /MT "${join(root, 'native/jxr-decode.cpp')}" /Fe:"${join(root, 'bin/jxr-decode.exe')}" /link windowscodecs.lib ole32.lib`;
  execFileSync('cmd.exe', ['/d', '/s', '/c', `"${command}"`], {
    cwd: work,
    stdio: 'inherit',
    windowsHide: true,
    windowsVerbatimArguments: true
  });
  const previewCommand = `"${join(installation, 'VC/Auxiliary/Build/vcvars64.bat')}" && cl.exe /nologo /std:c++17 /O2 /EHsc /MT "${join(root, 'native/jxr-preview.cpp')}" /Fe:"${join(root, 'bin/jxr-preview.exe')}" /link windowscodecs.lib ole32.lib`;
  execFileSync('cmd.exe', ['/d', '/s', '/c', `"${previewCommand}"`], {
    cwd: work, stdio: 'inherit', windowsHide: true, windowsVerbatimArguments: true
  });
  const removalCommand = `"${join(installation, 'VC/Auxiliary/Build/vcvars64.bat')}" && cl.exe /nologo /std:c++17 /O2 /EHsc /MT "${join(root, 'native/remove-original.cpp')}" /Fe:"${join(root, 'bin/remove-original.exe')}"`;
  execFileSync('cmd.exe', ['/d', '/s', '/c', `"${removalCommand}"`], {
    cwd: work,
    stdio: 'inherit',
    windowsHide: true,
    windowsVerbatimArguments: true
  });
  const recyclePolicyTest = join(work, 'recycle-policy-test.exe');
  const recyclePolicyCommand = `"${join(installation, 'VC/Auxiliary/Build/vcvars64.bat')}" && cl.exe /nologo /std:c++17 /O2 /EHsc /MT "${join(root, 'native/tests/recycle-policy.cpp')}" /Fe:"${recyclePolicyTest}"`;
  execFileSync('cmd.exe', ['/d', '/s', '/c', `"${recyclePolicyCommand}"`], {
    cwd: work,
    stdio: 'inherit',
    windowsHide: true,
    windowsVerbatimArguments: true
  });
  execFileSync(recyclePolicyTest, [], { stdio: 'inherit', windowsHide: true });
  const tempRemovalCommand = `"${join(installation, 'VC/Auxiliary/Build/vcvars64.bat')}" && cl.exe /nologo /std:c++17 /O2 /EHsc /MT "${join(root, 'native/remove-owned-temp.cpp')}" /Fe:"${join(root, 'bin/remove-owned-temp.exe')}"`;
  execFileSync('cmd.exe', ['/d', '/s', '/c', `"${tempRemovalCommand}"`], {
    cwd: work,
    stdio: 'inherit',
    windowsHide: true,
    windowsVerbatimArguments: true
  });
} finally {
  if (dirname(work) !== tmpdir()) throw new Error('Invalid native build temporary directory.');
  rmSync(work, { recursive: true, force: true });
}
