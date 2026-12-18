const prefix = 'jxl-batch-convert.active-tab.';
const choices = {
  main: ['encoding', 'output', 'recovery'],
  encoding: ['quality', 'cpu', 'advanced', 'resources'],
  output: [
    'output-filenames',
    'output-folder',
    'original-handling',
    'protected-originals',
    'moved-original-filenames'
  ]
} as const;
export type TabGroup = keyof typeof choices;

/** Read a validated UI selection; unavailable storage falls back to the first tab. */
export function readActiveTab(group: TabGroup): string {
  try {
    const value = localStorage.getItem(prefix + group);
    if (value && (choices[group] as readonly string[]).includes(value)) return value;
  } catch {
    /* Storage may be unavailable during startup. */
  }
  return choices[group][0];
}

/** Save synchronously so a reload immediately after a click retains the selection. */
export function saveActiveTab(group: TabGroup, value: string): void {
  if (!(choices[group] as readonly string[]).includes(value)) return;
  try {
    localStorage.setItem(prefix + group, value);
  } catch {
    /* Keep the current session usable. */
  }
}
