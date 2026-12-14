import { readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { runTool } from '../conversion/encoder';
import { previewTools, type PreviewColor } from './color-metadata';
import { tagHdrPng } from './png-color';

/** Use libjxl's CMS and tone mapper on a bounded high-precision preview only. */
export async function toneMapPreview(
  input: string,
  color: PreviewColor,
  directory: string,
  decoder: string,
  limits: string[],
  signal: AbortSignal,
  maxDimension = 192
): Promise<string> {
  if (![1, 9, 12].includes(color.primaries ?? 0) || ![16, 18].includes(color.transfer ?? 0))
    throw new Error('HDR preview color encoding is unsupported.');
  const encodedPng = join(directory, 'hdr-small.png');
  const encodedJxl = join(directory, 'hdr-small.jxl');
  const sdrPng = join(directory, 'sdr-small.png');
  // Preserve nonlinear source RGB values; do not reinterpret PQ/HLG as sRGB.
  // Resize at 16-bit precision, then restore explicit original CICP metadata.
  await runTool(
    decoder,
    [
      ...limits,
      input,
      '-auto-orient',
      '+profile',
      '*',
      '-set',
      'colorspace',
      'sRGB',
      '-resize',
      `${maxDimension}x${maxDimension}>`,
      '-depth',
      '16',
      `PNG64:${encodedPng}`
    ],
    signal
  );
  await writeFile(
    encodedPng,
    tagHdrPng(await readFile(encodedPng), color.primaries!, color.transfer!)
  );
  const tools = previewTools(decoder);
  // XYB permits the decoder to render into the requested output profile.
  // Lossless modular JXL pins its original profile and ignores that preference.
  await runTool(
    tools.encoder,
    [encodedPng, encodedJxl, '--distance=0.01', '--modular=0', '--effort=1', '--num_threads=1'],
    signal
  );
  await runTool(
    tools.decoder,
    [
      encodedJxl,
      sdrPng,
      '--display_nits=203',
      '--color_space=RGB_D65_SRG_Rel_SRG',
      '--bits_per_sample=16',
      '--num_threads=1'
    ],
    signal
  );
  return sdrPng;
}
