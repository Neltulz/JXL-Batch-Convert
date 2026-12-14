import type { Settings } from './types';

/** The chosen source interpretation becomes the verified output color encoding. */
export function iffColorLabel(path: string, color: Settings['iffColor']): string | undefined {
  if (!/\.iff$/i.test(path)) return undefined;
  if (color === 'srgb') return 'sRGB';
  if (color === 'linear-srgb') return 'LsRGB';
  if (color === 'acescg') return 'ACEScg';
  return undefined;
}
