import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { copyVerifiedNsis } from '../scripts/prototype-nsis-cache.mjs';

test('copies and hashes a complete seed without overwriting existing data', () => {
  const parent = path.resolve('target', 'prototype-seed-tests');
  mkdirSync(parent, { recursive: true });
  const root = mkdtempSync(path.join(parent, 'owned-'));
  try {
    const source = path.join(root, 'source'), dest = path.join(root, 'dest');
    mkdirSync(source); mkdirSync(path.join(source, 'Plugins'));
    writeFileSync(path.join(source, 'makensis.exe'), 'tool');
    writeFileSync(path.join(source, 'COPYING'), 'license');
    writeFileSync(path.join(source, 'Plugins', 'plugin.dll'), 'plugin');
    const report = copyVerifiedNsis(source, dest);
    assert.equal(report.files, 3); assert.match(report.sha256, /^[0-9a-f]{64}$/);
    assert.equal(readFileSync(path.join(dest, 'Plugins', 'plugin.dll'), 'utf8'), 'plugin');
    assert.throws(() => copyVerifiedNsis(source, dest));
    assert.equal(readFileSync(path.join(dest, 'COPYING'), 'utf8'), 'license');
    assert.throws(() => copyVerifiedNsis(source, path.join(source, 'nested')));
    const incomplete = path.join(root, 'incomplete'); mkdirSync(incomplete);
    assert.throws(() => copyVerifiedNsis(incomplete, path.join(root, 'rejected')));
    assert.equal(existsSync(path.join(root, 'rejected')), false);
  } finally {
    if (!root.startsWith(parent + path.sep)) throw new Error('Unsafe test cleanup path');
    rmSync(root, { recursive: true });
  }
});
