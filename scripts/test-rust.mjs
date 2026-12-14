import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const cargo = path.join(root, 'scripts', 'cargo.mjs');
for (const args of [
  ['build', '--manifest-path', 'src-tauri/Cargo.toml', '--bin', 'tiff_reference', '--bin', 'webp_reference', '--bin', 'heic_reference'],
  ['test', '--manifest-path', 'src-tauri/Cargo.toml', '--lib'],
]) {
  const result = spawnSync(process.execPath, [cargo, ...args], { cwd: root, stdio: 'inherit' });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}
