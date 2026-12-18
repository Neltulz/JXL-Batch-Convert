/** Session-only dialog state. Destructive confirmations and review decisions are never restored. */
export type RestorableDialog = 'settings' | 'about';

const key = 'jxl-batch-convert.open-dialog';
let fallback: RestorableDialog | null = null;

export function readOpenDialog(): RestorableDialog | null {
  try {
    const value = sessionStorage.getItem(key);
    return value === 'settings' || value === 'about' ? value : null;
  } catch {
    return fallback;
  }
}

export function saveOpenDialog(value: RestorableDialog | null): void {
  fallback = value;
  try {
    if (value) sessionStorage.setItem(key, value);
    else sessionStorage.removeItem(key);
  } catch {
    // The current renderer still retains the dialog state when storage is unavailable.
  }
}
