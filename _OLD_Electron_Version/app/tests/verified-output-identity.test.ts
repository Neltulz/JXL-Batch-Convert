import { expect, it } from 'vitest';
import { sameIdentity, sameVerifiedOutput } from '../src/main/conversion/source-identity';

it('permits change-time-only updates for verified output but rejects changed identity or content', () => {
  const original = {
    device: '1',
    inode: '2',
    size: 3,
    modified: '4',
    changed: '5',
    sha256: 'hash'
  };
  const metadataOnly = { ...original, changed: '6' };
  expect(sameVerifiedOutput(original, metadataOnly)).toBe(true);
  expect(sameIdentity(original, metadataOnly)).toBe(false);
  for (const change of [
    { device: '2' },
    { inode: '3' },
    { size: 4 },
    { modified: '5' },
    { sha256: 'different' }
  ])
    expect(sameVerifiedOutput(original, { ...original, ...change })).toBe(false);
});
