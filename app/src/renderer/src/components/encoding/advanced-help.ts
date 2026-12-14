import type { TooltipContent } from '../ui/overlays/no-lag-tooltip';

export const advancedHelp = {
  mode: {
    heading: 'Encoding mode',
    text: 'VarDCT is a good choice for photographs. Modular can preserve pixels exactly; the app selects it automatically at distance 0.',
    footer: 'Recommended: VarDCT for everyday photos.',
    tone: 'positive'
  },
  exr: {
    heading: 'Untagged EXR color',
    text: 'When off, untagged EXR files are marked for individual review while other files continue. When on, they are assumed to be linear sRGB; the wrong assumption can change their colors.',
    footer: 'Recommended: off unless you know the source is linear sRGB.',
    tone: 'warning'
  },
  jpeg: {
    heading: 'JPEG handling',
    text: 'Lossless transcode can recreate the original JPEG. Re-encoding changes pixels; fallback tries a lossless JXL if re-encoding is not smaller than the JPEG; if neither JXL is smaller, the original is kept and no output is saved. Choosing an output bit depth requires re-encoding.',
    footer: 'Recommended: lossless transcode to preserve the original JPEG.',
    tone: 'positive'
  },
  progressive: {
    heading: 'Progressive rendering',
    text: 'Lets compatible viewers show an early preview as an image loads.',
    footer: 'Recommended: off unless progressive loading matters to you.',
    tone: 'neutral'
  },
  order: {
    heading: 'Progressive loading order',
    text: 'Choose whether image regions load from top to bottom or center first.',
    footer: 'Recommended: Encoder default.',
    tone: 'neutral'
  },
  faster: {
    heading: 'Faster decoding',
    text: 'Higher values can help images open faster, but may increase file size or reduce quality. This does not affect lossless JPEG transcodes.',
    footer: 'Recommended: 0 unless viewing speed is a problem.',
    tone: 'neutral'
  },
  alpha: {
    heading: 'Alpha distance',
    text: 'Controls the quality of transparency. Higher values may change transparent edges.',
    footer: 'Recommended: 0 to preserve transparency exactly.',
    tone: 'positive'
  },
  buffering: {
    heading: 'Encoder input buffering',
    text: 'Streaming can use less encoder memory, but may make compression less effective. It does not cap total memory or affect lossless JPEG transcodes.',
    footer: 'Recommended: Auto.',
    tone: 'neutral'
  },
  invisible: {
    heading: 'Colors under transparency',
    text: 'Keeps colors hidden beneath fully transparent areas, which can matter when editing an image later.',
    footer: 'Recommended: on for preservation.',
    tone: 'positive'
  },
  noise: {
    heading: 'Photon noise synthesis',
    text: 'Adds simulated grain to the converted image. It does not reproduce the original grain exactly.',
    footer: 'Recommended: off unless you specifically want this effect.',
    tone: 'warning'
  },
  iso: {
    heading: 'Noise ISO',
    text: 'Sets the strength of simulated grain. Higher values add more noise.',
    footer: 'Recommended: start low and compare the result.',
    tone: 'neutral'
  }
} satisfies Record<string, TooltipContent>;
