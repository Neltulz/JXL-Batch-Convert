import { expect, it, vi } from 'vitest';
import { defaultSettings } from '../src/shared/settings';
import { settingsGroupReset } from '../src/shared/settings-group-reset';

it('resets only the requested settings and omits the action at defaults', () => {
  const defaults = defaultSettings();
  const settings = { ...defaults, minFreeDiskMiB: 1024, minFreeMemoryMiB: 2048, distance: 3 };
  const update = vi.fn();
  expect(settingsGroupReset(defaults, defaults, ['minFreeDiskMiB'], update)).toBeUndefined();
  settingsGroupReset(settings, defaults, ['minFreeDiskMiB', 'minFreeMemoryMiB'], update)!();
  expect(update).toHaveBeenCalledWith({
    minFreeDiskMiB: defaults.minFreeDiskMiB,
    minFreeMemoryMiB: defaults.minFreeMemoryMiB
  });
});
