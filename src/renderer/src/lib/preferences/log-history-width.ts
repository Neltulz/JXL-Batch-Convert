const key = 'jxl-batch-convert.log-history-navigation-width';
export const defaultLogHistoryWidth = 180;

export function readLogHistoryWidth(): number {
  try {
    const value = Number(localStorage.getItem(key));
    return Number.isFinite(value) && value >= 72 && value <= 10000 ? value : defaultLogHistoryWidth;
  } catch { return defaultLogHistoryWidth; }
}

export function saveLogHistoryWidth(value: number): void {
  try { localStorage.setItem(key, String(Math.round(value))); } catch { /* Keep the in-memory size. */ }
}
