import type { Settings } from './types';

export function defaultSettings(cjxlPath = ''): Settings {
  return {
    density: 'comfortable',
    fontScalePercent: 100,
    reduceMotion: false,
    zoomPercent: 100,
    logPanelWidth: 400,
    fileQueueHeight: 220,
    fileQueueWidth: 360,
    recoveryHistoryHeight: 200,
    cjxlPath,
    preset: 'default',
    outputBitDepth: 'auto',
    exrAssumeSrgb: true,
    assumeUntaggedSrgb: true,
    iffColor: 'srgb',
    distance: 1,
    showQuality: false,
    effort: 7,
    maxJobs: 2,
    encoderThreads: 'auto',
    manualEncoderThreads: 2,
    encoderTimeoutMinutes: 120,
    minFreeDiskMiB: 256,
    minFreeMemoryMiB: 512,
    estimatedJobMemoryMiB: 512,
    mathMode: 'vardct',
    forceVardct: true,
    progressive: false,
    fasterDecoding: 0,
    alphaDistance: 0,
    keepInvisible: true,
    groupOrder: 'auto',
    buffering: 'auto',
    noise: false,
    noiseIso: 100,
    jpegFallback: true,
    compareNearLossless: true,
    compareJpegTranscode: true,
    compareLosslessThresholdPercent: 1,
    appendNames: true,
    filenameHdr: true,
    filenameMode: true,
    filenameBitDepth: true,
    filenameColor: true,
    filenameProgressive: true,
    filenameNoise: true,
    stripFilenameBrackets: true,

    outputPrefix: '',
    outputSuffix: '',
    copyOutputCreationTime: true,
    copyOutputModifiedTime: true,
    originalPrefix: '',
    originalSuffix: '',
    originalAction: 'move',
    originalSubfolder: '_JXLBC_Originals',
    protectOriginals: true,
    protectedOriginalAction: 'move',
    protectedUseConfiguredSubfolder: true,
    protectedOriginalDestination: 'configured',
    protectedCustomSubfolder: '_JXLBC_Originals',
    archivePreset: 'ultra',
    archiveThreads: 2,
    archiveThumbnail: true,
    keepOriginalIfNotSmaller: true,
    allowAssumedSrgbOriginalActions: false,
    outputMode: 'subfolder',
    outputDir: '',
    subfolder: '_JXLBC_Output',
    folderDefaultsVersion: 1,
    existingAction: 'rename-new',
    theme: 'dark'
  };
}

const encodingPresets = {
  default: { distance: 1, effort: 7, mathMode: 'vardct' as const },
  middle: { distance: 1.5, effort: 5, mathMode: 'vardct' as const },
  lossless: { distance: 0, effort: 7, mathMode: 'modular' as const },
  'near-lossless': { distance: 0.1, effort: 7, mathMode: 'vardct' as const }
};

type NamedPreset = keyof typeof encodingPresets;

/** Match only values the preset controls; unrelated settings remain independent. */
export function matchingPreset(settings: Settings): Settings['preset'] {
  // These non-default pixel encoding options change the result independently
  // of the preset's distance, effort and mode.
  if (settings.progressive || settings.noise ||
      settings.fasterDecoding !== 0 || settings.alphaDistance !== 0 || !settings.keepInvisible ||
      settings.groupOrder !== 'auto' || settings.buffering !== 'auto') return 'custom';
  for (const [name, values] of Object.entries(encodingPresets) as [NamedPreset, (typeof encodingPresets)[NamedPreset]][]) {
    if (Math.abs(settings.distance - values.distance) < 1e-9 &&
        settings.effort === values.effort && settings.mathMode === values.mathMode &&
        settings.forceVardct &&
        (!(name === 'lossless' || name === 'near-lossless') || !settings.noise)) return name;
  }
  return 'custom';
}

export function applyPreset(settings: Settings, preset: Settings['preset']): Settings {
  if (preset === 'custom') return { ...settings, preset };
  const next = { ...settings, ...encodingPresets[preset], preset };
  return {
    ...next,
    forceVardct: true,
    jpegFallback: preset === 'lossless' ? true : next.jpegFallback,
    noise: next.mathMode === 'modular' || preset === 'near-lossless' ? false : next.noise
  };
}
