// A distinct installer in a fresh directory on every run.
// It never installs, launches, replaces, or archives an existing application.
import { randomUUID } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { mkdirSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { copyVerifiedNsis } from './prototype-nsis-cache.mjs';
import { publishInstaller } from './publish-installer.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const pkg = JSON.parse(readFileSync(path.join(root, 'package.json'), 'utf8'));
const normal = JSON.parse(readFileSync(path.join(root, 'src-tauri/tauri.conf.json'), 'utf8'));
const prototype = JSON.parse(readFileSync(path.join(root, 'src-tauri/tauri.prototype.conf.json'), 'utf8'));
if (prototype.version !== pkg.version || normal.version !== pkg.version || prototype.identifier !== 'com.creepios.jxlbatchconvert.prototype' || normal.bundle.active !== false || prototype.bundle.useLocalToolsDir !== true || prototype.productName !== 'JXL Batch Convert') {
  throw new Error('Prototype isolation or version configuration is invalid.');
}
const target = path.join(root, 'target', 'prototype-builds', randomUUID());
const nsisSeed = path.join(root, 'target', 'tool-cache', 'NSIS');
mkdirSync(path.join(target, '.tauri'), { recursive: true });
const copied = copyVerifiedNsis(nsisSeed, path.join(target, '.tauri', 'NSIS'));
console.log(`Project-local NSIS seed: ${nsisSeed}; ${copied.files} files, tree SHA-256 ${copied.sha256}`);
const nativeHelpers = spawnSync(process.execPath, [path.join(root, 'scripts/build-jxr.mjs')], { cwd: root, stdio: 'inherit' });
if (nativeHelpers.error) throw nativeHelpers.error;
if (nativeHelpers.status !== 0) process.exit(nativeHelpers.status ?? 1);
const jxrHelper = spawnSync(process.execPath, [path.join(root, 'scripts/build-jxr-icc.mjs')], { cwd: root, stdio: 'inherit' });
if (jxrHelper.error) throw jxrHelper.error;
if (jxrHelper.status !== 0) process.exit(jxrHelper.status ?? 1);
const helper = spawnSync(process.execPath, [path.join(root, 'scripts/build-webp-helper.mjs')], { cwd: root, stdio: 'inherit' });
if (helper.error) throw helper.error;
if (helper.status !== 0) process.exit(helper.status ?? 1);
const heicHelper = spawnSync(process.execPath, [path.join(root, 'scripts/build-heic-helper.mjs')], { cwd: root, stdio: 'inherit' });
if (heicHelper.error) throw heicHelper.error;
if (heicHelper.status !== 0) process.exit(heicHelper.status ?? 1);
const tiffHelper = spawnSync(process.execPath, [path.join(root, 'scripts/build-tiff-helper.mjs')], { cwd: root, stdio: 'inherit' });
if (tiffHelper.error) throw tiffHelper.error;
if (tiffHelper.status !== 0) process.exit(tiffHelper.status ?? 1);
console.log(`Prototype build directory: ${target}`);
const result = spawnSync(process.execPath, [
  path.join(root, 'node_modules/@tauri-apps/cli/tauri.js'),
  'build', '--config', 'src-tauri/tauri.prototype.conf.json', '--bundles', 'nsis', '--ci'
], {
  cwd: root,
  stdio: 'inherit',
  env: {
    ...process.env,
    CARGO_HOME: path.join(root, '.cargo-home'),
    CARGO_TARGET_DIR: target
  }
});
if (result.error) throw result.error;
if (result.status !== 0) process.exit(result.status ?? 1);
const installer = path.join(target, 'release', 'bundle', 'nsis', `${prototype.productName}_${prototype.version}_x64-setup.exe`);
console.log(`Installer: ${publishInstaller(installer, path.join(root, 'installers'))}`);
