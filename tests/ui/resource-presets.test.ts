import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ResourceLimits from '../../src/renderer/src/components/encoding/ResourceLimits.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('offers presets and preserves a saved custom value', () => {
  const update = vi.fn();
  const root = render(ResourceLimits, {
    settings: { ...defaultSettings(), minFreeDiskMiB: 777 },
    update
  });
  const custom = root.querySelector<HTMLInputElement>(
    '[aria-label="Custom Free disk reserve (MiB)"]'
  )!;
  expect(custom.value).toBe('777');
  const select = root.querySelector<HTMLSelectElement>('select')!;
  expect(select.value).toBe('custom');
  flushSync(() => {
    select.value = '1024';
    select.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(update).toHaveBeenCalledWith({ minFreeDiskMiB: 1024 });
});

it('lets users choose Custom and validates the entered value', () => {
  const update = vi.fn();
  const root = render(ResourceLimits, { settings: defaultSettings(), update });
  const select = root.querySelector<HTMLSelectElement>('select')!;
  flushSync(() => {
    select.value = 'custom';
    select.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(update).not.toHaveBeenCalled();
  const custom = root.querySelector<HTMLInputElement>(
    '[aria-label="Custom Free disk reserve (MiB)"]'
  )!;
  flushSync(() => {
    custom.value = '32';
    custom.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(update).not.toHaveBeenCalled();
  flushSync(() => {
    custom.value = '777';
    custom.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(update).toHaveBeenCalledWith({ minFreeDiskMiB: 777 });
  expect(root.querySelector('[aria-label="About Estimated memory per job (MiB)"]')).not.toBeNull();
});

it('offers reset arrows only for values that differ from their defaults', () => {
  const update = vi.fn();
  const settings = {
    ...defaultSettings(),
    minFreeDiskMiB: 777,
    minFreeMemoryMiB: 1024,
    estimatedJobMemoryMiB: 2048,
    encoderTimeoutMinutes: 240
  };
  const root = render(ResourceLimits, { settings, update });
  for (const [label, patch] of [
    ['Free disk reserve (MiB)', { minFreeDiskMiB: 256 }],
    ['Free memory reserve (MiB)', { minFreeMemoryMiB: 512 }],
    ['Estimated memory per job (MiB)', { estimatedJobMemoryMiB: 512 }],
    ['Encoder and cloud download timeout (minutes)', { encoderTimeoutMinutes: 120 }]
  ] as const) {
    const button = root.querySelector<HTMLButtonElement>(
      `[aria-label="Reset ${label} to default"]`
    )!;
    expect(button).not.toBeNull();
    flushSync(() => button.click());
    expect(update).toHaveBeenLastCalledWith(patch);
  }
  const defaults = render(ResourceLimits, { settings: defaultSettings(), update: vi.fn() });
  expect(defaults.querySelectorAll('.reset-icon:not([aria-hidden="true"])')).toHaveLength(0);
});
