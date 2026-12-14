import { expect, it } from 'vitest';
import { mkdtemp, readFile, writeFile, access } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { tmpdir } from 'node:os';
import { pngChunk } from './helpers/png-color';
import { prepareDuplicatePngEnd } from '../src/main/conversion/png-duplicate-end';
import { isPngFullyOpaque } from '../src/main/conversion/png-opacity';
import { isSourceFullyOpaque } from '../src/main/conversion/source-opacity';
import { verifyArchivePreview } from '../src/main/conversion/original-verification';
import { inspectSourceContent } from '../src/main/conversion/original-protection';
import { runTool } from '../src/main/conversion/encoder';
import { removeTestDirectory } from './helpers/temp';

const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
function fixture() {
  const header = Buffer.alloc(13);
  header.writeUInt32BE(1, 0);
  header.writeUInt32BE(1, 4);
  header[8] = 8;
  header[9] = 6;
  return Buffer.concat([
    sig,
    pngChunk('IHDR', header),
    pngChunk('tEXt', Buffer.from('Title\\0hello')),
    pngChunk('IDAT', Buffer.from('image')),
    pngChunk('IEND', Buffer.alloc(0))
  ]);
}
it('repairs exactly one duplicate end marker in a verified temporary copy', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'jxl-png-repair-test-'));
  try {
    const source = join(dir, 'source.png');
    const original = fixture();
    const duplicated = Buffer.concat([original, pngChunk('IEND', Buffer.alloc(0))]);
    await writeFile(source, duplicated);
    const result = await prepareDuplicatePngEnd(source, new AbortController().signal);
    expect(result).toBeDefined();
    expect(await readFile(result!.path)).toEqual(original);
    expect(await readFile(source)).toEqual(duplicated);
    await result!.cleanup();
    const invalid = Buffer.from(duplicated);
    invalid[16] ^= 1;
    await writeFile(source, invalid);
    await expect(prepareDuplicatePngEnd(source, new AbortController().signal)).rejects.toThrow(
      /checksum/i
    );
    expect(await readFile(source)).toEqual(invalid);
  } finally {
    await removeTestDirectory(dir);
  }
});

const bin = resolve('bin');
let available = process.platform === 'win32';
for (const file of ['imagemagick/magick.exe', 'cjxl.exe', 'djxl.exe', 'jxlinfo.exe'])
  try {
    await access(join(bin, file));
  } catch {
    available = false;
  }
it.skipIf(!available)(
  'permits missing alpha only when a full source decode establishes opacity',
  async () => {
    const dir = await mkdtemp(join(tmpdir(), 'jxl-opaque-test-'));
    const signal = new AbortController().signal;
    try {
      const magick = join(bin, 'imagemagick/magick.exe');
      const opaque = join(dir, 'opaque.png'),
        transparent = join(dir, 'transparent.png'),
        rgb = join(dir, 'rgb.png'),
        out = join(dir, 'rgb.jxl');
      await runTool(magick, ['-size', '3x3', 'xc:red', '-alpha', 'on', `PNG32:${opaque}`], signal);
      await runTool(magick, ['-size', '3x3', 'xc:none', `PNG32:${transparent}`], signal);
      await runTool(magick, ['-size', '3x3', 'xc:red', `PNG24:${rgb}`], signal);
      await runTool(join(bin, 'cjxl.exe'), [rgb, out, '--effort=1'], signal);
      expect(await isPngFullyOpaque(opaque, magick, signal)).toBe(true);
      expect(await isPngFullyOpaque(transparent, magick, signal)).toBe(false);
      const tiff = join(dir, 'opaque.tif');
      const transparentTiff = join(dir, 'transparent.tif');
      await runTool(magick, [opaque, '-define', 'tiff:alpha=unassociated', tiff], signal);
      await runTool(
        magick,
        [transparent, '-define', 'tiff:alpha=unassociated', transparentTiff],
        signal
      );
      expect(
        await isSourceFullyOpaque(
          tiff,
          magick,
          { ...(await inspectSourceContent(tiff, magick, signal))!, alpha: true },
          signal
        )
      ).toBe(true);
      expect(
        await isSourceFullyOpaque(
          transparentTiff,
          magick,
          await inspectSourceContent(transparentTiff, magick, signal),
          signal
        )
      ).toBe(false);
      const animated = join(dir, 'animated.png');
      const still = await readFile(opaque);
      await writeFile(
        animated,
        Buffer.concat([
          still.subarray(0, 33),
          pngChunk('acTL', Buffer.alloc(8)),
          still.subarray(33)
        ])
      );
      expect(await isPngFullyOpaque(animated, magick, signal)).toBe(false);
      const tools = { inspector: join(bin, 'jxlinfo.exe'), decoder: join(bin, 'djxl.exe') };
      const info = (await inspectSourceContent(opaque, magick, signal))!;
      expect(info.alpha).toBe(true);
      expect(
        (await verifyArchivePreview(out, info, tools, signal, opaque, undefined, magick)).verified
      ).toBe(true);
      expect(
        (await verifyArchivePreview(out, info, tools, signal, transparent, undefined, magick))
          .verified
      ).toBe(false);
      expect(
        (await verifyArchivePreview(out, info, tools, signal, opaque, undefined, undefined))
          .verified
      ).toBe(false);
    } finally {
      await removeTestDirectory(dir);
    }
  },
  60000
);
