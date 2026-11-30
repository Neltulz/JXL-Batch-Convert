import { expect, it } from 'vitest';
import { mkdtemp, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import {
  imagePropertyTag,
  inspectImageProperties,
  parseAvifProperties,
  parseJxlProperties
} from '../src/main/conversion/image-properties';
import { outputPath, planOutputs } from '../src/main/conversion/output';
import { defaultSettings } from '../src/shared/settings';
import type { InputFile } from '../src/shared/types';
import { hdrPng } from './helpers/png';
import { removeTestDirectory } from './helpers/temp';

it.each([
  [{}, ''],
  [{ bitDepth: 8 }, ''],
  [{ bitDepth: 10 }, ' (10bit)'],
  [{ bitDepth: 12 }, ' (12bit)'],
  [{ bitDepth: 16 }, ' (16bit)'],
  [{ bitDepth: 8, hdr: 'PQ' as const }, ' (HDR-PQ)'],
  [{ bitDepth: 10, hdr: 'HLG' as const }, ' (HDR-HLG 10bit)'],
  [{ bitDepth: NaN }, ''],
  [{ bitDepth: 10.5 }, '']
])('formats detected source properties %j as %s', (properties, expected) => {
  expect(imagePropertyTag(properties)).toBe(expected);
});
it('extracts source depth and HDR independently from AVIF metadata without using intermediate precision', () => {
  expect(parseAvifProperties('Bit Depth : 10\nTransfer Char. : 16')).toEqual({
    bitDepth: 10,
    hdr: 'PQ'
  });
  expect(parseAvifProperties('Bit Depth : 12\nTransfer Char. : 18')).toEqual({
    bitDepth: 12,
    hdr: 'HLG'
  });
  expect(parseAvifProperties('Bit Depth : 10\nTransfer Char. : 13')).toEqual({
    bitDepth: 10,
    hdr: undefined
  });
  expect(imagePropertyTag(parseAvifProperties('Embedded ICC profile'))).toBe('');
});
it('extracts JXL precision and explicitly signaled transfer functions', () => {
  expect(parseJxlProperties('JPEG XL image, 16-bit RGB\nTransfer function: PQ')).toEqual({
    bitDepth: 16,
    hdr: 'PQ'
  });
  expect(parseJxlProperties('JPEG XL image, 10-bit RGB\nTransfer function: HLG')).toEqual({
    bitDepth: 10,
    hdr: 'HLG'
  });
  expect(parseJxlProperties('JPEG XL image, 8-bit RGB\nTransfer function: sRGB')).toEqual({
    bitDepth: 8,
    hdr: undefined
  });
});
it('appends image tags independently of the encoding-settings suffix', () => {
  const file: InputFile = {
    id: 'image',
    name: 'photo.avif',
    path: 'photo.avif',
    directory: '.',
    extension: '.avif',
    size: 100
  };
  const settings = { ...defaultSettings(), outputMode: 'original' as const };
  expect(
    basename(outputPath(file, { ...settings, appendNames: false }, { bitDepth: 10, hdr: 'PQ' }))
  ).toBe('photo (HDR-PQ 10bit).jxl');
  expect(basename(outputPath(file, settings, { bitDepth: 10, hdr: 'PQ' }))).toBe(
    'photo (HDR-PQ 10bit) (d1 e7).jxl'
  );
});
it('reads PNG source depth and CICP using metadata only', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-properties-test-'));
  try {
    const path = join(directory, 'hdr.png');
    await writeFile(path, hdrPng(18, false));
    await expect(inspectImageProperties(path, {}, new AbortController().signal)).resolves.toEqual({
      bitDepth: 16,
      hdr: 'HLG'
    });
  } finally {
    await removeTestDirectory(directory);
  }
});
it('reserves tagged paths, protects sources and applies skip/backup/rename policies to the final name', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-tagged-output-test-'));
  try {
    const files: InputFile[] = [
      {
        id: 'a',
        name: 'photo.avif',
        path: join(directory, 'photo.avif'),
        directory,
        extension: '.avif',
        size: 100
      },
      {
        id: 'b',
        name: 'photo.png',
        path: join(directory, 'photo.png'),
        directory,
        extension: '.png',
        size: 100
      }
    ];
    const properties = new Map(
      files.map((file) => [file.id, { bitDepth: 10, hdr: 'PQ' as const }])
    );
    const settings = { ...defaultSettings(), appendNames: false, outputMode: 'original' as const };
    const path = join(directory, 'photo (HDR-PQ 10bit).jxl');
    await writeFile(path, 'existing');
    const plans = await planOutputs(files, { ...settings, existingAction: 'skip' }, properties);
    expect(plans[0].destination).toBe(path);
    expect(plans[0].skip).toBe(true);
    expect(plans[1].destination).not.toBe(path);
    const backup = await planOutputs(
      files.slice(0, 1),
      { ...settings, existingAction: 'rename-old' },
      properties
    );
    expect(basename(backup[0].backup!)).toBe('photo (HDR-PQ 10bit).old.jxl');
    const renamed = await planOutputs(
      files.slice(0, 1),
      { ...settings, existingAction: 'rename-new' },
      properties
    );
    expect(basename(renamed[0].destination)).toBe('photo (HDR-PQ 10bit) (1).jxl');
    const source = { ...files[0], id: 'source', name: basename(path), path, extension: '.jxl' };
    const protectedPlans = await planOutputs([files[0], source], settings, properties);
    expect(protectedPlans[0].destination).not.toBe(path);
  } finally {
    await removeTestDirectory(directory);
  }
});
