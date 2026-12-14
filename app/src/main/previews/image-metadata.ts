import { open } from 'node:fs/promises';
import type { ImageMetadata, InputFile } from '../../shared/types';
import { imageExtensions, rasterCoders } from '../../shared/formats';
import { runTool } from '../conversion/encoder';
import { inspectImageProperties } from '../conversion/image-properties';
import { inspectIff, iffTool } from '../conversion/iff';
import { inspectJxr, jxrDecoder } from '../conversion/jxr';
import { readPngMetadata } from '../conversion/png-metadata';
import { inspectAlphaChannel } from '../files/alpha-metadata';
import { previewTools } from './color-metadata';

const colorSpaces: Record<string, string> = {
  srgb: 'sRGB',
  rgb: 'RGB',
  gray: 'Gray',
  lineargray: 'Linear gray',
  cmyk: 'CMYK',
  ycbcr: 'YCbCr',
  lab: 'Lab',
  xyz: 'XYZ',
  displayp3: 'Display P3'
};
function positive(value: string | number, max = 0x7fffffff): number | undefined {
  const number = Number(value);
  return Number.isInteger(number) && number > 0 && number <= max ? number : undefined;
}
/** Parse only known numeric and enumerated facts, never arbitrary embedded text. */
export function parseImageMetadata(output: string): ImageMetadata {
  const [width, height, depth, space, rawChannels, profiles, cicp] = output.trim().split('|');
  const channels = rawChannels?.toLowerCase().split(/[\s,]/)[0];
  const channelCounts: Record<string, number> = {
    gray: 1,
    graya: 2,
    rgb: 3,
    rgba: 4,
    srgb: 3,
    srgba: 4,
    cmyk: 4,
    cmyka: 5
  };
  const transfer = Number(cicp?.split('/')[1]);
  return {
    width: positive(width),
    height: positive(height),
    bitDepth: positive(depth, 64),
    channels: Object.hasOwn(channelCounts, channels) ? channelCounts[channels] : undefined,
    colorSpace: Object.hasOwn(colorSpaces, space?.toLowerCase())
      ? colorSpaces[space.toLowerCase()]
      : undefined,
    hasIcc: profiles ? /(?:^|[,\s])icc(?:$|[,\s])/i.test(profiles) : false,
    hdr: transfer === 16 ? 'PQ' : transfer === 18 ? 'HLG' : undefined,
    alphaChannel: Object.hasOwn(channelCounts, channels)
      ? channels.endsWith('a')
        ? 'present'
        : 'none'
      : undefined
  };
}
/** Reads metadata without decoding the full-resolution image into renderer memory. */
export async function inspectImageMetadata(
  file: InputFile,
  decoder: string | undefined,
  signal: AbortSignal
): Promise<ImageMetadata> {
  signal.throwIfAborted();
  const extension = file.extension.toLowerCase();
  if (extension === '.png' || extension === '.apng') {
    const handle = await open(file.path, 'r');
    let header: Buffer;
    try {
      header = Buffer.alloc(33);
      if (
        (await handle.read(header, 0, 33, 0)).bytesRead !== 33 ||
        header.toString('ascii', 12, 16) !== 'IHDR' ||
        header.readUInt32BE(8) !== 13
      )
        throw new Error('Invalid PNG metadata.');
    } finally {
      await handle.close();
    }
    const color = await readPngMetadata(file.path, signal);
    const type = header[25];
    const alphaChannel = await inspectAlphaChannel(file.path, signal);
    signal.throwIfAborted();
    return {
      width: positive(header.readUInt32BE(16)),
      height: positive(header.readUInt32BE(20)),
      // Indexed PNG depth is index precision, not palette RGB channel precision.
      bitDepth: type === 3 ? undefined : positive(color.depth, 16),
      channels: ({ 0: 1, 2: 3, 4: 2, 6: 4 } as Record<number, number>)[type],
      colorSpace: [0, 4].includes(type) ? 'Gray' : [2, 3, 6].includes(type) ? 'RGB' : undefined,
      alphaChannel,
      hasIcc: color.hasIcc,
      hdr: color.transfer === 16 ? 'PQ' : color.transfer === 18 ? 'HLG' : undefined
    };
  }
  if (!decoder) throw new Error('Metadata decoder unavailable.');
  if (['.jxr', '.wdp', '.hdp'].includes(extension)) {
    const info = await inspectJxr(file.path, jxrDecoder(decoder), signal);
    return {
      width: info.width,
      height: info.height,
      bitDepth: info.bitDepth,
      requiresAutoBitDepth: info.linear,
      hasIcc: info.hasIcc,
      hdr: info.linear && !info.hasIcc ? 'scRGB' : undefined
    };
  }
  if (extension === '.iff') {
    const info = await inspectIff(file.path, iffTool(decoder), signal);
    return {
      width: info.width,
      height: info.height,
      bitDepth: info.depth,
      channels: info.channels,
      alphaChannel: info.channels === 4 ? 'present' : 'none'
    };
  }
  const suffix = extension.slice(1);
  if (!imageExtensions.includes(suffix)) throw new Error('Unsupported metadata format.');
  const coder =
    rasterCoders[suffix] ??
    (['jpg', 'jpeg', 'jpe', 'jfif'].includes(suffix) ? 'JPEG' : suffix.toUpperCase());
  const result = await runTool(
    decoder,
    [
      'identify',
      '-quiet',
      '-limit',
      'thread',
      '1',
      '-limit',
      'memory',
      '64MiB',
      '-limit',
      'map',
      '128MiB',
      '-limit',
      'disk',
      '128MiB',
      '-limit',
      'time',
      '4',
      '-ping',
      '-format',
      '%w|%h|%z|%[colorspace]|%[channels]|%[profiles]|%[heic:cicp]',
      `${coder}:${file.path}[0]`
    ],
    signal
  );
  const metadata = parseImageMetadata(result.stdout);
  if (!metadata.width || !metadata.height) throw new Error('Invalid image metadata.');
  // ImageMagick reports its working precision for these formats, not source channels.
  if (extension === '.exr' || extension === '.pfm') metadata.bitDepth = undefined;
  if (extension === '.exr') {
    // ImageMagick reports its working precision for EXR. OpenImageIO reports
    // native channel types; mixed channel types are intentionally left unknown.
    try {
      const native = await runTool(
        iffTool(decoder),
        ['--info', '-v', file.path],
        AbortSignal.any([signal, AbortSignal.timeout(1000)])
      );
      const nativeInfo = native.stdout.match(
        /:\s*(\d+)\s*x\s*(\d+),\s*\d+ channel,\s*(half|float|uint)\s+openexr\s*$/im
      );
      const type = nativeInfo?.[3]?.toLowerCase();
      if (
        type &&
        Number(nativeInfo?.[1]) === metadata.width &&
        Number(nativeInfo?.[2]) === metadata.height
      ) {
        metadata.bitDepth = type === 'half' ? 16 : 32;
        metadata.sampleType = type === 'uint' ? 'integer' : 'floating-point';
      }
    } catch (error) {
      if (signal.aborted) throw error;
      // Dimensions and other trustworthy facts from identify remain useful.
    }
  }
  if (['.sun', '.ras'].includes(extension) && metadata.bitDepth)
    metadata.bitDepth = Math.min(metadata.bitDepth, 8);
  if (extension === '.avif' || extension === '.jxl') {
    const tools = previewTools(decoder);
    const properties = await inspectImageProperties(
      file.path,
      {
        avifDecoder: tools.avif,
        jxlInspector: tools.inspector
      },
      signal
    );
    metadata.bitDepth = properties.bitDepth;
    metadata.hdr = properties.hdr;
  }
  return metadata;
}
