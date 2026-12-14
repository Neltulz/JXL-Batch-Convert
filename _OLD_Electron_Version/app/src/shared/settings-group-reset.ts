import type { Settings } from './types';

/** Build a reset action for only the settings owned by a group. */
export function settingsGroupReset(
  settings: Settings,
  defaults: Settings,
  keys: readonly (keyof Settings)[],
  update: (patch: Partial<Settings>) => void
): (() => void) | undefined {
  if (keys.every((key) => settings[key] === defaults[key])) return undefined;
  return () =>
    update(Object.fromEntries(keys.map((key) => [key, defaults[key]])) as Partial<Settings>);
}
