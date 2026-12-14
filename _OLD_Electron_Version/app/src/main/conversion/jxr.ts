import { rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { runTool } from './encoder';
import { createTemporaryDirectory } from './temporary-directory';

export interface JxrInfo {
  width: number;
  height: number;
  bitDepth: number;
  linear: boolean;
  hasIcc: boolean;
}
export function jxrDecoder(imageDecoder: string): string {
  return join(dirname(dirname(imageDecoder)), 'jxr-decode.exe');
}
export async function inspectJxr(
  input: string,
  decoder: string,
  signal: AbortSignal
): Promise<JxrInfo> {
  const result = await runTool(decoder, [input], signal);
  const info = JSON.parse(result.stdout) as JxrInfo;
  if (
    !Number.isInteger(info.bitDepth) ||
    info.bitDepth < 1 ||
    info.bitDepth > 32 ||
    !Number.isInteger(info.width) ||
    info.width < 1 ||
    !Number.isInteger(info.height) ||
    info.height < 1 ||
    typeof info.linear !== 'boolean' ||
    typeof info.hasIcc !== 'boolean'
  )
    throw new Error('Invalid JPEG XR decoder metadata.');
  return info;
}
export async function prepareJxr(
  input: string,
  decoder: string,
  signal: AbortSignal,
  preview = false
) {
  const info = await inspectJxr(input, decoder, signal);
  const directory = await createTemporaryDirectory('jxr');
  const cleanup = async (): Promise<void> => {
    if (
      dirname(resolve(directory)) !== resolve(tmpdir()) ||
      !basename(directory).startsWith('jxl-jxr-')
    )
      throw new Error('Invalid JPEG XR temporary directory.');
    await rm(directory, { recursive: true, force: true });
  };
  try {
    const path = join(directory, info.linear ? 'decoded.pfm' : 'decoded.png');
    const icc = join(directory, 'source.icc');
    await runTool(decoder, [input, path, icc, ...(preview ? ['--preview'] : [])], signal);
    const args = !info.linear
      ? []
      : info.hasIcc
        ? ['-x', `icc_pathname=${icc}`]
        : ['-x', 'color_space=RGB_D65_SRG_Rel_Lin', '--intensity_target=80'];
    return { path, info, args, cleanup };
  } catch (error) {
    await cleanup();
    throw error;
  }
}
export async function verifyJxrOutput(
  file: string,
  info: JxrInfo,
  inspector: string,
  signal: AbortSignal
): Promise<void> {
  const result = await runTool(inspector, ['-v', file], signal);
  const text = result.stdout + result.stderr;
  if (info.linear && !/32-bit float \(8 exponent bits\)/i.test(text))
    throw new Error('JPEG XR verification failed: floating-point precision was lost.');
  if (!info.linear && !/16-bit/i.test(text))
    throw new Error('JPEG XR verification failed: 16-bit precision was lost.');
  if (
    info.linear &&
    !info.hasIcc &&
    (!/Transfer function:\s*Linear/i.test(text) ||
      !/Primaries:\s*sRGB/i.test(text) ||
      !/White point:\s*D65\b/i.test(text))
  )
    throw new Error('JPEG XR verification failed: linear scRGB color encoding was lost.');
}
