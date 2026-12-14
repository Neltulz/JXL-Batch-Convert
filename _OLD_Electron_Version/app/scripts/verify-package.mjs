import { createRequire } from 'node:module';
import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const require = createRequire(import.meta.url);
const fromBuilder = createRequire(require.resolve('electron-builder'));
const fromLibrary = createRequire(fromBuilder.resolve('app-builder-lib'));
const asar = fromLibrary('@electron/asar');
const resources = join(root, 'release/win-unpacked/resources');
const archive = join(resources, 'app.asar');
const files = asar.listPackage(archive).map((file) => file.replaceAll('\\', '/'));
for (const required of [
  '/out/main/index.js',
  '/out/preload/index.js',
  '/out/renderer/index.html',
  '/node_modules/json5/package.json',
  '/node_modules/zod/package.json'
]) {
  if (!files.includes(required)) throw new Error(`Missing packaged file: ${required}`);
}
if (files.some((file) => file.includes('/legacy/')))
  throw new Error('Legacy sources were packaged.');
const expected = JSON.parse(await readFile(join(root, 'package.json'), 'utf8'));
const packaged = JSON.parse(asar.extractFile(archive, 'package.json').toString());
if (packaged.version !== expected.version)
  throw new Error('Packaged version does not match package.json.');
for (const tool of [
  'cjxl.exe',
  'djxl.exe',
  'avifdec.exe',
  'jxlinfo.exe',
  'jxr-decode.exe',
  'exr-alpha.exe',
  'oiiotool.exe',
  '7za.exe',
  '7zip-LICENSE.txt',
  'openimageio-licenses/openimageio.txt',
  'openexr-licenses/openexr.txt',
  'openexr-licenses/imath.txt',
  'openexr-licenses/libdeflate.txt',
  'openexr-licenses/openjph.txt',
  'openexr-licenses/zstd.txt',
  'remove-original.exe',
  'remove-owned-temp.exe',
  'imagemagick/magick.exe'
]) {
  const hash = async (file) =>
    createHash('sha256')
      .update(await readFile(file))
      .digest('hex');
  if ((await hash(join(root, 'bin', tool))) !== (await hash(join(resources, 'bin', tool)))) {
    throw new Error(`Packaged tool does not match the verified local tool: ${tool}`);
  }
}
console.log(
  `Verified Windows package v${packaged.version}: application, bridge, UI, dependencies, and native tools. No GUI launched.`
);
