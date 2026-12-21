const key = 'jxl-batch-convert.active-conversion-height';
export const defaultActivePanelHeight = 185;

export function readActivePanelHeight(): number {
  try {
    const raw = localStorage.getItem(key);
    const value = raw === null ? NaN : Number(raw);
    if (Number.isInteger(value) && value >= 100 && value <= 10000) return value;
  } catch { /* Use the default when storage is unavailable. */ }
  return defaultActivePanelHeight;
}

export function cacheActivePanelHeight(value: number): void {
  if (!Number.isInteger(value) || value < 100 || value > 10000) return;
  try { localStorage.setItem(key, String(value)); } catch { /* Resizing still works in this session. */ }
}
