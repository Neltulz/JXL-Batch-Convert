import { describe, expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { runTool } from '../src/main/conversion/encoder';
import { FileCatalog } from '../src/main/files/catalog';
import { renderThumbnail } from '../src/main/previews/render-thumbnail';
import { removeTestDirectory } from './helpers/temp';

const magick = resolve('bin/imagemagick/magick.exe');
const signal = new AbortController().signal;

describe.skipIf(process.platform !== 'win32' || !existsSync(magick))('EXR thumbnails', () => {
  it('renders a large EXR within the bounded preview cache', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-exr-preview-test-'));
    try {
      const source = join(directory, 'large.exr');
      await runTool(
        magick,
        ['-size', '8192x8192', 'gradient:red-blue', '-alpha', 'set', `EXR:${source}`],
        signal
      );
      const before = await readFile(source);
      const [file] = await new FileCatalog().add([source]);
      const preview = await renderThumbnail(file, magick, signal);
      expect(preview).toMatchObject({ width: 192, height: 192 });
      const png = join(directory, 'preview.png');
      await writeFile(png, Buffer.from(preview.dataUrl.split(',')[1], 'base64'));
      const pixels = await runTool(
        magick,
        [
          png,
          '-format',
          '%[fx:p{0,0}.r],%[fx:p{0,0}.b]|%[fx:p{0,191}.r],%[fx:p{0,191}.b]',
          'info:'
        ],
        signal
      );
      const [top, bottom] = pixels.stdout.split('|').map((part) => part.split(',').map(Number));
      expect(top[0]).toBeGreaterThan(top[1]);
      expect(bottom[1]).toBeGreaterThan(bottom[0]);
      expect((await readFile(source)).equals(before)).toBe(true);
    } finally {
      await removeTestDirectory(directory);
    }
  }, 30000);

  it('preserves transparent pixels', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-exr-preview-test-'));
    try {
      const source = join(directory, 'alpha.exr');
      await runTool(magick, ['-size', '8x8', 'xc:none', `EXR:${source}`], signal);
      const [file] = await new FileCatalog().add([source]);
      const preview = await renderThumbnail(file, magick, signal);
      const png = join(directory, 'preview.png');
      await writeFile(png, Buffer.from(preview.dataUrl.split(',')[1], 'base64'));
      const alpha = await runTool(magick, [png, '-format', '%[fx:mean.a]', 'info:'], signal);
      expect(Number(alpha.stdout)).toBeLessThan(0.01);
    } finally {
      await removeTestDirectory(directory);
    }
  });
});
