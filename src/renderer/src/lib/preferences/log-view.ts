const key = 'jxl-batch-convert.log-view';
export type LogViewPreferences = { failedOnly: boolean; copyIssuesOnly: boolean };
const defaults: LogViewPreferences = { failedOnly: false, copyIssuesOnly: true };

export function readLogView(): LogViewPreferences {
  try {
    const value: unknown = JSON.parse(sessionStorage.getItem(key) ?? 'null');
    if (value && typeof value === 'object') {
      const saved = value as Partial<LogViewPreferences>;
      return {
        failedOnly: typeof saved.failedOnly === 'boolean' ? saved.failedOnly : defaults.failedOnly,
        copyIssuesOnly: typeof saved.copyIssuesOnly === 'boolean' ? saved.copyIssuesOnly : defaults.copyIssuesOnly
      };
    }
  } catch {
    // Ignore malformed or inaccessible session storage.
  }
  return { ...defaults };
}

export function saveLogView(value: LogViewPreferences): void {
  try {
    sessionStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Filters continue to work for the current component lifetime.
  }
}
