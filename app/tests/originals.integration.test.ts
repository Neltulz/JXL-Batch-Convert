import { afterEach, expect, it } from 'vitest';
import { access, copyFile, mkdtemp, readFile, stat, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { tmpdir } from 'node:os';
import { randomUUID } from 'node:crypto';
import { BatchService } from '../src/main/conversion/batch';
import { runTool } from '../src/main/conversion/encoder';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent, InputFile } from '../src/shared/types';
import { removeTestDirectory } from './helpers/temp';
import { withSrgbChunk } from './helpers/png-color';
import {
  verifyDecodableOutput,
  verifyOriginalEligibility
} from '../src/main/conversion/original-verification';

const bin = resolve('bin');
let directory: string | undefined;
afterEach(async () => {
  if (directory) await removeTestDirectory(directory);
});
let installed = true;
try {
  await access(join(bin, 'cjxl.exe'));
  await access(join(bin, 'djxl.exe'));
} catch {
  installed = false;
}

it.skipIf(!installed)(
  'independently decodes a committed output before moving the verified original',
  async () => {
    directory = await mkdtemp(join(tmpdir(), 'jxl-original-integration-'));
    const path = join(directory, 'source.png');
    const signal = new AbortController().signal;
    await runTool(
      join(bin, 'imagemagick', 'magick.exe'),
      ['-size', '4x3', 'xc:red', '-strip', `PNG24:${path}`],
      signal
    );
    await writeFile(path, withSrgbChunk(await readFile(path)));
    const original = await readFile(path);
    const file: InputFile = {
      id: randomUUID(),
      path,
      name: 'source.png',
      directory,
      extension: '.png',
      size: original.length
    };
    const events: ConversionEvent[] = [];
    const batch = new BatchService(
      (event) => events.push(event),
      undefined,
      { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
      join(bin, 'imagemagick', 'magick.exe')
    );
    batch.configureOriginals({
      journalDirectory: join(directory, 'journal'),
      quiesceSource: async () => () => {}
    });
    await batch.run([file], {
      ...defaultSettings(join(bin, 'cjxl.exe')),
      originalAction: 'move',
      protectOriginals: false,
      outputMode: 'original',
      appendNames: false,
      keepOriginalIfNotSmaller: false
    });
    expect(events.at(-1)).toMatchObject({ type: 'finished', summary: { succeeded: 1, failed: 0 } });
    expect(
      events.find((event) => event.type === 'file' && event.status === 'success')
    ).toMatchObject({ original: { status: 'moved' } });
    expect(await readFile(join(directory, '_JXLBC_Originals', 'source [original].png'))).toEqual(original);
    await expect(stat(path)).rejects.toMatchObject({ code: 'ENOENT' });
    expect(await batch.recovery()).toMatchObject([{ status: 'moved' }]);
  }
);

it.skipIf(!installed).each(['tga', 'icb', 'vda', 'vst', 'ico', 'cur', 'jxr', 'wdp', 'hdp'])(
  'preserves a verified %s original when moving it',
  async (extension) => {
    directory = await mkdtemp(join(tmpdir(), 'jxl-preserved-extra-'));
    const path = join(directory, `source.${extension}`);
    const magick = join(bin, 'imagemagick', 'magick.exe');
    const signal = new AbortController().signal;
    if (['jxr', 'wdp', 'hdp'].includes(extension)) {
      await copyFile(resolve('tests/fixtures/jxr/sdr8.jxr'), path);
    } else {
      const coder = ['ico', 'cur'].includes(extension) ? 'ICO' : 'TGA';
      const icon = coder === 'ICO';
      await runTool(
        magick,
        [
          '-size',
          '16x16',
          'xc:none',
          '-fill',
          'red',
          '-draw',
          'rectangle 0,0 7,7',
          ...(icon
            ? ['-size', '32x32', 'xc:none', '-fill', 'blue', '-draw', 'rectangle 0,0 15,15']
            : []),
          `${coder}:${path}`
        ],
        signal
      );
    }
    const original = await readFile(path);
    const events: ConversionEvent[] = [];
    const batch = new BatchService(
      (event) => events.push(event),
      undefined,
      { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
      magick
    );
    batch.configureOriginals({
      journalDirectory: join(directory, 'journal'),
      quiesceSource: async () => () => {}
    });
    await batch.run(
      [
        {
          id: randomUUID(),
          path,
          name: `source.${extension}`,
          directory,
          extension: `.${extension}`,
          size: original.length
        }
      ],
      {
        ...defaultSettings(join(bin, 'cjxl.exe')),
        effort: 1,
        protectedOriginalAction: 'move',
        keepOriginalIfNotSmaller: false
      }
    );
    const success = events.find((event) => event.type === 'file' && event.status === 'success');
    expect(success, JSON.stringify(events)).toMatchObject({ original: { status: 'moved' } });
    expect(
      await readFile(join(directory, '_JXLBC_Originals', `source [original].${extension}`))
    ).toEqual(original);
    await expect(stat(path)).rejects.toMatchObject({ code: 'ENOENT' });
  },
  30000
);

it.skipIf(!installed)(
  'rejects a nonempty corrupt encoder output through the independent decoder',
  async () => {
    directory = await mkdtemp(join(tmpdir(), 'jxl-invalid-output-'));
    const { writeFile } = await import('node:fs/promises');
    const path = join(directory, 'corrupt.jxl');
    await writeFile(path, 'not a JPEG XL bitstream');
    await expect(
      verifyDecodableOutput(path, { decoder: join(bin, 'djxl.exe') }, new AbortController().signal)
    ).rejects.toThrow(/Independent output decoding failed/);
  }
);

it.skipIf(!installed)('requires and runs an independent decoder for original actions', async () => {
  directory = await mkdtemp(join(tmpdir(), 'jxl-eligibility-'));
  const { writeFile } = await import('node:fs/promises');
  const path = join(directory, 'corrupt.jxl');
  await writeFile(path, 'not a JPEG XL bitstream');
  const content = {
    width: 1,
    height: 1,
    depth: 8,
    frames: 1,
    alpha: false,
    orientation: 1,
    colorspace: 'sRGB',
    profiles: []
  };
  const signal = new AbortController().signal;
  const missing = await verifyOriginalEligibility(
    path,
    content,
    defaultSettings(),
    { inspector: join(bin, 'jxlinfo.exe') },
    signal
  );
  expect(missing.verified).toBe(false);
  expect(missing.reasons.join(' ')).toMatch(/decoder/i);
  const corrupt = await verifyOriginalEligibility(
    path,
    content,
    defaultSettings(),
    { decoder: join(bin, 'djxl.exe'), inspector: join(bin, 'jxlinfo.exe') },
    signal
  );
  expect(corrupt.verified).toBe(false);
  expect(corrupt.reasons.join(' ')).toMatch(/Independent output decoding failed/);
});

it.skipIf(!installed).each(['tiff', 'psd'])(
  'moves a verified %s original into the preserved folder',
  async (extension) => {
    directory = await mkdtemp(join(tmpdir(), 'jxl-preserved-format-'));
    const path = join(directory, `source.${extension}`);
    const signal = new AbortController().signal;
    const magick = join(bin, 'imagemagick', 'magick.exe');
    await runTool(magick, ['-size', '4x3', 'xc:red', path], signal);
    const original = await readFile(path);
    const file: InputFile = {
      id: randomUUID(),
      path,
      name: `source.${extension}`,
      directory,
      extension: `.${extension}`,
      size: original.length
    };
    const events: ConversionEvent[] = [];
    const batch = new BatchService(
      (event) => events.push(event),
      undefined,
      { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
      magick
    );
    batch.configureOriginals({
      journalDirectory: join(directory, 'journal'),
      quiesceSource: async () => () => {}
    });
    await batch.run([file], {
      ...defaultSettings(join(bin, 'cjxl.exe')),
      effort: 1,
      protectedOriginalAction: 'move',
      keepOriginalIfNotSmaller: false
    });
    const success = events.find((event) => event.type === 'file' && event.status === 'success');
    expect(success, JSON.stringify(events)).toMatchObject({ original: { status: 'moved' } });
    expect(
      await readFile(join(directory, '_JXLBC_Originals', `source [original].${extension}`))
    ).toEqual(original);
    await expect(stat(path)).rejects.toMatchObject({ code: 'ENOENT' });
  }
);
