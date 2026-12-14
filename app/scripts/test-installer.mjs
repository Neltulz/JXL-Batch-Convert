import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const compiler =
  process.env.INNO_SETUP_COMPILER ??
  join(process.env['ProgramFiles(x86)'], 'Inno Setup 6/ISCC.exe');
const work = mkdtempSync(join(tmpdir(), 'jxl-installer-test-'));
try {
  const { version } = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'));
  // Compile the real script too, including WMI/UAC/configuration integration.
  // Only the large payload is omitted. This binary is never executed.
  execFileSync(
    compiler,
    [
      '/Qp',
      '/DInstallerCompileTest',
      `/DAppVersion=${version}`,
      `/DPackageDir=${join(root, 'release/win-unpacked')}`,
      `/O${work}`,
      join(root, 'installer/jxl-batch-convert.iss')
    ],
    { stdio: 'inherit', windowsHide: true }
  );
  execFileSync(
    compiler,
    ['/Qp', `/DTestOutput=${work}`, join(root, 'installer/tests/upgrade-harness.iss')],
    { stdio: 'inherit', windowsHide: true }
  );
  const resultFile = join(work, 'result.txt');
  const run = spawnSync(
    join(work, 'upgrade-harness.exe'),
    ['/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', `/ResultFile=${resultFile}`],
    { windowsHide: true, timeout: 30000 }
  );
  if (run.error) throw run.error;
  const result = readFileSync(resultFile, 'utf8');
  if (result !== 'PASS 17') throw new Error(`Installer tests: ${result} (exit ${run.status})`);
  console.log(
    'Installer decision tests: 17 passed. All registry/process/uninstall operations mocked; no application installed or removed.'
  );
} finally {
  if (dirname(resolve(work)) !== resolve(tmpdir()))
    throw new Error('Invalid installer test temporary directory.');
  rmSync(work, { recursive: true, force: true });
}
