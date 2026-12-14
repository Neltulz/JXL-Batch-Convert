import { describe, expect, it } from 'vitest';
import { deflateSync } from 'node:zlib';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import {
  inspectExrHeader,
  prepareExr,
  verifyExrAlphaOutput,
  exrFloatEncodingArguments
} from '../src/main/conversion/exr';
import { encoderArguments } from '../src/main/conversion/arguments';
import { runTool } from '../src/main/conversion/encoder';
import { verifyJxrOutput } from '../src/main/conversion/jxr';
import { BatchService } from '../src/main/conversion/batch';
import { FileCatalog } from '../src/main/files/catalog';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';
import { identifyFile } from '../src/main/conversion/source-identity';
import { exrLinearColors, verifyExrColorOutput } from '../src/main/conversion/exr-color';

function exrFixture(
  channels = ['B', 'G', 'R'],
  color = true,
  attributes: [string, string, Buffer][] = []
): Buffer {
  const z = (s: string) => Buffer.from(`${s}\0`);
  const i32 = (n: number) => {
    const b = Buffer.alloc(4);
    b.writeInt32LE(n);
    return b;
  };
  const f32 = (n: number) => {
    const b = Buffer.alloc(4);
    b.writeFloatLE(n);
    return b;
  };
  const attr = (name: string, type: string, v: Buffer) =>
    Buffer.concat([z(name), z(type), i32(v.length), v]);
  const channelList = Buffer.concat([
    ...channels.map((name) => Buffer.concat([z(name), i32(2), Buffer.alloc(4), i32(1), i32(1)])),
    Buffer.alloc(1)
  ]);
  const box = Buffer.concat([i32(0), i32(0), i32(1), i32(1)]);
  const header = Buffer.concat([
    Buffer.from([0x76, 0x2f, 0x31, 0x01, 2, 0, 0, 0]),
    attr('channels', 'chlist', channelList),
    attr('compression', 'compression', Buffer.from([0])),
    attr('dataWindow', 'box2i', box),
    attr('displayWindow', 'box2i', box),
    attr('lineOrder', 'lineOrder', Buffer.from([0])),
    attr('pixelAspectRatio', 'float', f32(1)),
    attr('screenWindowCenter', 'v2f', Buffer.concat([f32(0), f32(0)])),
    attr('screenWindowWidth', 'float', f32(1)),
    ...(color
      ? [
          attr(
            'chromaticities',
            'chromaticities',
            Buffer.concat([0.64, 0.33, 0.3, 0.6, 0.15, 0.06, 0.3127, 0.329].map(f32))
          )
        ]
      : []),
    ...attributes.map(([name, type, value]) => attr(name, type, value)),
    Buffer.alloc(1)
  ]);
  const rows = [0, 1].map((row) =>
    Buffer.concat([
      i32(row),
      i32(channels.length * 8),
      ...channels
        .map((name) => name.split('.').at(-1))
        .flatMap((name) => [
          f32(name === 'A' ? 1 : name === 'B' ? 2 : name === 'G' ? 0.5 : -0.25),
          f32(name === 'A' ? 1 : name === 'B' ? 2 : name === 'G' ? 0.5 : -0.25)
        ])
    ])
  );
  const offsets = Buffer.alloc(16);
  offsets.writeBigUInt64LE(BigInt(header.length + 16));
  offsets.writeBigUInt64LE(BigInt(header.length + 16 + rows[0].length), 8);
  return Buffer.concat([header, offsets, ...rows]);
}

function compressedSampleFixture(
  sample: number,
  half: boolean,
  channels = ['B', 'G', 'R']
): Buffer {
  const image = exrFixture(channels);
  const rowStart = image.length - 2 * (8 + channels.length * 8);
  const header = Buffer.from(image.subarray(0, rowStart - 16));
  const compression =
    header.indexOf(Buffer.from('compression\0compression\0')) +
    Buffer.byteLength('compression\0compression\0') +
    4;
  header[compression] = 3;
  if (half)
    for (const name of channels) {
      const channel = header.indexOf(Buffer.from(`${name}\0`), 8);
      header.writeInt32LE(1, channel + 2);
    }
  const raw = Buffer.alloc(channels.length * (half ? 8 : 16));
  if (half) raw.writeUInt16LE(sample, 0);
  else raw.writeFloatLE(sample, 0);
  const reordered = Buffer.alloc(raw.length);
  for (let i = 0; i < raw.length; i++)
    reordered[i % 2 ? raw.length / 2 + Math.floor(i / 2) : i / 2] = raw[i];
  for (let i = reordered.length - 1; i > 0; i--)
    reordered[i] = (reordered[i] - reordered[i - 1] + 128) & 255;
  const compressed = deflateSync(reordered);
  const packed = compressed.length < raw.length ? compressed : raw;
  const table = Buffer.alloc(8),
    chunk = Buffer.alloc(8);
  table.writeBigUInt64LE(BigInt(header.length + 8));
  chunk.writeInt32LE(packed.length, 4);
  return Buffer.concat([header, table, chunk, packed]);
}

it('requires supported channels, windows, and explicit color metadata', () => {
  expect(inspectExrHeader(exrFixture())).toEqual({
    width: 2,
    height: 2,
    alpha: false,
    colorSpace: 'linear-srgb'
  });
  expect(inspectExrHeader(exrFixture(['A', 'B', 'G', 'R'])).alpha).toBe(true);
  expect(() => inspectExrHeader(exrFixture(['B', 'G', 'R', 'Z']))).toThrow(/additional channels/);
  expect(() => inspectExrHeader(exrFixture(['B', 'G', 'R'], false))).toThrow(/chromaticities/);
  try {
    inspectExrHeader(exrFixture(['B', 'G', 'R'], false));
    throw new Error('Expected color review');
  } catch (error) {
    expect(error).toMatchObject({ reviewIssue: 'exr-missing-color' });
  }
  expect(inspectExrHeader(exrFixture(['B', 'G', 'R'], false), true).width).toBe(2);
  expect(inspectExrHeader(exrFixture(['B', 'G', 'R'], false), true).assumedColor).toBe(true);
  expect(inspectExrHeader(exrFixture(), true).assumedColor).toBeUndefined();
  const shiftedWindow = exrFixture();
  const windowValue =
    shiftedWindow.indexOf(Buffer.from('dataWindow\0box2i\0')) +
    Buffer.byteLength('dataWindow\0box2i\0') +
    4;
  shiftedWindow.writeInt32LE(1, windowValue);
  expect(() => inspectExrHeader(shiftedWindow)).toThrow(/windows must match/);
  const wrongPrimaries = exrFixture();
  const chromaValue =
    wrongPrimaries.indexOf(Buffer.from('chromaticities\0chromaticities\0')) +
    Buffer.byteLength('chromaticities\0chromaticities\0') +
    4;
  wrongPrimaries.writeFloatLE(0.7, chromaValue);
  expect(() => inspectExrHeader(wrongPrimaries, true)).toThrow(/chromaticities/);
  const nonSquare = exrFixture();
  const aspect =
    nonSquare.indexOf(Buffer.from('pixelAspectRatio\0float\0')) +
    Buffer.byteLength('pixelAspectRatio\0float\0') +
    4;
  nonSquare.writeFloatLE(2, aspect);
  expect(() => inspectExrHeader(nonSquare)).toThrow(/pixel aspect/);
  nonSquare.writeFloatLE(0.99999994, aspect);
  expect(inspectExrHeader(nonSquare).normalizedPixelAspect).toBe(0.9999999403953552);
  nonSquare.writeFloatLE(1.00001, aspect);
  expect(() => inspectExrHeader(nonSquare)).toThrow(/pixel aspect/);
  nonSquare.writeFloatLE(NaN, aspect);
  expect(() => inspectExrHeader(nonSquare)).toThrow(/pixel aspect/);
  const image = exrFixture();
  const chromaStart = image.indexOf(Buffer.from('chromaticities\0chromaticities\0'));
  const headerEnd = chromaStart + Buffer.byteLength('chromaticities\0chromaticities\0') + 4 + 32;
  const neutral = Buffer.concat([
    Buffer.from('adoptedNeutral\0v2f\0'),
    Buffer.from([8, 0, 0, 0]),
    Buffer.alloc(8)
  ]);
  neutral.writeFloatLE(0.4, neutral.length - 8);
  neutral.writeFloatLE(0.329, neutral.length - 4);
  expect(() =>
    inspectExrHeader(
      Buffer.concat([image.subarray(0, headerEnd), neutral, image.subarray(headerEnd)])
    )
  ).toThrow(/adopted neutral/);
  for (const name of ['iccProfile', 'acesImageContainerFlag', 'renderingTransform']) {
    const attribute = Buffer.concat([
      Buffer.from(`${name}\0string\0`),
      Buffer.from([1, 0, 0, 0, 1])
    ]);
    const conflicting = Buffer.concat([
      image.subarray(0, headerEnd),
      attribute,
      image.subarray(headerEnd)
    ]);
    expect(() => inspectExrHeader(conflicting, true)).toThrow(/color attribute/);
  }
  const whiteLuminance = Buffer.concat([
    Buffer.from('whiteLuminance\0float\0'),
    Buffer.from([4, 0, 0, 0]),
    Buffer.from([0, 0, 0xc8, 0x42]) // 100 nits per unit
  ]);
  expect(() =>
    inspectExrHeader(
      Buffer.concat([image.subarray(0, headerEnd), whiteLuminance, image.subarray(headerEnd)]),
      true
    )
  ).toThrow(/whiteLuminance/);
});

it('recognizes a single R channel without guessing a layered channel', () => {
  expect(inspectExrHeader(exrFixture(['R'], false))).toMatchObject({
    singleChannel: true,
    alpha: false
  });
  expect(() => inspectExrHeader(exrFixture(['R', 'Z'], false))).toThrow(/additional channels/);
});

it.skipIf(process.platform !== 'win32' || !existsSync(resolve('bin/imagemagick/magick.exe')))(
  'converts single-channel float samples to linear RGB and preserves the original',
  async () => {
    const dir = await mkdtemp(join(tmpdir(), 'exr-single-channel-'));
    try {
      const source = join(dir, 'source.exr');
      const original = exrFixture(['R'], false);
      await writeFile(source, original);
      const bin = resolve('bin');
      const files = await new FileCatalog().add([source]);
      const events: ConversionEvent[] = [];
      const batch = new BatchService(
        (event) => events.push(event),
        undefined,
        { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
        join(bin, 'imagemagick/magick.exe')
      );
      batch.configureOriginals({
        journalDirectory: join(dir, 'journal'),
        quiesceSource: async () => () => {}
      });
      await batch.run(files, {
        ...defaultSettings(join(bin, 'cjxl.exe')),
        outputMode: 'specific',
        outputDir: join(dir, 'out'),
        distance: 0,
        effort: 4,
        originalAction: 'delete',
        protectOriginals: false,
        keepOriginalIfNotSmaller: false
      });
      const success = events.find((event) => event.type === 'file' && event.status === 'success');
      expect(success, JSON.stringify(events)).toMatchObject({ original: { status: 'kept' } });
      if (!success || success.type !== 'file' || !success.outputPath)
        throw new Error(JSON.stringify(events));
      const output = join(dir, 'decoded.pfm');
      await runTool(
        join(bin, 'djxl.exe'),
        [success.outputPath, output],
        AbortSignal.timeout(12000)
      );
      const bytes = await readFile(output);
      const header = /^PF\s+\d+\s+\d+\s+(-?\d+(?:\.\d+)?)\s/.exec(
        bytes.subarray(0, 100).toString('latin1')
      )!;
      for (let i = 0; i < 12; i++)
        expect(
          Number(header[1]) < 0
            ? bytes.readFloatLE(header[0].length + i * 4)
            : bytes.readFloatBE(header[0].length + i * 4)
        ).toBe(-0.25);
      expect(await readFile(source)).toEqual(original);
    } finally {
      await rm(dir, { recursive: true, force: true });
    }
  },
  60000
);

describe.skipIf(process.platform !== 'win32' || !existsSync(resolve('bin/imagemagick/magick.exe')))(
  'EXR native decoding',
  () => {
    it('keeps neutral RGB float intermediates as RGB instead of grayscale PFM', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'exr-neutral-rgb-'));
      let prepared: Awaited<ReturnType<typeof prepareExr>> | undefined;
      try {
        const image = exrFixture();
        const rows = image.length - 64;
        for (let row = 0; row < 2; row++)
          for (let sample = 0; sample < 6; sample++)
            image.writeFloatLE(0.25, rows + row * 32 + 8 + sample * 4);
        const source = join(directory, 'neutral.exr');
        await writeFile(source, image);
        prepared = await prepareExr(
          source,
          resolve('bin/imagemagick/magick.exe'),
          1,
          AbortSignal.timeout(12000)
        );
        expect((await readFile(prepared.path)).subarray(0, 2).toString()).toBe('PF');
      } finally {
        await prepared?.cleanup();
        await rm(directory, { recursive: true, force: true });
      }
    });
    it('holds fixed-depth EXR for per-file settings review and accepts an approved Auto override', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'exr-depth-review-'));
      try {
        const source = join(directory, 'source.exr');
        const original = exrFixture();
        await writeFile(source, original);
        const files = await new FileCatalog().add([source]);
        const events: ConversionEvent[] = [];
        const bin = resolve('bin');
        const batch = new BatchService(
          (event) => events.push(event),
          undefined,
          { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
          join(bin, 'imagemagick/magick.exe')
        );
        const settings = {
          ...defaultSettings(join(bin, 'cjxl.exe')),
          outputMode: 'specific' as const,
          outputDir: join(directory, 'out'),
          outputBitDepth: 16 as const,
          effort: 1,
          originalAction: 'keep' as const
        };
        await batch.run(files, settings);
        expect(events).toContainEqual(
          expect.objectContaining({
            type: 'file',
            status: 'needs-review',
            reviewIssue: 'floating-point-bit-depth'
          })
        );
        expect(events.at(-1)).toMatchObject({
          type: 'finished',
          summary: { failed: 0, needsReview: 1 }
        });
        expect(await readFile(source)).toEqual(original);
        files[0].encodingOverrides = { outputBitDepth: 'auto' };
        files[0].reviewedSourceIdentity = await identifyFile(source, AbortSignal.timeout(12000));
        events.length = 0;
        await batch.run(files, settings);
        expect(events.at(-1), JSON.stringify(events)).toMatchObject({
          type: 'finished',
          summary: { succeeded: 1, failed: 0, needsReview: 0 }
        });
      } finally {
        await rm(directory, { recursive: true, force: true });
      }
    });
    it('holds low-effort lossless EXR for review and converts with the approved per-file effort', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'exr-effort-review-'));
      try {
        const source = join(directory, 'source.exr');
        const original = exrFixture(['A', 'B', 'G', 'R']);
        original.writeFloatLE(0.123456789, original.length - 80 + 8);
        await writeFile(source, original);
        const files = await new FileCatalog().add([source]);
        const events: ConversionEvent[] = [];
        const bin = resolve('bin');
        const batch = new BatchService(
          (event) => events.push(event),
          undefined,
          { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
          join(bin, 'imagemagick/magick.exe')
        );
        const settings = {
          ...defaultSettings(join(bin, 'cjxl.exe')),
          distance: 0,
          effort: 1,
          outputMode: 'specific' as const,
          outputDir: join(directory, 'out'),
          originalAction: 'keep' as const
        };
        await batch.run(files, settings);
        expect(events).toContainEqual(
          expect.objectContaining({
            type: 'file',
            status: 'needs-review',
            reviewIssue: 'exr-lossless-effort'
          })
        );
        expect(await readFile(source)).toEqual(original);
        files[0].encodingOverrides = { effort: 4 };
        files[0].reviewedSourceIdentity = await identifyFile(source, AbortSignal.timeout(12000));
        events.length = 0;
        await batch.run(files, settings);
        expect(events.at(-1), JSON.stringify(events)).toMatchObject({
          type: 'finished',
          summary: { succeeded: 1, failed: 0, needsReview: 0 }
        });
        expect(await readFile(source)).toEqual(original);
      } finally {
        await rm(directory, { recursive: true, force: true });
      }
    });
    it.each(['global', 'per-file'] as const)(
      'retains untagged EXR originals under a %s color assumption despite deletion settings',
      async (choice) => {
        const directory = await mkdtemp(join(tmpdir(), 'exr-assumed-original-'));
        try {
          const source = join(directory, 'untagged.exr');
          const original = exrFixture(['B', 'G', 'R'], false);
          await writeFile(source, original);
          const files = await new FileCatalog().add([source]);
          if (choice === 'per-file') {
            files[0].colorInterpretation = 'linear-srgb';
            files[0].reviewedSourceIdentity = await identifyFile(
              source,
              AbortSignal.timeout(12000)
            );
          }
          const events: ConversionEvent[] = [];
          const bin = resolve('bin');
          const batch = new BatchService(
            (event) => events.push(event),
            undefined,
            { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
            join(bin, 'imagemagick/magick.exe')
          );
          batch.configureOriginals({
            journalDirectory: join(directory, 'journal'),
            quiesceSource: async () => () => {}
          });
          await batch.run(files, {
            ...defaultSettings(join(bin, 'cjxl.exe')),
            exrAssumeSrgb: choice === 'global',
            outputMode: 'specific',
            outputDir: join(directory, 'out'),
            effort: 1,
            originalAction: 'delete',
            protectOriginals: false,
            keepOriginalIfNotSmaller: false
          });
          expect(events.at(-1), JSON.stringify(events)).toMatchObject({
            type: 'finished',
            summary: { succeeded: 1, failed: 0 }
          });
          expect(events).toContainEqual(
            expect.objectContaining({
              type: 'file',
              status: 'success',
              original: expect.objectContaining({ status: 'kept' })
            })
          );
          expect(await readFile(source)).toEqual(original);
        } finally {
          await rm(directory, { recursive: true, force: true });
        }
      }
    );
    it.each([0x7c00, 0xfc00, 0x7e00])(
      'rejects compressed HALF non-finite RGB 0x%s',
      async (sample) => {
        const dir = await mkdtemp(join(tmpdir(), 'exr-half-test-'));
        try {
          const source = join(dir, 'input.exr');
          await writeFile(source, compressedSampleFixture(sample, true));
          await expect(
            prepareExr(
              source,
              resolve('bin/imagemagick/magick.exe'),
              1,
              new AbortController().signal
            )
          ).rejects.toThrow(/non-finite/i);
        } finally {
          await rm(dir, { recursive: true, force: true });
        }
      }
    );
    it.each([Infinity, -Infinity, NaN])(
      'rejects compressed FLOAT non-finite RGB %s',
      async (sample) => {
        const dir = await mkdtemp(join(tmpdir(), 'exr-float-test-'));
        try {
          const source = join(dir, 'input.exr');
          await writeFile(source, compressedSampleFixture(sample, false));
          await expect(
            prepareExr(
              source,
              resolve('bin/imagemagick/magick.exe'),
              1,
              new AbortController().signal
            )
          ).rejects.toThrow(/non-finite/i);
        } finally {
          await rm(dir, { recursive: true, force: true });
        }
      }
    );
    it('accepts finite compressed HALF RGB samples', async () => {
      const dir = await mkdtemp(join(tmpdir(), 'exr-half-test-'));
      let result: Awaited<ReturnType<typeof prepareExr>> | undefined;
      try {
        const source = join(dir, 'input.exr');
        await writeFile(source, compressedSampleFixture(0x3c00, true));
        result = await prepareExr(
          source,
          resolve('bin/imagemagick/magick.exe'),
          1,
          new AbortController().signal
        );
        const pfm = await readFile(result.path);
        const match = /^PF\s+\d+\s+\d+\s+(-?\d+(?:\.\d+)?)\s/.exec(
          pfm.subarray(0, 100).toString('latin1')
        )!;
        const values = Array.from({ length: 12 }, (_, i) =>
          Number(match[1]) < 0
            ? pfm.readFloatLE(match[0].length + i * 4)
            : pfm.readFloatBE(match[0].length + i * 4)
        );
        expect(values.filter((value) => value === 1)).toHaveLength(1);
        expect(values.filter((value) => value === 0)).toHaveLength(11);
      } finally {
        await result?.cleanup();
        await rm(dir, { recursive: true, force: true });
      }
    });
    it('preserves spatially distinct float samples in the intermediate', async () => {
      const dir = await mkdtemp(join(tmpdir(), 'exr-spatial-test-'));
      let result: Awaited<ReturnType<typeof prepareExr>> | undefined;
      try {
        const source = join(dir, 'input.exr');
        const image = exrFixture();
        const start = image.length - 64;
        // Blue, green, red channel rows; every position has distinct samples.
        for (let y = 0; y < 2; y++)
          for (let c = 0; c < 3; c++)
            for (let x = 0; x < 2; x++)
              image.writeFloatLE((y * 6 + c * 2 + x + 1) / 16, start + y * 32 + 8 + c * 8 + x * 4);
        await writeFile(source, image);
        result = await prepareExr(
          source,
          resolve('bin/imagemagick/magick.exe'),
          1,
          new AbortController().signal
        );
        const pfm = await readFile(result.path);
        const match = /^PF\s+\d+\s+\d+\s+(-?\d+(?:\.\d+)?)\s/.exec(
          pfm.subarray(0, 100).toString('latin1')
        )!;
        const samples = Array.from({ length: 12 }, (_, i) =>
          Number(match[1]) < 0
            ? pfm.readFloatLE(match[0].length + i * 4)
            : pfm.readFloatBE(match[0].length + i * 4)
        );
        expect(samples).toEqual([11, 9, 7, 12, 10, 8, 5, 3, 1, 6, 4, 2].map((v) => v / 16));
      } finally {
        await result?.cleanup();
        await rm(dir, { recursive: true, force: true });
      }
    });
    it('converts a queued EXR to floating-point JXL while protecting the original', async () => {
      const dir = await mkdtemp(join(tmpdir(), 'exr-batch-test-'));
      try {
        const source = join(dir, 'input.exr');
        const original = exrFixture();
        await writeFile(source, original);
        const files = await new FileCatalog().add([source]);
        expect(files).toHaveLength(1);
        const events: ConversionEvent[] = [];
        const bin = resolve('bin');
        const batch = new BatchService(
          (event) => events.push(event),
          undefined,
          { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
          join(bin, 'imagemagick/magick.exe')
        );
        batch.configureOriginals({
          journalDirectory: join(dir, 'journal'),
          quiesceSource: async () => () => {}
        });
        await batch.run(files, {
          ...defaultSettings(join(bin, 'cjxl.exe')),
          outputMode: 'specific',
          outputDir: join(dir, 'out'),
          effort: 1,
          originalAction: 'move',
          protectedOriginalAction: 'move',
          keepOriginalIfNotSmaller: false
        });
        expect(events.at(-1), JSON.stringify(events)).toMatchObject({
          type: 'finished',
          summary: { succeeded: 1, failed: 0 }
        });
        const success = events.find((event) => event.type === 'file' && event.status === 'success');
        if (!success || success.type !== 'file' || !success.outputPath)
          throw new Error(JSON.stringify(events));
        expect(success.original?.status, JSON.stringify(success.original)).toBe('moved');
        expect(await readFile(join(dir, '_JXLBC_Originals', 'input [original].exr'))).toEqual(
          original
        );
        await expect(readFile(source)).rejects.toMatchObject({ code: 'ENOENT' });
        expect(success.original?.reasons.join(' ')).toMatch(/EXR/);
        const decoded = join(dir, 'decoded.pfm');
        await runTool(
          join(bin, 'djxl.exe'),
          [success.outputPath, decoded],
          new AbortController().signal
        );
        const data = await readFile(decoded);
        const header = /^PF\s+\d+\s+\d+\s+(-?\d+(?:\.\d+)?)\s/.exec(
          data.subarray(0, 100).toString('latin1')
        )!;
        const samples: number[] = [];
        for (let i = header[0].length; i < data.length; i += 4)
          samples.push(Number(header[1]) < 0 ? data.readFloatLE(i) : data.readFloatBE(i));
        expect(samples).toHaveLength(12);
        for (let i = 0; i < samples.length; i += 3) {
          expect(samples[i]).toBeCloseTo(-0.25, 1);
          expect(samples[i + 1]).toBeCloseTo(0.5, 1);
          expect(samples[i + 2]).toBeCloseTo(2, 1);
        }
      } finally {
        await rm(dir, { recursive: true, force: true });
      }
    });
    it('preserves negative and above-one float RGBA values in the intermediate and final lossless output', async () => {
      const dir = await mkdtemp(join(tmpdir(), 'exr-test-'));
      let result: Awaited<ReturnType<typeof prepareExr>> | undefined;
      try {
        const source = join(dir, 'input.exr');
        await writeFile(source, exrFixture(['A', 'B', 'G', 'R']));
        result = await prepareExr(
          source,
          resolve('bin/imagemagick/magick.exe'),
          1,
          new AbortController().signal
        );
        expect(result.path).toMatch(/\.jxl$/);
        await verifyExrAlphaOutput(
          source,
          result.path,
          resolve('bin/imagemagick/magick.exe'),
          new AbortController().signal,
          undefined,
          true
        );
        const output = join(dir, 'output.jxl');
        await runTool(
          resolve('bin/cjxl.exe'),
          [
            ...encoderArguments(
              result.path,
              output,
              {
                ...defaultSettings(resolve('bin/cjxl.exe')),
                distance: 0,
                effort: 4,
                keepInvisible: true
              },
              1
            ),
            ...result.args,
            ...exrFloatEncodingArguments({
              ...defaultSettings(resolve('bin/cjxl.exe')),
              distance: 0,
              effort: 4
            })
          ],
          new AbortController().signal
        );
        await verifyJxrOutput(
          output,
          { ...result.info, bitDepth: 32, linear: true, hasIcc: false },
          resolve('bin/jxlinfo.exe'),
          new AbortController().signal
        );
        await verifyExrAlphaOutput(
          source,
          output,
          resolve('bin/imagemagick/magick.exe'),
          new AbortController().signal,
          undefined,
          true
        );
      } finally {
        await result?.cleanup();
        await rm(dir, { recursive: true, force: true });
      }
    });
    it.each([0, 1])(
      'preserves spatial floating-point alpha and associated RGB at color distance %s',
      async (distance) => {
        const directory = await mkdtemp(join(tmpdir(), 'exr-rgba-exact-'));
        let prepared: Awaited<ReturnType<typeof prepareExr>> | undefined;
        try {
          const source = join(directory, 'rgba.exr');
          const image = exrFixture(['A', 'B', 'G', 'R']);
          const start = image.length - 80;
          const alphas = [0, 0.123456789, 0.5, 1];
          for (let y = 0; y < 2; ++y)
            for (let x = 0; x < 2; ++x) {
              image.writeFloatLE(alphas[y * 2 + x], start + y * 40 + 8 + x * 4);
              // Includes nonzero hidden RGB at alpha zero and negative/HDR associated values.
              for (let c = 1; c < 4; ++c)
                image.writeFloatLE(
                  (y * 6 + x + c * 2) * 0.125 - 0.5,
                  start + y * 40 + 8 + c * 8 + x * 4
                );
            }
          await writeFile(source, image);
          prepared = await prepareExr(
            source,
            resolve('bin/imagemagick/magick.exe'),
            1,
            AbortSignal.timeout(12000)
          );
          await verifyExrAlphaOutput(
            source,
            prepared.path,
            resolve('bin/imagemagick/magick.exe'),
            AbortSignal.timeout(12000),
            undefined,
            true
          );
          const output = join(directory, 'final.jxl');
          await runTool(
            resolve('bin/cjxl.exe'),
            [
              ...encoderArguments(
                prepared.path,
                output,
                {
                  ...defaultSettings(resolve('bin/cjxl.exe')),
                  distance,
                  effort: distance === 0 ? 4 : 1,
                  keepInvisible: true
                },
                1
              ),
              ...prepared.args,
              ...exrFloatEncodingArguments({
                ...defaultSettings(resolve('bin/cjxl.exe')),
                distance,
                effort: distance === 0 ? 4 : 1
              })
            ],
            AbortSignal.timeout(12000)
          );
          await verifyExrAlphaOutput(
            source,
            output,
            resolve('bin/imagemagick/magick.exe'),
            AbortSignal.timeout(12000),
            undefined,
            distance === 0
          );
          expect(await readFile(source)).toEqual(image);
        } finally {
          await prepared?.cleanup();
          await rm(directory, { recursive: true, force: true });
        }
      }
    );
    it('extracts only an explicitly selected RGBA layer and verifies it against the original', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'exr-layer-rgba-'));
      let prepared: Awaited<ReturnType<typeof prepareExr>> | undefined;
      try {
        const source = join(directory, 'layers.exr');
        const image = exrFixture(['Z', 'beauty.A', 'beauty.B', 'beauty.G', 'beauty.R']);
        await writeFile(source, image);
        expect(() => inspectExrHeader(image)).toThrow(/explicit RGB channel selection/);
        prepared = await prepareExr(
          source,
          resolve('bin/imagemagick/magick.exe'),
          1,
          AbortSignal.timeout(12000),
          false,
          { layer: 'beauty' }
        );
        await verifyExrAlphaOutput(
          source,
          prepared.path,
          resolve('bin/imagemagick/magick.exe'),
          AbortSignal.timeout(12000),
          { layer: 'beauty' },
          true
        );
        expect(await readFile(source)).toEqual(image);
      } finally {
        await prepared?.cleanup();
        await rm(directory, { recursive: true, force: true });
      }
    });
    it.each(['acescg', 'linear-rec2020', 'linear-p3'] as const)(
      'preserves tagged %s color and floating-point RGBA through the final lossless encoder',
      async (color) => {
        const directory = await mkdtemp(join(tmpdir(), 'exr-tagged-rgba-'));
        let prepared: Awaited<ReturnType<typeof prepareExr>> | undefined;
        try {
          const source = join(directory, 'tagged.exr');
          const original = exrFixture(['A', 'B', 'G', 'R']);
          const chroma =
            original.indexOf(Buffer.from('chromaticities\0chromaticities\0')) +
            Buffer.byteLength('chromaticities\0chromaticities\0') +
            4;
          exrLinearColors[color].chromaticities.forEach((value, i) =>
            original.writeFloatLE(value, chroma + i * 4)
          );
          original.writeFloatLE(0.123456789, original.length - 80 + 8);
          original.writeFloatLE(0, original.length - 80 + 12);
          await writeFile(source, original);
          prepared = await prepareExr(
            source,
            resolve('bin/imagemagick/magick.exe'),
            1,
            AbortSignal.timeout(12000)
          );
          expect(prepared.info.colorSpace).toBe(color);
          const output = join(directory, 'final.jxl');
          const settings = {
            ...defaultSettings(resolve('bin/cjxl.exe')),
            distance: 0,
            effort: 4,
            keepInvisible: true
          };
          await runTool(
            settings.cjxlPath,
            [
              ...encoderArguments(prepared.path, output, settings, 1),
              ...prepared.args,
              ...exrFloatEncodingArguments(settings)
            ],
            AbortSignal.timeout(12000)
          );
          await verifyExrColorOutput(
            output,
            color,
            resolve('bin/jxlinfo.exe'),
            AbortSignal.timeout(12000)
          );
          await verifyExrAlphaOutput(
            source,
            output,
            resolve('bin/imagemagick/magick.exe'),
            AbortSignal.timeout(12000),
            undefined,
            true
          );
          expect(await readFile(source)).toEqual(original);
        } finally {
          await prepared?.cleanup();
          await rm(directory, { recursive: true, force: true });
        }
      }
    );
    it.each(
      (['acescg', 'linear-rec2020', 'linear-p3'] as const).flatMap((color) =>
        [false, true].flatMap((alpha) => [false, true].map((tagged) => ({ color, alpha, tagged })))
      )
    )(
      'batch converts $color alpha=$alpha tagged=$tagged with verified source-space pixels',
      async ({ color, alpha, tagged }) => {
        const directory = await mkdtemp(join(tmpdir(), 'exr-wide-batch-'));
        try {
          const source = join(directory, 'source.exr');
          const original = exrFixture(alpha ? ['A', 'B', 'G', 'R'] : ['B', 'G', 'R'], tagged);
          if (tagged) {
            const chroma =
              original.indexOf(Buffer.from('chromaticities\0chromaticities\0')) +
              Buffer.byteLength('chromaticities\0chromaticities\0') +
              4;
            exrLinearColors[color].chromaticities.forEach((value, i) =>
              original.writeFloatLE(value, chroma + i * 4)
            );
          }
          if (alpha) original.writeFloatLE(0.123456789, original.length - 80 + 8);
          await writeFile(source, original);
          const files = await new FileCatalog().add([source]);
          if (!tagged) {
            files[0].colorInterpretation = color;
            files[0].reviewedSourceIdentity = await identifyFile(
              source,
              AbortSignal.timeout(12000)
            );
          }
          const bin = resolve('bin');
          const events: ConversionEvent[] = [];
          const batch = new BatchService(
            (event) => events.push(event),
            undefined,
            { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
            join(bin, 'imagemagick/magick.exe')
          );
          await batch.run(files, {
            ...defaultSettings(join(bin, 'cjxl.exe')),
            distance: 0,
            effort: 4,
            keepInvisible: true,
            outputMode: 'specific',
            outputDir: join(directory, 'out'),
            originalAction: 'keep'
          });
          expect(events.at(-1), JSON.stringify(events)).toMatchObject({
            type: 'finished',
            summary: { succeeded: 1, failed: 0, needsReview: 0 }
          });
          const success = events.find(
            (event) => event.type === 'file' && event.status === 'success'
          );
          if (!success || success.type !== 'file' || !success.outputPath)
            throw new Error(JSON.stringify(events));
          await verifyExrColorOutput(
            success.outputPath,
            color,
            join(bin, 'jxlinfo.exe'),
            AbortSignal.timeout(12000)
          );
          if (alpha)
            await verifyExrAlphaOutput(
              source,
              success.outputPath,
              join(bin, 'imagemagick/magick.exe'),
              AbortSignal.timeout(12000),
              undefined,
              true
            );
          else {
            const decoded = join(directory, 'decoded.pfm');
            await runTool(
              join(bin, 'djxl.exe'),
              [success.outputPath, decoded],
              AbortSignal.timeout(12000)
            );
            const bytes = await readFile(decoded);
            const header = /^PF\s+\d+\s+\d+\s+(-?\d+(?:\.\d+)?)\s/.exec(
              bytes.subarray(0, 100).toString('latin1')
            )!;
            const samples = Array.from({ length: 12 }, (_, i) =>
              Number(header[1]) < 0
                ? bytes.readFloatLE(header[0].length + i * 4)
                : bytes.readFloatBE(header[0].length + i * 4)
            );
            expect(samples).toEqual(Array.from({ length: 4 }, () => [-0.25, 0.5, 2]).flat());
          }
          expect(await readFile(source)).toEqual(original);
        } finally {
          await rm(directory, { recursive: true, force: true });
        }
      }
    );
    it('converts selected layered RGBA while retaining the original despite destructive global settings', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'exr-layer-protection-'));
      try {
        const source = join(directory, 'layers.exr');
        const original = exrFixture(['Z', 'beauty.A', 'beauty.B', 'beauty.G', 'beauty.R']);
        await writeFile(source, original);
        const files = await new FileCatalog().add([source]);
        files[0].exrSelection = { layer: 'beauty' };
        files[0].reviewedSourceIdentity = await identifyFile(source, AbortSignal.timeout(12000));
        const events: ConversionEvent[] = [];
        const bin = resolve('bin');
        const batch = new BatchService(
          (event) => events.push(event),
          undefined,
          { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
          join(bin, 'imagemagick/magick.exe')
        );
        batch.configureOriginals({
          journalDirectory: join(directory, 'journal'),
          quiesceSource: async () => () => {}
        });
        await batch.run(files, {
          ...defaultSettings(join(bin, 'cjxl.exe')),
          outputMode: 'specific',
          outputDir: join(directory, 'out'),
          effort: 4,
          distance: 0,
          keepInvisible: true,
          originalAction: 'delete',
          protectOriginals: false,
          keepOriginalIfNotSmaller: false
        });
        expect(events.at(-1), JSON.stringify(events)).toMatchObject({
          type: 'finished',
          summary: { succeeded: 1, failed: 0 }
        });
        const success = events.find((event) => event.type === 'file' && event.status === 'success');
        if (!success || success.type !== 'file' || !success.outputPath)
          throw new Error(JSON.stringify(events));
        expect(success.original?.status).toBe('kept');
        await verifyExrAlphaOutput(
          source,
          success.outputPath,
          join(bin, 'imagemagick/magick.exe'),
          AbortSignal.timeout(12000),
          { layer: 'beauty' },
          true
        );
        expect(await readFile(source)).toEqual(original);
      } finally {
        await rm(directory, { recursive: true, force: true });
      }
    });
    it('rejects ambiguous alpha association metadata before creating a conversion intermediate', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'exr-alpha-association-'));
      try {
        const source = join(directory, 'straight.exr');
        const original = exrFixture(['A', 'B', 'G', 'R'], true, [
          ['oiio:UnassociatedAlpha', 'int', Buffer.from([1, 0, 0, 0])]
        ]);
        await writeFile(source, original);
        await expect(
          prepareExr(source, resolve('bin/imagemagick/magick.exe'), 1, AbortSignal.timeout(12000))
        ).rejects.toThrow(/alpha association metadata/);
        await expect(
          runTool(resolve('bin/exr-alpha.exe'), [source], AbortSignal.timeout(12000))
        ).rejects.toThrow(/alpha association metadata/);
        expect(await readFile(source)).toEqual(original);
      } finally {
        await rm(directory, { recursive: true, force: true });
      }
    });
    it('preserves an EXR with nearly square pixels even when protection is disabled', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'exr-aspect-protection-'));
      try {
        const source = join(directory, 'aspect.exr');
        const original = exrFixture(['A', 'B', 'G', 'R'], true);
        const index =
          original.indexOf(Buffer.from('pixelAspectRatio\0float\0')) +
          Buffer.byteLength('pixelAspectRatio\0float\0') +
          4;
        original.writeFloatLE(0.99999994, index);
        await writeFile(source, original);
        const events: ConversionEvent[] = [];
        const bin = resolve('bin');
        const batch = new BatchService(
          (event) => events.push(event),
          undefined,
          { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
          join(bin, 'imagemagick/magick.exe')
        );
        batch.configureOriginals({
          journalDirectory: join(directory, 'journal'),
          quiesceSource: async () => () => {}
        });
        await batch.run(await new FileCatalog().add([source]), {
          ...defaultSettings(join(bin, 'cjxl.exe')),
          outputMode: 'specific',
          outputDir: join(directory, 'out'),
          effort: 4,
          distance: 0,
          originalAction: 'delete',
          protectOriginals: false,
          keepOriginalIfNotSmaller: false
        });
        const success = events.find((event) => event.type === 'file' && event.status === 'success');
        expect(success, JSON.stringify(events)).toMatchObject({ original: { status: 'kept' } });
        expect(await readFile(source)).toEqual(original);
      } finally {
        await rm(directory, { recursive: true, force: true });
      }
    });
    it('preserves a clamped original even when original protection is disabled', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'exr-clamped-protection-'));
      try {
        const source = join(directory, 'alpha.exr');
        const original = exrFixture(['A', 'B', 'G', 'R'], true);
        original.writeFloatLE(1.000001, original.length - 2 * (8 + 32) + 8);
        await writeFile(source, original);
        const files = await new FileCatalog().add([source]);
        const events: ConversionEvent[] = [];
        const bin = resolve('bin');
        const batch = new BatchService(
          (event) => events.push(event),
          undefined,
          { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
          join(bin, 'imagemagick/magick.exe')
        );
        batch.configureOriginals({
          journalDirectory: join(directory, 'journal'),
          quiesceSource: async () => () => {}
        });
        await batch.run(files, {
          ...defaultSettings(join(bin, 'cjxl.exe')),
          outputMode: 'specific',
          outputDir: join(directory, 'out'),
          effort: 4,
          distance: 0,
          originalAction: 'delete',
          protectOriginals: false,
          keepOriginalIfNotSmaller: false
        });
        const success = events.find((event) => event.type === 'file' && event.status === 'success');
        expect(success, JSON.stringify(events)).toMatchObject({ original: { status: 'kept' } });
        expect(await readFile(source)).toEqual(original);
      } finally {
        await rm(directory, { recursive: true, force: true });
      }
    });
    it.each([1.000001, 1.000010371208191, -0.000001])(
      'clamps tiny EXR alpha deviations and reports the correction',
      async (alpha) => {
        const dir = await mkdtemp(join(tmpdir(), 'exr-alpha-rounding-'));
        try {
          const source = join(dir, 'alpha.exr');
          const image = exrFixture(['A', 'B', 'G', 'R']);
          image.writeFloatLE(alpha, image.length - 2 * (8 + 32) + 8);
          await writeFile(source, image);
          const prepared = await prepareExr(
            source,
            resolve('bin/imagemagick/magick.exe'),
            1,
            new AbortController().signal
          );
          try {
            expect(prepared.alphaClamped).toBe(true);
            await verifyExrAlphaOutput(
              source,
              prepared.path,
              resolve('bin/imagemagick/magick.exe'),
              new AbortController().signal
            );
          } finally {
            await prepared.cleanup();
          }
        } finally {
          await rm(dir, { recursive: true, force: true });
        }
      }
    );
    it.each([2, -1, 1.001, -0.001, NaN, Infinity])(
      'rejects unsupported EXR alpha %s before encoding',
      async (alpha) => {
        const dir = await mkdtemp(join(tmpdir(), 'exr-test-'));
        try {
          const source = join(dir, 'alpha.exr');
          const image = exrFixture(['A', 'B', 'G', 'R']);
          image.writeFloatLE(alpha, image.length - 2 * (8 + 32) + 8);
          await writeFile(source, image);
          await expect(
            prepareExr(
              source,
              resolve('bin/imagemagick/magick.exe'),
              1,
              new AbortController().signal
            )
          ).rejects.toThrow(/alpha must be finite/i);
        } finally {
          await rm(dir, { recursive: true, force: true });
        }
      }
    );
    it.each([0, 0.5, 1, 2])('checks original alpha %s in ZIP-compressed EXR', async (alpha) => {
      const dir = await mkdtemp(join(tmpdir(), 'exr-test-'));
      let result: Awaited<ReturnType<typeof prepareExr>> | undefined;
      try {
        const source = join(dir, 'compressed.exr');
        const image = exrFixture(['A', 'B', 'G', 'R']);
        const c =
          image.indexOf(Buffer.from('compression\0compression\0')) +
          Buffer.byteLength('compression\0compression\0') +
          4;
        image[c] = 3;
        const rowStart = image.length - 80;
        image.writeFloatLE(alpha, rowStart + 8);
        const raw = Buffer.concat([
          image.subarray(rowStart + 8, rowStart + 40),
          image.subarray(rowStart + 48)
        ]);
        const reordered = Buffer.alloc(raw.length);
        for (let i = 0; i < raw.length; i++)
          reordered[i % 2 ? raw.length / 2 + Math.floor(i / 2) : i / 2] = raw[i];
        for (let i = reordered.length - 1; i > 0; i--)
          reordered[i] = (reordered[i] - reordered[i - 1] + 128) & 255;
        const packed = deflateSync(reordered);
        const header = image.subarray(0, rowStart - 16);
        const table = Buffer.alloc(8),
          chunk = Buffer.alloc(8);
        table.writeBigUInt64LE(BigInt(header.length + 8));
        chunk.writeInt32LE(0);
        chunk.writeInt32LE(packed.length, 4);
        await writeFile(source, Buffer.concat([header, table, chunk, packed]));
        const promise = prepareExr(
          source,
          resolve('bin/imagemagick/magick.exe'),
          1,
          new AbortController().signal
        );
        if (alpha <= 1) {
          result = await promise;
          await verifyExrAlphaOutput(
            source,
            result.path,
            resolve('bin/imagemagick/magick.exe'),
            AbortSignal.timeout(12000),
            undefined,
            true
          );
        } else await expect(promise).rejects.toThrow(/alpha must be finite/);
      } finally {
        await result?.cleanup();
        await rm(dir, { recursive: true, force: true });
      }
    });
    it.each([0, 0x3555, 0x3800, 0x3c00])(
      'preserves compressed HALF alpha 0x%s exactly as float',
      async (sample) => {
        const directory = await mkdtemp(join(tmpdir(), 'exr-half-alpha-'));
        let prepared: Awaited<ReturnType<typeof prepareExr>> | undefined;
        try {
          const source = join(directory, 'half.exr');
          const original = compressedSampleFixture(sample, true, ['A', 'B', 'G', 'R']);
          await writeFile(source, original);
          prepared = await prepareExr(
            source,
            resolve('bin/imagemagick/magick.exe'),
            1,
            AbortSignal.timeout(12000)
          );
          const output = join(directory, 'final.jxl');
          const settings = {
            ...defaultSettings(resolve('bin/cjxl.exe')),
            distance: 0,
            effort: 4,
            keepInvisible: true
          };
          await runTool(
            settings.cjxlPath,
            [
              ...encoderArguments(prepared.path, output, settings, 1),
              ...prepared.args,
              ...exrFloatEncodingArguments(settings)
            ],
            AbortSignal.timeout(12000)
          );
          await verifyExrAlphaOutput(
            source,
            output,
            resolve('bin/imagemagick/magick.exe'),
            AbortSignal.timeout(12000),
            undefined,
            true
          );
          expect(await readFile(source)).toEqual(original);
        } finally {
          await prepared?.cleanup();
          await rm(directory, { recursive: true, force: true });
        }
      }
    );
    it('rejects non-finite EXR samples', async () => {
      const dir = await mkdtemp(join(tmpdir(), 'exr-test-'));
      try {
        const source = join(dir, 'nan.exr');
        const image = exrFixture();
        image.writeFloatLE(NaN, image.length - 2 * (8 + 24) + 8);
        await writeFile(source, image);
        await expect(
          prepareExr(source, resolve('bin/imagemagick/magick.exe'), 1, new AbortController().signal)
        ).rejects.toThrow(/non-finite/i);
      } finally {
        await rm(dir, { recursive: true, force: true });
      }
    });
  }
);
