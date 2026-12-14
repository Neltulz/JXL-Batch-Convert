// Copy an existing project-local NSIS tree into a new build, verifying every
// byte. This checks copy integrity, not the provenance of the original tree.
import { createHash } from 'node:crypto';
import { constants, copyFileSync, lstatSync, mkdirSync, readFileSync, readdirSync } from 'node:fs';
import path from 'node:path';

function hash(file) { return createHash('sha256').update(readFileSync(file)).digest('hex'); }
function entries(root, relative = '') {
  const files = [];
  for (const name of readdirSync(path.join(root, relative)).sort()) {
    const child = path.join(relative, name);
    const meta = lstatSync(path.join(root, child));
    if (meta.isSymbolicLink()) throw new Error(`NSIS cache contains a symlink: ${child}`);
    if (meta.isDirectory()) files.push(...entries(root, child));
    else if (meta.isFile()) files.push(child);
    else throw new Error(`NSIS cache contains an unsupported entry: ${child}`);
  }
  return files;
}
export function copyVerifiedNsis(source, destination) {
  source = path.resolve(source); destination = path.resolve(destination);
  if (!lstatSync(source).isDirectory() || lstatSync(source).isSymbolicLink()) throw new Error('NSIS seed must be a real directory.');
  const relation = path.relative(source, destination);
  if (!relation || (!relation.startsWith('..') && !path.isAbsolute(relation))) throw new Error('NSIS seed and destination must be separate.');
  const files = entries(source);
  if (!files.includes('makensis.exe') || !files.includes('COPYING')) throw new Error('NSIS seed is incomplete.');
  mkdirSync(destination); // Exclusive: never replace an existing build directory.
  const digest = createHash('sha256');
  for (const name of files) {
    const input = path.join(source, name), output = path.join(destination, name);
    mkdirSync(path.dirname(output), { recursive: true });
    const before = hash(input);
    copyFileSync(input, output, constants.COPYFILE_EXCL);
    if (hash(input) !== before || hash(output) !== before) throw new Error(`NSIS cache changed during copy: ${name}`);
    digest.update(name.replaceAll('\\', '/')).update('\0').update(before).update('\n');
  }
  if (JSON.stringify(entries(source)) !== JSON.stringify(files)) throw new Error('NSIS seed changed during copy.');
  return { files: files.length, sha256: digest.digest('hex') };
}
