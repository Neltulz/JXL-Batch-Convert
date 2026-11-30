import { extname } from 'node:path';
import type { Settings } from '../../shared/types';

export function encoderArguments(
  input: string,
  output: string,
  settings: Settings,
  threads: number,
  jpegTranscode = false
): string[] {
  const jpeg = /\.jpe?g$/i.test(extname(input));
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
  if (!transcode) {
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
