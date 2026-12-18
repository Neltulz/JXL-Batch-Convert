import { afterEach, expect, it } from 'vitest';
import { flushSync } from 'svelte';
import EncodingSettings from '../../src/renderer/src/components/EncodingSettings.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { applyPreset, defaultSettings, matchingPreset } from '../../src/shared/settings';
import type { Settings } from '../../src/shared/types';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('recognizes presets only when their controlled settings match', () => {
  for (const name of ['default', 'middle', 'lossless', 'near-lossless'] as const) {
    const settings = applyPreset(defaultSettings(), name);
    expect(matchingPreset(settings)).toBe(name);
    expect(matchingPreset({ ...settings, effort: 4 })).toBe('custom');
    expect(matchingPreset({ ...settings, forceVardct: false })).toBe('custom');
    expect(matchingPreset({ ...settings, maxJobs: 31 })).toBe(name);
  }
  const near = applyPreset(defaultSettings(), 'near-lossless');
  expect(matchingPreset({ ...near, noise: true })).toBe('custom');
  expect(matchingPreset({ ...near, progressive: true })).toBe('custom');
  expect(matchingPreset({ ...near, outputBitDepth: 16 })).toBe('near-lossless');
  expect(matchingPreset({ ...near, distance: 0.10000000000000002 })).toBe('near-lossless');
  expect(matchingPreset({ ...near, distance: 0.11 })).toBe('custom');
});

it('returns to near lossless after using quality shortcuts', () => {
  const model = new AppController();
  Object.assign(model.settings, applyPreset(model.settings, 'near-lossless'));
  const root = render(EncodingSettings, {
    settings: model.settings, disabled: false,
    onchange: (next: Settings) => Object.assign(model.settings, next)
  });
  const shortcut = (name: string) => [...root.querySelectorAll<HTMLButtonElement>('.preset-item button')]
    .find((button) => button.getAttribute('aria-label') === name)!;
  flushSync(() => shortcut('Very high').click());
  expect(model.settings.preset).toBe('custom');
  flushSync(() => shortcut('Near lossless').click());
  expect(model.settings.preset).toBe('near-lossless');
  expect(root.textContent).toContain('Near-lossless comparison');
  expect([...root.querySelectorAll('option')].some((option) => option.value === 'screenshot')).toBe(false);
});


it('does not reactivate a preset after explicitly choosing Custom and changing unrelated settings', () => {
  const model = new AppController();
  Object.assign(model.settings, applyPreset(model.settings, 'near-lossless'), { preset: 'custom', encoderThreads: 2 });
  const root = render(EncodingSettings, {
    settings: model.settings, disabled: false,
    onchange: (next: Settings) => Object.assign(model.settings, next)
  });
  const cpu = [...root.querySelectorAll<HTMLButtonElement>('[role="tab"]')]
    .find((button) => button.textContent?.trim() === 'CPU & Jobs')!;
  flushSync(() => cpu.click());
  const input = root.querySelector<HTMLInputElement>('input[aria-label="Jobs at once slider"]')!;
  expect(input).toBeTruthy();
  flushSync(() => {
    input.value = '4';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(model.settings.preset).toBe('custom');
});
