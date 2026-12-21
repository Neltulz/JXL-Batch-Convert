const key = 'jxl-batch-convert.log-panel-width';
export function readLogPanelWidth(fallback: number): number {
  try {
    const raw = localStorage.getItem(key);
    const value = raw === null ? NaN : Number(raw);
    return Number.isFinite(value) && value >= 100 && value <= 10000 ? value : fallback;
  } catch {
    return fallback;
  }
}
/** Synchronous UI cache covers reloads before the existing IPC save completes. */
export function cacheLogPanelWidth(width: number): void {
  if (!Number.isFinite(width) || width < 100 || width > 10000) return;
  try {
    localStorage.setItem(key, String(width));
  } catch {
    /* Durable settings remain the fallback. */
  }
}
