import type { Settings } from './types';

export function defaultSettings(cjxlPath = ''): Settings {
  return {
    zoomPercent: 100,
    logPanelWidth: 400,
    fileQueueHeight: 220,
    fileQueueWidth: 360,
    cjxlPath,
    preset: 'default',
    outputBitDepth: 'auto',
    exrAssumeSrgb: false,
    assumeUntaggedSrgb: true,
    iffColor: 'unknown',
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
    noiseIso: 10,
    jpegFallback: true,
    appendNames: true,
    outputPrefix: '',
    outputSuffix: '',
    copyOutputCreationTime: true,
    copyOutputModifiedTime: true,
    originalPrefix: '',
    originalSuffix: ' [original]',
    originalAction: 'move',
    originalSubfolder: '_JXLBC_Originals',
    protectOriginals: true,
    protectedOriginalAction: 'archive',
    protectedUseConfiguredSubfolder: true,
    protectedOriginalDestination: 'configured',
    protectedCustomSubfolder: '_JXLBC_Originals',
    archivePreset: 'ultra',
    archiveThreads: 2,
    archiveThumbnail: true,
    keepOriginalIfNotSmaller: true,
    outputMode: 'subfolder',
    outputDir: '',
    subfolder: '_JXLBC_Output',
    folderDefaultsVersion: 1,
    existingAction: 'rename-new',
    theme: 'dark'
  };
}

export function applyPreset(settings: Settings, preset: Settings['preset']): Settings {
  const presets = {
    default: { distance: 1, effort: 7, mathMode: 'vardct' as const },
    middle: { distance: 1.5, effort: 5, mathMode: 'vardct' as const },
    screenshot: { distance: 0, effort: 7, mathMode: 'modular' as const },
    lossless: { distance: 0, effort: 7, mathMode: 'modular' as const },
    'near-lossless': { distance: 0.1, effort: 7, mathMode: 'modular' as const }
  };
  if (preset === 'custom') return { ...settings, preset };
  const next = { ...settings, ...presets[preset], preset };
  return {
    ...next,
    noise: next.mathMode === 'modular' ? false : next.noise
  };
}
