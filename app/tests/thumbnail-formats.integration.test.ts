import { describe, expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { runTool } from '../src/main/conversion/encoder';
import { FileCatalog } from '../src/main/files/catalog';
import { renderThumbnail } from '../src/main/previews/render-thumbnail';
import { removeTestDirectory } from './helpers/temp';

const magick = resolve('bin/imagemagick/magick.exe');
const signal = new AbortController().signal;

describe.skipIf(process.platform !== 'win32' || !existsSync(magick))(
  'thumbnail format coverage',
  () => {
    it.each([
      'jpg',
      'gif',
      'webp',
      'bmp',
      'jp2',
      'psd',
      'tga',
      'ico',
      'dds',
      'pcx',
      'qoi',
      'ppm',
      'pnm',
      'pam',
      'pfm',
      'pgx'
    ])(
      'renders %s',
      async (extension) => {
        const directory = await mkdtemp(join(tmpdir(), 'jxl-thumbnail-formats-'));
        try {
          const path = join(directory, `image.${extension}`);
          await runTool(magick, ['-size', '32x16', 'xc:tomato', path], signal);
          const before = await readFile(path);
          const [file] = await new FileCatalog().add([path]);
          const preview = await renderThumbnail(file, magick, signal);
          expect(preview).toMatchObject({ width: 32, height: 16 });
          expect(await readFile(path)).toEqual(before);
        } finally {
          await removeTestDirectory(directory);
        }
      },
      20000
    );
    it.each(['ppm', 'pnm', 'pam', 'pgx'])(
      'renders %s in a long directory',
      async (extension) => {
        const root = await mkdtemp(join(tmpdir(), 'jxl-thumbnail-formats-'));
        try {
          let directory = root;
          while (directory.length < 290)
            directory = join(directory, 'long-directory-name-1234567890');
          await mkdir(directory, { recursive: true });
          const fixture = join(root, `fixture.${extension}`);
          await runTool(magick, ['-size', '32x16', 'xc:tomato', fixture], signal);
          const path = join(directory, `image.${extension}`);
          await writeFile(path, await readFile(fixture));
          const [file] = await new FileCatalog().add([path]);
          expect(await renderThumbnail(file, magick, signal)).toMatchObject({
            width: 32,
            height: 16
          });
        } finally {
          await removeTestDirectory(root);
        }
      },
      20000
    );
  }
);
