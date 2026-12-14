import { afterEach, expect, it, vi } from 'vitest';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { inspectImageMetadata, parseImageMetadata } from '../src/main/previews/image-metadata';
import { inspectionFailure } from '../src/main/previews/failure-message';
import { runTool } from '../src/main/conversion/encoder';
import { hdrPng } from './helpers/png';
import { removeTestDirectory } from './helpers/temp';
import type { InputFile } from '../src/shared/types';

vi.mock('../src/main/conversion/encoder', () => ({ runTool: vi.fn() }));
afterEach(() => vi.clearAllMocks());
const file = (path: string, extension: string): InputFile => ({
  id: 'image',
  path,
  extension,
  name: `image${extension}`,
  directory: '.',
  size: 100
});

it('parses only validated metadata facts and known color/channel names', () => {
  expect(parseImageMetadata('640|480|10|sRGB|srgba 4.0|icc,exif|9/16/0')).toMatchObject({
    width: 640,
    height: 480,
    bitDepth: 10,
    colorSpace: 'sRGB',
    channels: 4,
    alphaChannel: 'present',
    hasIcc: true,
    hdr: 'PQ'
  });
  const metadata = parseImageMetadata('-1|NaN|1024|__proto__|__proto__|private-path|');
  expect(metadata).toMatchObject({
    width: undefined,
    height: undefined,
    bitDepth: undefined,
    colorSpace: undefined,
    channels: undefined,
    alphaChannel: undefined
  });
  expect(JSON.stringify(metadata)).not.toContain('private-path');
});
it('reads PNG dimensions, original depth, HDR and alpha without a decoder or modifying the source', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-details-test-'));
  try {
    const path = join(directory, 'image.png');
    const source = hdrPng(18, true);
    await writeFile(path, source);
    expect(
      await inspectImageMetadata(file(path, '.png'), undefined, new AbortController().signal)
    ).toEqual({
      width: 32,
      height: 32,
      bitDepth: 16,
      channels: 4,
      colorSpace: 'RGB',
      alphaChannel: 'present',
      hasIcc: false,
      hdr: 'HLG'
    });
    expect(runTool).not.toHaveBeenCalled();
    expect(await readFile(path)).toEqual(source);
    const indexed = Buffer.from(source);
    indexed[24] = 2;
    indexed[25] = 3;
    await writeFile(path, indexed);
    expect(
      await inspectImageMetadata(file(path, '.png'), undefined, new AbortController().signal)
    ).toMatchObject({ bitDepth: undefined, channels: undefined });
  } finally {
    await removeTestDirectory(directory);
  }
});
it.each(['.exr', '.pfm'])(
  'does not report the ImageMagick working precision as %s source depth',
  async (extension) => {
    vi.mocked(runTool).mockResolvedValue({ stdout: '320|200|16|RGB|rgb 3.0||', stderr: '' });
    expect(
      await inspectImageMetadata(
        file(`C:\\image${extension}`, extension),
        'magick.exe',
        new AbortController().signal
      )
    ).toMatchObject({ width: 320, height: 200, bitDepth: undefined, channels: 3 });
    expect(vi.mocked(runTool).mock.calls[0][1]).toContain('-ping');
  }
);
it('reports native EXR precision only for a uniform channel sample type', async () => {
  const image = file('C:\\image.exr', '.exr');
  const signal = new AbortController().signal;
  vi.mocked(runTool)
    .mockResolvedValueOnce({ stdout: '320|200|16|RGB|rgba 4.0||', stderr: '' })
    .mockResolvedValueOnce({
      stdout: 'image.exr : 320 x 200, 4 channel, half openexr',
      stderr: ''
    });
  expect(await inspectImageMetadata(image, 'magick.exe', signal)).toMatchObject({
    bitDepth: 16,
    sampleType: 'floating-point'
  });
  vi.mocked(runTool)
    .mockResolvedValueOnce({ stdout: '320|200|16|RGB|rgba 4.0||', stderr: '' })
    .mockResolvedValueOnce({
      stdout: 'image.exr : 320 x 200, 4 channel, half/half/half/float openexr',
      stderr: ''
    });
  const mixed = await inspectImageMetadata(image, 'magick.exe', signal);
  expect(mixed.bitDepth).toBeUndefined();
  expect(mixed.sampleType).toBeUndefined();
  vi.mocked(runTool)
    .mockResolvedValueOnce({ stdout: '320|200|16|RGB|rgba 4.0||', stderr: '' })
    .mockResolvedValueOnce({
      stdout:
        'Reading C:\\4 channel, half openexr\\image.exr\nimage.exr : 320 x 200, 4 channel, half/float openexr',
      stderr: ''
    });
  const misleadingName = await inspectImageMetadata(image, 'magick.exe', signal);
  expect(misleadingName.bitDepth).toBeUndefined();
});
it('identifies JPEG XR inputs that require automatic output precision even with an ICC profile', async () => {
  vi.mocked(runTool).mockResolvedValueOnce({
    stdout: JSON.stringify({ width: 64, height: 32, bitDepth: 32, linear: true, hasIcc: true }),
    stderr: ''
  });
  expect(
    await inspectImageMetadata(
      file('C:\\image.jxr', '.jxr'),
      'magick.exe',
      new AbortController().signal
    )
  ).toMatchObject({ bitDepth: 32, hasIcc: true, requiresAutoBitDepth: true });
});
it.each(['missing helper', 'inspector timeout'])(
  'keeps known EXR dimensions when the optional precision lookup fails: %s',
  async (reason) => {
    vi.mocked(runTool)
      .mockResolvedValueOnce({ stdout: '320|200|16|RGB|rgba 4.0||', stderr: '' })
      .mockRejectedValueOnce(new Error(reason));
    const metadata = await inspectImageMetadata(
      file('C:\\image.exr', '.exr'),
      'magick.exe',
      new AbortController().signal
    );
    expect(metadata).toMatchObject({ width: 320, height: 200, channels: 4 });
    expect(metadata.bitDepth).toBeUndefined();
    expect(metadata.sampleType).toBeUndefined();
  }
);
it.each([
  [Object.assign(new Error('private image'), { code: 'ENOENT' }), 'missing'],
  [Object.assign(new Error('private image'), { code: 'EBUSY' }), 'busy'],
  [Object.assign(new Error('private image'), { code: 'EACCES' }), 'access was denied'],
  [new Error('cache resources exhausted at private image'), 'limit'],
  [new Error('Image tool timed out'), 'timed out'],
  [new Error('Gain-map preview is not supported'), 'gain maps'],
  [new Error('unsupported private image'), 'not supported'],
  [new Error('untrusted stderr private image'), 'could not be read']
])('reports controlled failures without copying decoder diagnostics', (error, expected) => {
  const message = inspectionFailure(error, 'Preview');
  expect(message).toContain(expected);
  expect(message).not.toContain('private');
  expect(message.length).toBeLessThan(150);
});

it('distinguishes preview cache, memory, disk-space and thumbnail output failures', () => {
  expect(inspectionFailure(new Error('cache resources exhausted `private.png`'), 'Preview')).toBe(
    'Preview unavailable: the decoder exhausted its temporary pixel-cache allowance. It did not identify a specific cache limit.'
  );
  expect(
    inspectionFailure(Object.assign(new Error('private'), { code: 'ENOSPC' }), 'Preview')
  ).toBe('Preview unavailable: the temporary drive is out of space.');
  expect(inspectionFailure(new Error('memory allocation failed'), 'Preview')).toBe(
    'Preview unavailable: the decoder could not allocate memory.'
  );
  expect(inspectionFailure(new Error('Thumbnail exceeds size limit.'), 'Preview')).toBe(
    'Preview unavailable: the generated thumbnail exceeds the 256 KiB output limit.'
  );
  expect(inspectionFailure(new Error('disk limit exceeded'), 'Preview')).toBe(
    'Preview unavailable: the decoder exceeded its temporary disk-cache limit.'
  );
});
