import type { Settings } from './types';

export type ArchiveSettings = Pick<Settings, 'archivePreset' | 'archiveThreads'>;

const levels: Record<Settings['archivePreset'], number> = {
  store: 0,
  fastest: 1,
  fast: 3,
  normal: 5,
  maximum: 7,
  ultra: 9
};

export function archiveArguments(settings: ArchiveSettings): string[] {
  return [
    `-mx=${levels[settings.archivePreset]}`,
    ...(settings.archivePreset === 'store' ? [] : ['-m0=lzma2']),
    `-mmt=${settings.archiveThreads}`
  ];
}

export function archiveSettingsLabel(settings: ArchiveSettings): string {
  return `7z ${settings.archivePreset === 'store' ? 'store' : `LZMA2 ${settings.archivePreset}`} t${settings.archiveThreads}`;
}
