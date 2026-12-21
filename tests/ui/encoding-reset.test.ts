import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import EncodingSettings from '../../src/renderer/src/components/EncodingSettings.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('confirms before resetting all encoding pages while preserving other settings', () => {
  const settings = {
    ...defaultSettings('custom.exe'), distance: 3, effort: 10, maxJobs: 2,
    mathMode: 'modular' as const, minFreeDiskMiB: 700, outputPrefix: 'keep-'
  };
  const onchange = vi.fn();
  const root = render(EncodingSettings, {
    settings, onchange, disabled: false,
    cpu: { model: 'CPU', logicalThreads: 12, recommendedJobs: 6 }
  });
  const reset = [...root.querySelectorAll<HTMLButtonElement>('button')].find(
    (button) => button.textContent?.trim() === 'Reset all pages'
  )!;
  expect(reset.disabled).toBe(false);
  expect(reset.closest('.settings-page-scroll')).toBeNull();
  flushSync(() => reset.click());
  expect(onchange).not.toHaveBeenCalled();
  const dialog = root.querySelector('dialog')!;
  expect(dialog.textContent).toContain('per-file choices will not change');
  const confirm = [...dialog.querySelectorAll<HTMLButtonElement>('button')].find(
    (button) => button.textContent?.trim() === 'Reset all pages'
  )!;
  flushSync(() => confirm.click());
  expect(onchange).toHaveBeenCalledWith(expect.objectContaining({
    distance: 1, effort: 7, maxJobs: 6, mathMode: 'vardct', preset: 'default',
    minFreeDiskMiB: 256, outputPrefix: 'keep-', cjxlPath: 'custom.exe'
  }));
});

it('resets image bit depth without changing other encoding settings when the preset is already default', () => {
  const settings = {
    ...defaultSettings(),
    outputBitDepth: 8 as const,
    distance: 2,
    effort: 5,
    mathMode: 'modular' as const
  };
  const onchange = vi.fn();
  const root = render(EncodingSettings, { settings, disabled: false, onchange });
  const reset = root.querySelector<HTMLButtonElement>(
    '[aria-label="Reset Image settings group to default"]'
  )!;
  flushSync(() => reset.click());
  expect(onchange).not.toHaveBeenCalled();
  flushSync(() => root.querySelector<HTMLButtonElement>('dialog .variant-danger')!.click());
  expect(onchange).toHaveBeenCalledWith({ ...settings, outputBitDepth: 'auto' });
});

it.each([
  [
    'Quality',
    { preset: 'custom', outputBitDepth: 'auto', distance: 1, showQuality: false, effort: 7 }
  ],
  ['CPU & Jobs', { maxJobs: 8, encoderThreads: 'auto', manualEncoderThreads: 2 }],
  [
    'Advanced Encoding',
    {
      exrAssumeSrgb: true,
      iffColor: 'srgb',
      mathMode: 'vardct',
      forceVardct: true,
      progressive: false,
      fasterDecoding: 0,
      alphaDistance: 0,
      keepInvisible: true,
      groupOrder: 'auto',
      buffering: 'auto',
      noise: false,
      noiseIso: 100,
      jpegFallback: true
    }
  ],
  [
    'Resource Limits',
    {
      encoderTimeoutMinutes: 120,
      minFreeDiskMiB: 256,
      minFreeMemoryMiB: 512,
      estimatedJobMemoryMiB: 512
    }
  ]
] as const)('resets only the %s page', (page, patch) => {
  const settings = {
    ...defaultSettings('custom-cjxl.exe'),
    preset: 'custom' as const,
    distance: 3,
    effort: 10,
    outputBitDepth: 8 as const,
    showQuality: true,
    exrAssumeSrgb: false,
    iffColor: 'unknown' as const,
    maxJobs: 3,
    encoderThreads: 1,
    manualEncoderThreads: 1,
    encoderTimeoutMinutes: 8,
    minFreeDiskMiB: 500,
    minFreeMemoryMiB: 1024,
    estimatedJobMemoryMiB: 999,
    mathMode: 'modular' as const,
    forceVardct: true,
    progressive: true,
    fasterDecoding: 1,
    alphaDistance: 2,
    keepInvisible: false,
    groupOrder: 'center' as const,
    buffering: 'full' as const,
    noise: true,
    noiseIso: 200,
    jpegFallback: false,
    outputPrefix: 'keep-'
  };
  const onchange = vi.fn();
  const root = render(EncodingSettings, {
    settings,
    onchange,
    disabled: false,
    cpu: { model: 'CPU', logicalThreads: 16, recommendedJobs: 8 }
  });
  const tab = [...root.querySelectorAll<HTMLButtonElement>('[role="tab"]')].find(
    (node) => node.textContent?.trim() === page
  )!;
  flushSync(() => tab.click());
  const reset = [...root.querySelectorAll<HTMLButtonElement>('button')].find(
    (button) => button.textContent?.trim() === "Reset this page's settings"
  )!;
  expect(reset.disabled).toBe(false);
  expect(reset.closest('[role="tabpanel"]')?.getAttribute('aria-labelledby')).toBe(tab.id);
  flushSync(() => reset.click());
  expect(onchange).not.toHaveBeenCalled();
  const dialog = root.querySelector('dialog')!;
  expect(dialog.open).toBe(true);
  expect(dialog.textContent).toContain(page);
  const confirm = [...dialog.querySelectorAll<HTMLButtonElement>('button')].find(
    (button) => button.textContent?.trim() === 'Reset settings'
  )!;
  flushSync(() => confirm.click());
  expect(onchange).toHaveBeenCalledWith({ ...settings, ...patch });
});

it('disables reset on every default page and while settings are locked', () => {
  const root = render(EncodingSettings, {
    settings: defaultSettings(),
    onchange: vi.fn(),
    disabled: false
  });
  const reset = [...root.querySelectorAll<HTMLButtonElement>('button')].find(
    (button) => button.textContent?.trim() === "Reset this page's settings"
  )!;
  for (const tab of root.querySelectorAll<HTMLButtonElement>('[role="tab"]')) {
    flushSync(() => tab.click());
    expect(reset.disabled).toBe(true);
  }
  const locked = render(EncodingSettings, {
    settings: { ...defaultSettings(), effort: 8 },
    onchange: vi.fn(),
    disabled: true
  });
  expect(
    [...locked.querySelectorAll<HTMLButtonElement>('button')].find(
      (button) => button.textContent?.trim() === "Reset this page's settings"
    )!.disabled
  ).toBe(true);
});

it('leaves settings unchanged when confirmation is cancelled', () => {
  const onchange = vi.fn();
  const root = render(EncodingSettings, {
    settings: { ...defaultSettings(), effort: 10 },
    onchange,
    disabled: false
  });
  const reset = [...root.querySelectorAll<HTMLButtonElement>('button')].find(
    (button) => button.textContent?.trim() === "Reset this page's settings"
  )!;
  flushSync(() => reset.click());
  const dialog = root.querySelector('dialog')!;
  const cancel = [...dialog.querySelectorAll<HTMLButtonElement>('button')].find(
    (button) => button.textContent?.trim() === 'Cancel'
  )!;
  flushSync(() => cancel.click());
  expect(onchange).not.toHaveBeenCalled();
});
