import { open, rm } from 'node:fs/promises';
import { createTemporaryDirectory } from './temporary-directory';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { runTool } from './encoder';
import { ColorInterpretationRequired } from './color-interpretation-error';
import type { ExrChannelSelection, Settings } from '../../shared/types';
import { discoverExrChannels } from './exr-channel-discovery';
import { exrChannelSelectionSchema } from '../../shared/exr-selection';
import { resolveExrColor, exrColorEncoding, type ExrLinearColor } from './exr-color';

/** Deliberately narrow OpenEXR header validation before invoking a decoder. */
export function inspectExrHeader(
  data: Buffer,
  assumeSrgb: boolean | ExrLinearColor = false,
  selection?: ExrChannelSelection
): {
  width: number;
  height: number;
  alpha: boolean;
  singleChannel?: true;
  normalizedPixelAspect?: number;
  colorSpace: ExrLinearColor;
  assumedColor?: true;
} {
  if (data.length < 9 || data.readUInt32LE(0) !== 20000630) throw new Error('Invalid EXR file.');
  const version = data.readUInt32LE(4);
  if ((version & 255) !== 2 || (version & ~0x000004ff) !== 0)
    throw new Error('EXR multipart, tiled, deep, or unsupported versions are not supported.');
  let pos = 8;
  const readString = (): string => {
    const end = data.indexOf(0, pos);
    if (end < 0 || end - pos > 255) throw new Error('Invalid EXR header.');
    const value = data.toString('ascii', pos, end);
    pos = end + 1;
    return value;
  };
  const attrs = new Map<string, { type: string; value: Buffer }>();
  while (true) {
    const name = readString();
    if (!name) break;
    const type = readString();
    if (pos + 4 > data.length) throw new Error('Truncated EXR header.');
    const length = data.readUInt32LE(pos);
    pos += 4;
    if (length > data.length - pos || attrs.has(name)) throw new Error('Invalid EXR attribute.');
    attrs.set(name, { type, value: data.subarray(pos, pos + length) });
    pos += length;
  }
  // These attributes can define a different source encoding or a color transform;
  // the untagged-sRGB choice must never override contradictory metadata.
  const conflictingColor = [...attrs.keys()].find((name) =>
    /(?:icc|aces|colorspace|colourspace|renderingtransform|lookmodtransform|ocio)/i.test(name)
  );
  if (conflictingColor)
    throw new Error(`EXR color attribute ${conflictingColor} is not supported.`);
  // whiteLuminance defines the absolute luminance of a linear value of 1.
  // This pipeline currently uses a fixed 80-nit reference, so accepting it
  // would silently change the meaning of files with a different reference.
  if (attrs.has('whiteLuminance'))
    throw new Error('EXR whiteLuminance metadata is not yet supported.');
  const channels = attrs.get('channels');
  if (!channels || channels.type !== 'chlist') throw new Error('Missing EXR channels.');
  const discovery = discoverExrChannels(data);
  if (selection) exrChannelSelectionSchema.parse(selection);
  const group = discovery.groups.find((entry) => entry.layer === (selection?.layer ?? ''));
  const singleChannel =
    !selection && discovery.channels.length === 1 && discovery.channels[0] === 'R';
  if (!singleChannel && (!group || (!selection && group.omittedChannels.length)))
    throw new ColorInterpretationRequired(
      'exr-channels',
      'EXR additional channels or layers require explicit RGB channel selection before conversion.'
    );
  const alpha = group?.channels.length === 4;
  if (alpha && [...attrs.keys()].some((name) => /(?:unassociated|premult|alpha)/i.test(name)))
    throw new Error(
      'EXR alpha association metadata is unsupported; associated alpha cannot be assumed.'
    );
  const window = (name: string): number[] => {
    const attr = attrs.get(name);
    if (!attr || attr.type !== 'box2i' || attr.value.length !== 16)
      throw new Error('Invalid EXR image window.');
    return [0, 4, 8, 12].map((i) => attr.value.readInt32LE(i));
  };
  const box = window('dataWindow'),
    display = window('displayWindow');
  if (
    box.some((v, i) => v !== display[i]) ||
    box[0] !== 0 ||
    box[1] !== 0 ||
    box[2] < 0 ||
    box[3] < 0
  )
    throw new Error('EXR data and display windows must match and start at zero.');
  const aspect = attrs.get('pixelAspectRatio');
  if (
    !aspect ||
    aspect.type !== 'float' ||
    aspect.value.length !== 4 ||
    !Number.isFinite(aspect.value.readFloatLE(0)) ||
    Math.abs(aspect.value.readFloatLE(0) - 1) > 0.000001
  )
    throw new Error('EXR non-square or invalid pixel aspect ratio is not supported.');
  const color = singleChannel
    ? { colorSpace: 'linear-srgb' as const }
    : resolveExrColor(attrs.get('chromaticities'), attrs.get('adoptedNeutral'), assumeSrgb);
  return {
    width: box[2] + 1,
    height: box[3] + 1,
    alpha,
    ...(aspect.value.readFloatLE(0) !== 1
      ? { normalizedPixelAspect: aspect.value.readFloatLE(0) }
      : {}),
    ...(singleChannel ? { singleChannel: true as const } : {}),
    ...color
  };
}

export async function prepareExr(
  input: string,
  executable: string,
  threads: number,
  signal: AbortSignal,
  assumeSrgb: boolean | ExrLinearColor = false,
  selection?: ExrChannelSelection
) {
  const handle = await open(input, 'r');
  let info: ReturnType<typeof inspectExrHeader>;
  try {
    const header = Buffer.alloc(Math.min((await handle.stat()).size, 1024 * 1024));
    await handle.read(header, 0, header.length, 0);
    info = inspectExrHeader(header, assumeSrgb, selection);
  } finally {
    await handle.close();
  }
  const directory = await createTemporaryDirectory('exr');
  const cleanup = async (): Promise<void> => {
    if (
      dirname(resolve(directory)) !== resolve(tmpdir()) ||
      !basename(directory).startsWith('jxl-exr-')
    )
      throw new Error('Invalid EXR temporary directory.');
    await rm(directory, { recursive: true, force: true });
  };
  try {
    const layerArgs = selection ? ['--layer', selection.layer] : [];
    const helper = join(dirname(dirname(executable)), 'exr-alpha.exe');
    if (info.alpha) {
      const path = join(directory, 'decoded.jxl');
      const decoded = await runTool(
        helper,
        [input, ...layerArgs, '--color', info.colorSpace, '--output-jxl', path],
        signal
      );
      return {
        path,
        info,
        alphaClamped: decoded.stdout.split(/\r?\n/).includes('EXR_ALPHA_CLAMPED'),
        args: ['--premultiply=1', '--strip_alpha=0', '--intensity_target=80'],
        cleanup
      };
    }
    await runTool(
      helper,
      [input, ...layerArgs, ...(info.singleChannel ? ['--single-channel'] : [])],
      signal
    );
    const path = join(directory, 'decoded.pfm');
    const prefix = selection?.layer ? `${selection.layer}.` : '';
    // OpenImageIO can explicitly extract a selected RGB group without interpreting alpha.
    if (selection || info.singleChannel) {
      await runTool(
        join(dirname(dirname(executable)), 'oiiotool.exe'),
        [
          '--threads',
          String(threads),
          '--noautocc',
          '--no-autopremult',
          input,
          '--ch',
          info.singleChannel ? 'R,R,R' : ['R', 'G', 'B'].map((name) => prefix + name).join(','),
          '--chnames',
          'R,G,B',
          '-d',
          'float',
          '-o',
          path
        ],
        signal
      );
    } else {
      await runTool(
        executable,
        [
          '-limit',
          'thread',
          String(threads),
          '-limit',
          'memory',
          '512MiB',
          '-limit',
          'map',
          '1GiB',
          `EXR:${input}`,
          '-define',
          'quantum:format=floating-point',
          '-depth',
          '32',
          '-type',
          'TrueColor',
          `PFM:${path}`
        ],
        signal
      );
    }
    const file = await open(path, 'r');
    let match: RegExpExecArray | null;
    try {
      const header = Buffer.alloc(256);
      const result = await file.read(header, 0, 256, 0);
      match = /^PF\s+(\d+)\s+(\d+)\s+(-?\d+(?:\.\d+)?)\s/.exec(
        header.subarray(0, result.bytesRead).toString('latin1')
      );
    } finally {
      await file.close();
    }
    if (
      !match ||
      Number(match[1]) !== info.width ||
      Number(match[2]) !== info.height ||
      Math.abs(Number(match[3])) !== 1
    )
      throw new Error('Invalid EXR float intermediate.');
    await validateSamples(
      path,
      match[0].length,
      info.width * info.height * 12,
      Number(match[3]) < 0,
      signal
    );
    return {
      path,
      info,
      args: ['-x', `color_space=${exrColorEncoding(info.colorSpace)}`, '--intensity_target=80'],
      cleanup
    };
  } catch (error) {
    await cleanup();
    throw error;
  }
}

async function validateSamples(
  path: string,
  offset: number,
  expected: number,
  little: boolean,
  signal: AbortSignal
): Promise<void> {
  if (!Number.isSafeInteger(expected) || expected < 4) throw new Error('Invalid EXR image size.');
  const file = await open(path, 'r');
  try {
    if ((await file.stat()).size !== offset + expected)
      throw new Error('Invalid EXR float intermediate size.');
    const buffer = Buffer.alloc(256 * 1024);
    for (let pos = 0; pos < expected;) {
      if (signal.aborted) throw new Error('EXR decoding cancelled.');
      const count = Math.min(buffer.length, expected - pos);
      const result = await file.read(buffer, 0, count, offset + pos);
      if (result.bytesRead !== count) throw new Error('Truncated EXR float intermediate.');
      for (let i = 0; i < count; i += 4) {
        const sample = little ? buffer.readFloatLE(i) : buffer.readFloatBE(i);
        if (!Number.isFinite(sample)) throw new Error('EXR contains non-finite samples.');
      }
      pos += count;
    }
  } finally {
    await file.close();
  }
}

/** Verify float RGBA and its associated alpha against the selected original samples. */
export async function verifyExrAlphaOutput(
  source: string,
  output: string,
  imageDecoder: string,
  signal: AbortSignal,
  selection?: ExrChannelSelection,
  exactRgb = false,
  exactAlpha = true
): Promise<void> {
  await runTool(
    join(dirname(dirname(imageDecoder)), 'exr-alpha.exe'),
    [
      source,
      ...(selection ? ['--layer', selection.layer] : []),
      '--verify-jxl',
      output,
      ...(exactRgb ? ['--exact-rgb'] : []),
      ...(!exactAlpha ? ['--lossy-alpha'] : [])
    ],
    signal
  );
}

/** Low-effort fixed predictors overflow on mixed-sign float bit patterns in libjxl 0.13. */
export function exrFloatEncodingArguments(settings: Settings): string[] {
  if (settings.distance !== 0) return [];
  if (settings.effort < 4)
    throw new ColorInterpretationRequired(
      'exr-lossless-effort',
      'Lossless floating-point EXR requires effort 4 or higher to avoid encoder predictor overflow. Review this file’s effort setting.'
    );
  return [
    '--modular_predictor=0',
    '--iterations=0',
    '--modular_colorspace=0',
    '--modular_palette_colors=0',
    '--pre-compact=0',
    '--post-compact=0'
  ];
}
