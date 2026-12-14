import type { TooltipContent } from '../ui/overlays/no-lag-tooltip';

/** Relative guidance only: actual output size depends on the input and encoding settings. */
export function qualityShortcutHelp(distance: number, label: string): TooltipContent {
  if (distance === 0)
    return {
      heading: 'Lossless · distance 0',
      text: 'Uses Modular mode to preserve decoded pixels at the selected precision. Reduced bit depth, lossy alpha, or discarded transparent RGB can still lose content.',
      footer: 'File size: often substantially larger than lossy output; varies by image.',
      tone: 'warning'
    };
  if (distance === 1)
    return {
      heading: 'High · recommended · distance 1',
      text: 'The app’s default starting point balances image quality and compression. It is lossy; inspect important images and use a lower distance when needed.',
      footer: 'File size: generally smaller than lossless output; varies by image.',
      tone: 'positive'
    };
  if (distance <= 0.5)
    return {
      heading: `${label} · distance ${distance}`,
      text: 'A conservative lossy setting for preserving image detail. Results depend on the image.',
      footer: 'File size: typically larger than higher-distance settings; varies by image.',
      tone: 'positive'
    };
  return {
    heading: `${label} · distance ${distance}`,
    text: 'A lossy setting that trades image detail for compression. Higher distances can make artifacts more visible.',
    footer: 'File size: often smaller at higher distances; varies by image.',
    tone: distance > 1.5 ? 'warning' : 'neutral'
  };
}
