import { defaultSettings } from './settings';
import type { Settings } from './types';

export type EncodingPage = 'quality' | 'cpu' | 'advanced' | 'resources';

/** Reset all Encoding pages, leaving output, application, and per-file choices alone. */
export function resetAllEncodingPages(settings: Settings, recommendedJobs?: number): Settings {
  return (['advanced', 'quality', 'cpu', 'resources'] as const).reduce(
    (current, page) => resetEncodingPage(current, page, recommendedJobs),
    settings
  );
}

/** Reset one visible Encoding page, preserving choices on the other pages. */
export function resetEncodingPage(
  settings: Settings,
  page: EncodingPage,
  recommendedJobs?: number
): Settings {
  const defaults = defaultSettings();
  switch (page) {
    case 'quality':
      return {
        ...settings,
        preset: settings.mathMode === defaults.mathMode ? defaults.preset : 'custom',
        outputBitDepth: defaults.outputBitDepth,
        distance: defaults.distance,
        showQuality: defaults.showQuality,
        effort: defaults.effort,
        compareNearLossless: defaults.compareNearLossless,
        compareJpegTranscode: defaults.compareJpegTranscode,
        compareLosslessThresholdPercent: defaults.compareLosslessThresholdPercent
      };
    case 'cpu':
      return {
        ...settings,
        maxJobs: recommendedJobs ?? defaults.maxJobs,
        encoderThreads: defaults.encoderThreads,
        manualEncoderThreads: defaults.manualEncoderThreads
      };
    case 'advanced':
      return {
        ...settings,
        exrAssumeSrgb: defaults.exrAssumeSrgb,
        assumeUntaggedSrgb: defaults.assumeUntaggedSrgb,
        iffColor: defaults.iffColor,
        mathMode: defaults.mathMode,
        forceVardct: defaults.forceVardct,
        jpegFallback: defaults.jpegFallback,
        progressive: defaults.progressive,
        groupOrder: defaults.groupOrder,
        fasterDecoding: defaults.fasterDecoding,
        alphaDistance: defaults.alphaDistance,
        buffering: defaults.buffering,
        keepInvisible: defaults.keepInvisible,
        noise: defaults.noise,
        noiseIso: defaults.noiseIso
      };
    case 'resources':
      return {
        ...settings,
        encoderTimeoutMinutes: defaults.encoderTimeoutMinutes,
        minFreeDiskMiB: defaults.minFreeDiskMiB,
        minFreeMemoryMiB: defaults.minFreeMemoryMiB,
        estimatedJobMemoryMiB: defaults.estimatedJobMemoryMiB
      };
  }
}
