// Validate a staged Tauri distribution without launching the application.
import { createHash } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { readFile, readdir, stat } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
if (process.argv.length < 3 || process.argv.length > 4 || (process.argv.length === 4 && process.argv[3] !== '--prototype'))
  throw new Error('Usage: node scripts/verify-package.mjs <staged-resource-directory> [--prototype]');
const staged = resolve(process.argv[2]);
const packageInfo = JSON.parse(await readFile(join(root, 'package.json'), 'utf8'));
const tauri = JSON.parse(await readFile(join(root, 'src-tauri/tauri.conf.json'), 'utf8'));
if (packageInfo.version !== tauri.version) throw new Error('Tauri and package versions differ.');
if (process.argv[3] === '--prototype') {
  const prototype = JSON.parse(await readFile(join(root, 'src-tauri/tauri.prototype.conf.json'), 'utf8'));
  if (prototype.version !== packageInfo.version || prototype.identifier !== 'com.creepios.jxlbatchconvert.prototype' || prototype.productName !== 'JXL Batch Convert' || tauri.bundle.active !== false || prototype.bundle.useLocalToolsDir !== true)
    throw new Error('Prototype version or isolation is invalid.');
}
const required = [
  'cjxl.exe', 'djxl.exe', 'avifdec.exe', 'jxlinfo.exe', 'jxr-decode.exe', 'jxr-preview.exe', 'jxr-icc.exe',
  'exr-alpha.exe', 'oiiotool.exe', '7za.exe', '7zip-LICENSE.txt',
  'libavif-LICENSE', 'openimageio-licenses/openimageio.txt',
  'openexr-licenses/openexr.txt', 'openexr-licenses/imath.txt',
  'openexr-licenses/libdeflate.txt', 'openexr-licenses/openjph.txt',
  'openexr-licenses/zstd.txt', 'remove-original.exe', 'remove-owned-temp.exe',
  'imagemagick/magick.exe', 'heic_reference.exe', 'webp_reference.exe', 'tiff_reference.exe', 'decoder-licenses/tiff-MIT.txt',
  'decoder-licenses/heic-rs-MIT.txt', 'decoder-licenses/heic-rs-NOTICE.txt',
  'decoder-licenses/image-webp-MIT.txt', 'decoder-licenses/byteorder-lite-MIT.txt',
  'decoder-licenses/quick-error-MIT.txt'
];
async function hash(path) {
  if (!(await stat(path)).isFile()) throw new Error(`Not a file: ${path}`);
  const digest = createHash('sha256');
  for await (const chunk of createReadStream(path)) digest.update(chunk);
  return digest.digest('hex');
}
for (const file of required) {
  if (await hash(join(root, 'bin', file)) !== await hash(join(staged, 'bin', file)))
    throw new Error(`Packaged resource does not match project tool: ${file}`);
}
for (const name of ['tiff-MIT.txt', 'heic-rs-MIT.txt', 'heic-rs-NOTICE.txt', 'image-webp-MIT.txt', 'byteorder-lite-MIT.txt', 'quick-error-MIT.txt']) {
  if (await hash(join(root, 'licenses', 'decoder', name)) !== await hash(join(staged, 'bin', 'decoder-licenses', name)))
    throw new Error(`Decoder license does not match its source copy: ${name}`);
}
for (const [name, expected] of [
  ['basic-8bit-srgb.heic', '3fe7d32e5568f8bfd6b5d3290e61ac9b964d08464d388fa064f69cddddfee82c'],
  ['chroma-444.heic', 'bd38025c4aa97e4594d2910ce184f5c09b4a2173fbeb1b501e41f826844e60c3']
]) {
  if (await hash(join(root, 'tests', 'fixtures', 'heic', name)) !== expected)
    throw new Error(`HEIC fixture does not match its published checksum: ${name}`);
}
if (!(await readFile(join(root, 'tests', 'fixtures', 'heic', 'LICENSE.txt'), 'utf8')).includes('CC0 1.0 Universal'))
  throw new Error('HEIC fixture license is missing.');
async function filesBelow(directory, prefix = '') {
  const files = [];
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const relative = join(prefix, entry.name);
    if (entry.isSymbolicLink()) throw new Error(`Unexpected resource symlink: ${relative}`);
    if (entry.isDirectory()) files.push(...await filesBelow(join(directory, entry.name), relative));
    else if (entry.isFile()) files.push(relative);
    else throw new Error(`Unexpected resource type: ${relative}`);
  }
  return files;
}
const omittedImageMagickFiles = new Set([
  'ChangeLog.md', 'compare.exe', 'composite.exe', 'conjure.exe', 'identify.exe',
  'mogrify.exe', 'montage.exe', 'stream.exe'
]);
const resources = (await filesBelow(join(root, 'bin'))).filter((file) => {
  const parts = file.split(/[\\/]/);
  return !(parts.length === 2 && parts[0] === 'imagemagick' && omittedImageMagickFiles.has(parts[1]));
});
for (const file of await filesBelow(join(root, 'licenses', 'decoder', 'tiff-dependencies'))) {
  if (await hash(join(root, 'licenses', 'decoder', 'tiff-dependencies', file)) !== await hash(join(staged, 'bin', 'decoder-licenses', 'tiff-dependencies', file)))
    throw new Error(`TIFF dependency license does not match its source copy: ${file}`);
}
for (const file of resources) {
  if (await hash(join(root, 'bin', file)) !== await hash(join(staged, 'bin', file)))
    throw new Error(`Packaged resource does not match project tool: ${file}`);
}
for (const file of omittedImageMagickFiles) {
  try {
    await stat(join(staged, 'bin', 'imagemagick', file));
    throw new Error(`Unneeded ImageMagick file is still packaged: ${file}`);
  } catch (error) {
    if (error.code !== 'ENOENT') throw error;
  }
}
if (process.argv[3] === '--prototype' && await hash(join(root, 'LICENSE')) !== await hash(join(staged, 'LICENSE')))
  throw new Error('Packaged project license does not match.');
console.log(`Verified ${resources.length} staged native resources for version ${packageInfo.version}.`);
