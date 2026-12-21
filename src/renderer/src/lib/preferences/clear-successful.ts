const key = 'jxl.clearSuccessfulFromQueue';
export function readClearSuccessful(): boolean {
  try { const value = localStorage.getItem(key); return value === null || value === 'true'; } catch { return true; }
}
export function saveClearSuccessful(value: boolean): void {
  try { localStorage.setItem(key, String(value)); } catch { /* Preference remains active for this session. */ }
}
