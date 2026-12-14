import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const result = spawnSync('cargo', process.argv.slice(2), {
  cwd: root,
  stdio: 'inherit',
  env: { ...process.env, CARGO_HOME: path.join(root, '.cargo-home'), CARGO_TARGET_DIR: path.join(root, 'target') },
});
if (result.error) throw result.error;
process.exit(result.status ?? 1);
