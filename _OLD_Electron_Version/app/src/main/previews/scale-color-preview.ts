import { dirname, join } from 'node:path';
import type { ColorInterpretation, InputFile } from '../../shared/types';
import { iffTool } from '../conversion/iff';
import { runTool } from '../conversion/encoder';
import { readPngMetadata } from '../conversion/png-metadata';
import { tagIffPng } from '../conversion/iff-color';

export interface ScaledPreviewSource {
  width: number;
  height: number;
  depth?: number;
  alpha?: boolean;
}
/** Bounded image cache and reduced encode input; validate every original EXR sample first. */
export async function scaleColorPreview(
  file: InputFile,
  decoder: string,
  interpretation: ColorInterpretation,
  directory: string,
  info: ScaledPreviewSource,
  signal: AbortSignal
): Promise<string> {
  const exr = file.extension.toLowerCase() === '.exr';
  if (exr)
    await runTool(
      join(dirname(dirname(decoder)), 'exr-alpha.exe'),
      [file.path, ...(file.exrSelection ? ['--layer', file.exrSelection.layer] : [])],
      signal
    );
  const output = join(directory, exr ? 'scaled.exr' : 'scaled.png');
  await runTool(
    iffTool(decoder),
    [
      '--threads',
      '1',
      '--cache',
      '128',
      '--autotile',
      '256',
      '--noautocc',
      '--no-autopremult',
      file.path,
      ...(exr
        ? [
            '--ch',
            ['R', 'G', 'B', ...(info.alpha ? ['A'] : [])]
              .map(
                (name) => `${file.exrSelection?.layer ? `${file.exrSelection.layer}.` : ''}${name}`
              )
              .join(','),
            '--chnames',
            info.alpha ? 'R,G,B,A' : 'R,G,B'
          ]
        : []),
      ...(exr
        ? []
        : ['--attrib', 'oiio:ColorSpace', interpretation === 'srgb' ? 'sRGB' : 'Linear']),
      ...(exr ? [] : ['--attrib:type=int', 'oiio:UnassociatedAlpha', '1']),
      exr ? '--fit:filter=box' : '--fit',
      '1024x1024',
      ...(exr && info.alpha
        ? [
            '--clamp:min=-3.4028234e38,-3.4028234e38,-3.4028234e38,0:max=3.4028234e38,3.4028234e38,3.4028234e38,1'
          ]
        : []),
      '-d',
      exr ? 'float' : `uint${info.depth}`,
      '-o',
      output
    ],
    signal
  );
  if (
    !exr &&
    (interpretation === 'srgb' || interpretation === 'linear-srgb' || interpretation === 'acescg')
  )
    await tagIffPng(output, interpretation, signal);
  if (!exr && (await readPngMetadata(output)).depth !== info.depth)
    throw new Error('Scaled IFF preview did not retain source precision.');
  return output;
}
