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
    text: 'When JPEG pixels are re-encoded, comparison can also try pixel-lossless encoding and a lossless JPEG transcode. A transcode preserves the original JPEG file for exact recovery. Direct JPEG transcoding skips comparison. Turn off comparison to use the JPEG fallback. Re-encode with lossless fallback first encodes JPEG pixels at the selected quality. If the JXL is larger than the source JPEG, the app tries a byte-exact JPEG transcode; if that is also larger, it skips the file and keeps the original. When lossless pixel verification is unavailable, it tries the byte-exact transcode directly. Unreadable files report an error and keep the original.',
    footer: 'Recommended: re-encode with lossless fallback.',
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
    text: 'Adds simulated grain during lossy VarDCT encoding. Supported for PNG and re-encoded JPEG. It changes image content; lossless JPEG fallback does not add noise.',
    footer: 'Recommended: off unless you specifically want this effect.',
    tone: 'warning'
  },
  iso: {
    heading: 'Noise ISO',
    text: 'Sets the strength of simulated grain. Higher values add more noise.',
    footer: 'Start at ISO 100 for subtle noise; ISO 3200 is much stronger.',
    tone: 'neutral'
  }
} satisfies Record<string, TooltipContent>;
