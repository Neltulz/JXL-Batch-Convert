import { extname } from 'node:path';
import type { Settings } from '../../shared/types';

export function encoderArguments(
  input: string,
  output: string,
  settings: Settings,
  threads: number,
  jpegTranscode = false
): string[] {
  const jpeg = /\.(?:jpe?g|jpe|jfif)$/i.test(extname(input));
  const transcode =
    settings.outputBitDepth === 'auto' && jpeg && (jpegTranscode || !settings.forceVardct);
  const args = [
    input,
    output,
    `--num_threads=${threads}`,
    `--effort=${settings.effort}`,
    '--container=1',
    `--lossless_jpeg=${transcode ? 1 : 0}`
  ];
  if (settings.effort === 11) args.push('--allow_expert_options');
  if (!transcode) {
    if (settings.fasterDecoding) args.push(`--faster_decoding=${settings.fasterDecoding}`);
    if (settings.alphaDistance) args.push(`--alpha_distance=${settings.alphaDistance}`);
    args.push(`--keep_invisible=${settings.keepInvisible ? 1 : 0}`);
    if (settings.progressive && settings.groupOrder !== 'auto')
      args.push(`--group_order=${settings.groupOrder === 'scanline' ? 0 : 1}`);
    if (settings.buffering !== 'auto')
      args.push(`--buffering=${settings.buffering === 'full' ? 0 : 1}`);
    if (settings.outputBitDepth !== 'auto')
      args.push(`--override_bitdepth=${settings.outputBitDepth}`);
    args.push(`--distance=${settings.distance}`);
    // Distance zero is mathematically lossless and requires modular encoding.
    args.push(`--modular=${settings.distance === 0 || settings.mathMode === 'modular' ? 1 : 0}`);
    if (settings.progressive) args.push('--progressive');
    if (settings.noise && settings.distance > 0 && settings.mathMode === 'vardct')
      args.push(`--photon_noise_iso=${settings.noiseIso}`);
  }
  return args;
}
