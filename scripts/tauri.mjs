import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { existsSync, readdirSync, statSync } from 'node:fs';
import { publishInstaller } from './publish-installer.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const started = Date.now();
const result = spawnSync(process.execPath, [path.join(root, 'node_modules/@tauri-apps/cli/tauri.js'), ...process.argv.slice(2)], {
  cwd: root,
  stdio: 'inherit',
  env: {
    ...process.env,
    CARGO_HOME: path.join(root, '.cargo-home'),
    CARGO_TARGET_DIR: path.join(root, 'target'),
  },
});
if (result.error) throw result.error;
if (result.status === 0 && process.argv[2] === 'build' && !process.argv.includes('--no-bundle')) {
  for (const kind of ['nsis', 'msi']) {
    const dir = path.join(root, 'target', 'release', 'bundle', kind);
    if (!existsSync(dir)) continue;
    for (const name of readdirSync(dir)) {
      const source = path.join(dir, name);
      if (!/\.(exe|msi)$/i.test(name) || !statSync(source).isFile() || statSync(source).mtimeMs < started - 2000) continue;
      console.log(`Installer: ${publishInstaller(source, path.join(root, 'installers'))}`);
    }
  }
}
process.exit(result.status ?? 1);
