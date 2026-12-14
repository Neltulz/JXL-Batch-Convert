import { stat } from 'node:fs/promises';
import { extname } from 'node:path';
import { runTool } from './encoder';
import type { SourceContent } from './original-protection';
import type { Settings } from '../../shared/types';
import { inspectJxr, verifyJxrOutput } from './jxr';
import { isSourceFullyOpaque } from './source-opacity';

export function hasOutputAlpha(text: string): boolean {
  return /\b(?:RGBA|RGB\+Alpha|Gray\+Alpha|Grayscale\+Alpha)\b|type:\s*Alpha|Alpha channel/i.test(
    text
  );
}

export interface OriginalValidationTools {
  decoder?: string;
  inspector?: string;
}
export interface OriginalValidation {
  verified: boolean;
  reasons: string[];
}
export async function verifyDecodableOutput(
  path: string,
  tools: OriginalValidationTools,
  signal: AbortSignal
): Promise<void> {
  const info = await stat(path);
  if (!info.isFile() || info.size === 0)
    throw new Error('Encoder produced an empty or invalid output.');
  if (tools.decoder) {
    try {
      await runTool(
        tools.decoder,
        [path, '--disable_output', '--num_threads=1'],
        AbortSignal.any([signal, AbortSignal.timeout(60000)])
      );
    } catch (error) {
      if (signal.aborted) throw error;
      throw new Error(
        `Independent output decoding failed: ${error instanceof Error ? error.message : 'invalid output'}`
      );
    }
  }
}

/** Archive actions keep the exact source in a verified 7z; the JXL may be lossy. */
export async function verifyArchivePreview(
  path: string,
  content: SourceContent | undefined,
  tools: OriginalValidationTools,
  signal: AbortSignal,
  sourcePath?: string,
  jxrDecoder?: string,
  imageDecoder?: string
): Promise<OriginalValidation> {
  if (
    (!content && !(sourcePath && jxrDecoder && /\.(?:jxr|wdp|hdp)$/i.test(sourcePath))) ||
    !tools.decoder ||
    !tools.inspector
  )
    return {
      verified: false,
      reasons: ['Source dimensions or independent output verification tools are unavailable.']
    };
  try {
    const jxr =
      sourcePath && jxrDecoder && /\.(?:jxr|wdp|hdp)$/i.test(sourcePath)
        ? await inspectJxr(sourcePath, jxrDecoder, signal)
        : undefined;
    await verifyDecodableOutput(path, tools, signal);
    const result = await runTool(tools.inspector, ['-v', path], signal);
    const text = result.stdout + result.stderr;
    const dimensions = text.match(/JPEG XL (?:image|animation)[^\n]*?\b(\d+)x(\d+)\b/i);
    let width = Number(dimensions?.[1]),
      height = Number(dimensions?.[2]);
    if (Number(text.match(/Orientation:\s*(\d+)/i)?.[1] ?? 1) >= 5)
      [width, height] = [height, width];
    const expectedWidth = jxr
      ? jxr.width
      : content!.orientation >= 5
        ? content!.height
        : content!.width;
    const expectedHeight = jxr
      ? jxr.height
      : content!.orientation >= 5
        ? content!.width
        : content!.height;
    if (width !== expectedWidth || height !== expectedHeight)
      return { verified: false, reasons: ['JXL preview dimensions do not match the source.'] };
    if (!/Have animation:\s*0\b/i.test(text))
      return { verified: false, reasons: ['JXL preview is not a verified still image.'] };
    if (
      content?.alpha &&
      !hasOutputAlpha(text) &&
      !content.alphaOpaque &&
      !(await isSourceFullyOpaque(sourcePath, imageDecoder, content, signal))
    )
      return {
        verified: false,
        reasons: ['The source alpha channel was not verified in the JXL preview.']
      };
    return { verified: true, reasons: [] };
  } catch (error) {
    if (signal.aborted) throw error;
    return { verified: false, reasons: ['The JXL preview could not be independently verified.'] };
  }
}
export async function verifyOriginalEligibility(
  path: string,
  content: SourceContent | undefined,
  settings: Settings,
  tools: OriginalValidationTools,
  signal: AbortSignal,
  sourcePath?: string,
  imageDecoder?: string
): Promise<OriginalValidation> {
  const reasons: string[] = [];
  if (!tools.decoder || !tools.inspector)
    reasons.push('Independent decoder or image inspector is unavailable.');
  if (!content)
    reasons.push('Source dimensions, frames, alpha, precision, and color could not be verified.');
  if (reasons.length) return { verified: false, reasons };
  try {
    // Inspect and independently decode the committed file before authorizing any
    // original action. Metadata alone cannot establish a complete bitstream.
    await verifyDecodableOutput(path, tools, signal);
    const result = await runTool(
      tools.inspector!,
      ['-v', path],
      AbortSignal.any([signal, AbortSignal.timeout(30000)])
    );
    const text = result.stdout + result.stderr;
    const dimensions = text.match(/JPEG XL (?:image|animation)[^\n]*?\b(\d+)x(\d+)\b/i);
    let width = Number(dimensions?.[1]),
      height = Number(dimensions?.[2]);
    const orientation = Number(text.match(/Orientation:\s*(\d+)/i)?.[1] ?? 1);
    if (orientation >= 5) [width, height] = [height, width];
    const expectedWidth = content!.orientation >= 5 ? content!.height : content!.width;
    const expectedHeight = content!.orientation >= 5 ? content!.width : content!.height;
    if (width !== expectedWidth || height !== expectedHeight)
      reasons.push('Output dimensions or orientation do not match the source.');
    if (content!.frames !== 1 || !/Have animation:\s*0\b/i.test(text))
      reasons.push('Frame preservation has not been independently verified.');
    const outputAlpha = hasOutputAlpha(text);
    if (
      content!.alpha &&
      !outputAlpha &&
      !content!.alphaOpaque &&
      !(await isSourceFullyOpaque(sourcePath, imageDecoder, content, signal))
    )
      reasons.push('Source alpha was not verified in the output.');
    const depth = Number(text.match(/\b(\d+)-bit\b/i)?.[1]);
    const expectedDepth =
      settings.outputBitDepth === 'auto' ? content!.depth : settings.outputBitDepth;
    if (!Number.isInteger(depth) || depth < expectedDepth)
      reasons.push('Output precision does not satisfy the expected bit depth.');
    // ImageMagick's generic RGB/Gray labels do not establish a transfer function
    // or primaries. Require a complete, independently reported sRGB encoding.
    if (
      !/^sRGB$/i.test(content!.colorspace) ||
      content!.profiles.some((profile) => !/^exif$/i.test(profile)) ||
      !content!.sourceSrgb ||
      !/Color space:\s*RGB\b/i.test(text) ||
      !/White point:\s*D65\b/i.test(text) ||
      !/Primaries:\s*sRGB\b/i.test(text) ||
      !/Transfer function:\s*sRGB\b/i.test(text)
    )
      reasons.push('Source color/profile preservation could not be verified.');
  } catch (error) {
    if (signal.aborted) throw error;
    reasons.push(
      `Output inspection was inconclusive: ${error instanceof Error ? error.message : 'inspection failed'}`
    );
  }
  return { verified: reasons.length === 0, reasons };
}

/** A preserved-folder move retains a verified byte-identical original copy.
 * Validate the committed output independently, but do not require it to retain
 * metadata, layers, or other content that is the reason for preserving the copy.
 */
export async function verifyPreservedOutput(
  path: string,
  sourcePath: string,
  content: SourceContent | undefined,
  settings: Settings,
  tools: OriginalValidationTools,
  signal: AbortSignal,
  jxrDecoder?: string
): Promise<OriginalValidation> {
  const format = extname(sourcePath).toLowerCase();
  const isJxr = ['.jxr', '.wdp', '.hdp'].includes(format);
  if (
    ![
      '.exr',
      '.psd',
      '.psb',
      '.tif',
      '.tiff',
      '.tga',
      '.icb',
      '.vda',
      '.vst',
      '.ico',
      '.cur'
    ].includes(format) &&
    !isJxr
  )
    return {
      verified: false,
      reasons: ['Preserved output validation is unavailable for this format.']
    };
  if (!tools.decoder || !tools.inspector || (!content && !isJxr) || (isJxr && !jxrDecoder))
    return {
      verified: false,
      reasons: ['Independent decoder, inspector or source dimensions are unavailable.']
    };
  try {
    const jxr = isJxr ? await inspectJxr(sourcePath, jxrDecoder!, signal) : undefined;
    await verifyDecodableOutput(path, tools, signal);
    const result = await runTool(
      tools.inspector,
      ['-v', path],
      AbortSignal.any([signal, AbortSignal.timeout(30000)])
    );
    const text = result.stdout + result.stderr;
    const dimensions = text.match(/JPEG XL (?:image|animation)[^\n]*?\b(\d+)x(\d+)\b/i);
    let width = Number(dimensions?.[1]),
      height = Number(dimensions?.[2]);
    if (Number(text.match(/Orientation:\s*(\d+)/i)?.[1] ?? 1) >= 5)
      [width, height] = [height, width];
    const expectedWidth = jxr
      ? jxr.width
      : content!.orientation >= 5
        ? content!.height
        : content!.width;
    const expectedHeight = jxr
      ? jxr.height
      : content!.orientation >= 5
        ? content!.width
        : content!.height;
    if (width !== expectedWidth || height !== expectedHeight)
      return {
        verified: false,
        reasons: ['Output dimensions or orientation do not match the source composite.']
      };
    if (!/Have animation:\s*0\b/i.test(text))
      return { verified: false, reasons: ['Output is not a verified still image.'] };
    if (jxr) {
      if (settings.outputBitDepth === 'auto')
        await verifyJxrOutput(path, jxr, tools.inspector, signal);
      else if (Number(text.match(/\b(\d+)-bit\b/i)?.[1]) !== settings.outputBitDepth)
        return {
          verified: false,
          reasons: ['Output bit depth did not match the requested conversion precision.']
        };
    } else if (format !== '.exr') {
      const expectedDepth = settings.outputBitDepth === 'auto' ? 16 : settings.outputBitDepth;
      const depth = Number(text.match(/\b(\d+)-bit\b/i)?.[1]);
      if (depth !== expectedDepth)
        return {
          verified: false,
          reasons: ['Output bit depth did not match the requested conversion precision.']
        };
      if (
        content!.alpha &&
        !/\b(?:RGBA|Gray\+Alpha|Grayscale\+Alpha)\b|type:\s*Alpha|Alpha channel/i.test(text)
      )
        return {
          verified: false,
          reasons: ['Source composite alpha was not verified in the output.']
        };
      const rgb = /Color space:\s*RGB\b/i.test(text) && /White point:\s*D65\b/i.test(text);
      const srgb =
        /Primaries:\s*sRGB\b/i.test(text) && /Transfer function:\s*(?:sRGB|Linear)\b/i.test(text);
      const hdr =
        /Primaries:\s*Rec\.2100\b/i.test(text) && /Transfer function:\s*(?:PQ|HLG)\b/i.test(text);
      if (!rgb || (!srgb && !hdr))
        return {
          verified: false,
          reasons: ['Output composite color encoding could not be verified.']
        };
    }
    if (
      format === '.exr' &&
      (!/32-bit float \(8 exponent bits\)/i.test(text) ||
        !/White point:\s*D65\b/i.test(text) ||
        !/Primaries:\s*sRGB\b/i.test(text) ||
        !/Transfer function:\s*Linear\b/i.test(text))
    )
      return {
        verified: false,
        reasons: ['EXR output floating-point precision or linear sRGB color was not verified.']
      };
    return { verified: true, reasons: [] };
  } catch (error) {
    if (signal.aborted) throw error;
    return {
      verified: false,
      reasons: [
        `Preserved output verification failed: ${error instanceof Error ? error.message : 'inspection failed'}`
      ]
    };
  }
}
