// Build the private decoder helper from project-owned sources and local cache.
import { spawnSync } from 'node:child_process';
import { copyFileSync, cpSync, mkdirSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const target = path.join(root, 'target');
const result = spawnSync('cargo', ['build', '--release', '--manifest-path', 'src-tauri/Cargo.toml', '--no-default-features', '--bin', 'tiff_reference'], {
  cwd: root, stdio: 'inherit', env: { ...process.env, CARGO_HOME: path.join(root, '.cargo-home'), CARGO_TARGET_DIR: target }
});
if (result.error) throw result.error;
if (result.status !== 0) process.exit(result.status ?? 1);
copyFileSync(path.join(target, 'release', 'tiff_reference.exe'), path.join(root, 'bin', 'tiff_reference.exe'));
mkdirSync(path.join(root, 'bin', 'decoder-licenses'), { recursive: true });
for (const name of ['tiff-MIT.txt'])
  copyFileSync(path.join(root, 'licenses', 'decoder', name), path.join(root, 'bin', 'decoder-licenses', name));
cpSync(path.join(root, 'licenses', 'decoder', 'tiff-dependencies'), path.join(root, 'bin', 'decoder-licenses', 'tiff-dependencies'), { recursive: true });
