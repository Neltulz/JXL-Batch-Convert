import type { Settings } from './types';

export function defaultSettings(cjxlPath = ''): Settings {
  return {
    logPanelWidth: 400,
    fileQueueHeight: 220,
    fileQueueWidth: 360,
    cjxlPath,
    preset: 'hdr-lossless',
    distance: 0,
    effort: 7,
    maxJobs: 2,
    mathMode: 'modular',
    forceVardct: false,
    progressive: false,
    noise: false,
    noiseIso: 10,
    jpegFallback: true,
    appendNames: true,
    outputMode: 'subfolder',
    outputDir: '',
    subfolder: 'jxl_output',
    existingAction: 'overwrite',
    theme: 'dark'
  };
}

export function applyPreset(settings: Settings, preset: Settings['preset']): Settings {
  const presets = {
    'hdr-lossless': { distance: 0, effort: 7, maxJobs: 2, mathMode: 'modular' as const },
    'hdr-balanced': { distance: 0.5, effort: 7, maxJobs: 2, mathMode: 'vardct' as const },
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
    forceVardct: next.mathMode === 'vardct',
    noise: preset.startsWith('hdr-') || next.mathMode === 'modular' ? false : next.noise
  };
}
