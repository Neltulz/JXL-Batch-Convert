import { expect, it } from 'vitest';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { inspectAncillaryMetadata } from '../src/main/conversion/ancillary-metadata';
import { protectionReasons } from '../src/main/conversion/original-protection';
import { defaultSettings } from '../src/shared/settings';
import { hdrPng } from './helpers/png';

it('protects source metadata and inconclusive formats, allowing only inspected clean PNG', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'jxl-metadata-test-'));
  try {
    const path = join(dir, 'source.png');
    const png = hdrPng(13);
    await writeFile(path, png);
    expect(await inspectAncillaryMetadata(path)).toBe('present');
    // The fixture has cICP directly after IHDR; remove its entire chunk.
    await writeFile(path, Buffer.concat([png.subarray(0, 33), png.subarray(49)]));
    expect(await inspectAncillaryMetadata(path)).toBe('none');
    await writeFile(path, png.subarray(0, 32));
    expect(await inspectAncillaryMetadata(path)).toBe('unknown');
    expect(await inspectAncillaryMetadata(join(dir, 'source.jpg'))).toBe('unknown');
    const source = {
      width: 1,
      height: 1,
      depth: 8,
      frames: 1,
      alpha: false,
      orientation: 1,
      colorspace: 'sRGB',
      profiles: []
    };
    for (const ancillaryMetadata of ['present', 'unknown'] as const)
      expect(
        protectionReasons(path, { ...source, ancillaryMetadata }, defaultSettings()).join(' ')
      ).toMatch(/ancillary metadata/i);
    expect(
      protectionReasons(path, { ...source, ancillaryMetadata: 'none' }, defaultSettings()).join(' ')
    ).not.toMatch(/ancillary metadata/i);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
