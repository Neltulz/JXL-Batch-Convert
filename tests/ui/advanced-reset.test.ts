import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import AdvancedEncoding from '../../src/renderer/src/components/encoding/AdvancedEncoding.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('shows individual reset controls for changed advanced settings and restores each default', () => {
  const update = vi.fn();
  const settings = {
    ...defaultSettings(),
    mathMode: 'modular' as const,
    iffColor: 'unknown' as const,
    exrAssumeSrgb: false,
    assumeUntaggedSrgb: false,
    forceVardct: true,
    jpegFallback: false,
    compareNearLossless: false,
    compareJpegTranscode: false,
    progressive: true,
    groupOrder: 'center' as const,
    fasterDecoding: 3,
    buffering: 'full' as const,
    alphaDistance: 2,
    keepInvisible: false,
    noise: true,
    noiseIso: 50
  };
  const root = render(AdvancedEncoding, {
    settings,
    update,
    updateNumber: vi.fn(),
    open: true,
    onlyJpegTranscode: false,
    noAlphaInputs: false,
    unsupported: () => false
  });
  for (const [label, expected] of [
    ['Encoding mode', { mathMode: 'vardct' }],
    ['IFF source color', { iffColor: 'srgb' }],
    ['Untagged EXR color', { exrAssumeSrgb: true }],
    ['Assume untagged images are sRGB', { assumeUntaggedSrgb: true }],
    ['JPEG handling', { forceVardct: true, jpegFallback: true }],
    ['Progressive rendering', { progressive: false }],
    ['Progressive loading order', { groupOrder: 'auto' }],
    ['Faster decoding (0–4)', { fasterDecoding: 0 }],
    ['Encoder input buffering', { buffering: 'auto' }],
    ['Alpha distance (0–25)', { alphaDistance: 0 }],
    ['Preserve RGB beneath fully transparent pixels', { keepInvisible: true }],
    ['ISO', { noiseIso: 100 }]
  ] as const) {
    const button = root.querySelector<HTMLButtonElement>(
      `[aria-label="Reset ${label} to default"]`
    );
    expect(button, label).not.toBeNull();
    flushSync(() => button!.click());
    expect(update).toHaveBeenLastCalledWith(expected);
  }
  expect(
    root.querySelector<HTMLButtonElement>('[aria-label="Reset Photon noise synthesis to default"]')!
      .disabled
  ).toBe(true);
});

it('defaults the untagged sRGB checkbox on and updates it', () => {
  const update = vi.fn();
  const root = render(AdvancedEncoding, {
    settings: defaultSettings(),
    update,
    updateNumber: vi.fn(),
    onlyJpegTranscode: false,
    noAlphaInputs: false,
    unsupported: () => false
  });
  const label = [...root.querySelectorAll<HTMLLabelElement>('label')].find(
    (item) => item.textContent?.trim() === 'Assume untagged images are sRGB'
  )!;
  const input = root.querySelector<HTMLInputElement>(`input[id="${label.htmlFor}"]`)!;
  expect(input.checked).toBe(true);
  flushSync(() => input.click());
  expect(update).toHaveBeenCalledWith({ assumeUntaggedSrgb: false });
});

it('omits reset controls for unchanged advanced settings', () => {
  const root = render(AdvancedEncoding, {
    settings: defaultSettings(),
    update: vi.fn(),
    updateNumber: vi.fn(),
    open: true,
    onlyJpegTranscode: false,
    noAlphaInputs: false,
    unsupported: () => false
  });
  expect(root.querySelectorAll('.reset-icon:not([aria-hidden="true"])')).toHaveLength(0);
});
