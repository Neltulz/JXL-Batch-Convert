const key = 'jxl.clearSuccessfulFromQueue';
export function readClearSuccessful(): boolean {
  try { return localStorage.getItem(key) === 'true'; } catch { return false; }
}
export function saveClearSuccessful(value: boolean): void {
  try { localStorage.setItem(key, String(value)); } catch { /* Preference remains active for this session. */ }
}
