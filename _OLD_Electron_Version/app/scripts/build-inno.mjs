import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { access, readFile, writeFile } from 'node:fs/promises';
import { delimiter, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

if (process.platform !== 'win32' || process.arch !== 'x64')
  throw new Error('The Inno installer build requires Windows x64.');
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const { version } = JSON.parse(await readFile(join(root, 'package.json'), 'utf8'));
if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(version))
  throw new Error('Expected a valid release version in package.json.');

const candidates = process.env.INNO_SETUP_COMPILER
  ? [process.env.INNO_SETUP_COMPILER]
  : [
      ...[process.env['ProgramFiles(x86)'], process.env.ProgramFiles]
        .filter(Boolean)
        .map((directory) => join(directory, 'Inno Setup 6', 'ISCC.exe')),
      ...(process.env.PATH ?? '')
        .split(delimiter)
        .filter(Boolean)
        .map((directory) => join(directory, 'ISCC.exe'))
    ];
let compiler;
for (const candidate of candidates) {
  try {
    await access(candidate);
    compiler = candidate;
    break;
  } catch {}
}
if (!compiler)
  throw new Error('Install Inno Setup 6.3+ or set INNO_SETUP_COMPILER to the full ISCC.exe path.');

function run(command, args) {
  const result = spawnSync(command, args, { cwd: root, stdio: 'inherit', windowsHide: true });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${command} failed (exit ${result.status}).`);
}
// Refuse an incomplete package before compiling the installer.
run(process.execPath, [join(root, 'scripts/verify-package.mjs')]);
run(compiler, [
  '/Qp',
  `/DAppVersion=${version}`,
  `/DPackageDir=${join(root, 'release/win-unpacked')}`,
  join(root, 'installer/jxl-batch-convert.iss')
]);

const filename = `JXL-Batch-Convert-${version}-windows-x64-setup.exe`;
const installer = join(root, 'release', filename);
const hash = createHash('sha256');
for await (const chunk of createReadStream(installer)) hash.update(chunk);
const digest = hash.digest('hex');
const checksum = `${installer}.sha256.txt`;
await writeFile(checksum, `${digest}  ${filename}\n`, 'utf8');
console.log(`Installer: ${installer}\nChecksum: ${checksum}\nSHA-256: ${digest}`);
console.log(`Upload both files to the GitHub prerelease tagged v${version}.`);
