// One-time opt-in import of an existing trusted NSIS tool tree into the project.
import { mkdirSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { copyVerifiedNsis } from './prototype-nsis-cache.mjs';
if (process.argv.length !== 3) throw new Error('Usage: node scripts/prepare-prototype-nsis.mjs <existing-trusted-NSIS-directory>');
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const parent = path.join(root, 'target', 'tool-cache');
mkdirSync(parent, { recursive: true });
const seed = path.join(parent, 'NSIS');
const result = copyVerifiedNsis(process.argv[2], seed);
console.log(`Copied ${result.files} files to ${seed}; tree SHA-256 ${result.sha256}. Source provenance must be verified separately.`);
