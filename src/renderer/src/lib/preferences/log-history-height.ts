const key = 'jxl-batch-convert.log-history-navigation-height';
export const defaultLogHistoryHeight = 150;

export function readLogHistoryHeight(): number {
  try {
    const value = Number(localStorage.getItem(key));
    return Number.isFinite(value) && value >= 72 && value <= 10000 ? value : defaultLogHistoryHeight;
  } catch { return defaultLogHistoryHeight; }
}

export function saveLogHistoryHeight(value: number): void {
  try { localStorage.setItem(key, String(Math.round(value))); } catch { /* Keep the in-memory size. */ }
}
