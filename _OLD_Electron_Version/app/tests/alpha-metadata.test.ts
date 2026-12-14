import { expect, it } from 'vitest';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { FileCatalog } from '../src/main/files/catalog';
import { pngChunk } from './helpers/png-color';

function png(type: number, chunks: Buffer[] = []): Buffer {
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(1, 0);
  ihdr.writeUInt32BE(1, 4);
  ihdr[8] = 8;
  ihdr[9] = type;
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    pngChunk('IHDR', ihdr),
    ...chunks,
    pngChunk('IDAT', Buffer.alloc(0))
  ]);
}

it('records only known PNG alpha information during intake', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'jxl-alpha-metadata-'));
  try {
    const cases: [string, Buffer, 'none' | 'present' | undefined][] = [
      ['rgb.png', png(2), 'none'],
      ['indexed.png', png(3), 'none'],
      ['rgba.png', png(6), 'present'],
      ['rgba.apng', png(6), 'present'],
      ['transparent.png', png(2, [pngChunk('tRNS', Buffer.alloc(6))]), 'present'],
      ['animated.png', png(2, [pngChunk('acTL', Buffer.alloc(8))]), undefined],
      ['bad.png', Buffer.from('bad'), undefined],
      ['other.tiff', Buffer.from('bad'), undefined]
    ];
    const catalog = new FileCatalog();
    for (const [name, bytes, expected] of cases) {
      const path = join(dir, name);
      await writeFile(path, bytes);
      expect((await catalog.add([path]))[0].alphaChannel).toBe(expected);
    }
    const changed = join(dir, 'rgb.png');
    await writeFile(changed, png(6));
    expect((await catalog.add([changed]))[0].alphaChannel).toBe('present');
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
