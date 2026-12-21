import type { Settings } from '../../../../shared/types';
import { cacheLogPanelWidth, readLogPanelWidth } from './log-panel';

const sizes = {
  fileQueueWidth: { key: 'jxl-batch-convert.file-queue-width', min: 100 },
  fileQueueHeight: { key: 'jxl-batch-convert.file-queue-height', min: 140 },
  recoveryHistoryHeight: { key: 'jxl-batch-convert.recovery-history-height', min: 96 }
} as const;

/** The cache covers reloads before the asynchronous settings write completes. */
export function readPanelSizes(settings: Settings): Settings {
  const result = { ...settings, logPanelWidth: readLogPanelWidth(settings.logPanelWidth) };
  for (const field of Object.keys(sizes) as (keyof typeof sizes)[]) {
    try {
      const raw = localStorage.getItem(sizes[field].key);
      const value = raw === null ? NaN : Number(raw);
      if (Number.isInteger(value) && value >= sizes[field].min && value <= 10000) result[field] = value;
    } catch { /* The backend value is the fallback when storage is unavailable. */ }
  }
  return result;
}

export function cachePanelSizes(settings: Settings): void {
  cacheLogPanelWidth(settings.logPanelWidth);
  for (const field of Object.keys(sizes) as (keyof typeof sizes)[]) {
    const value = settings[field];
    if (!Number.isInteger(value) || value < sizes[field].min || value > 10000) continue;
    try { localStorage.setItem(sizes[field].key, String(value)); } catch { /* Backend remains the fallback. */ }
  }
}
