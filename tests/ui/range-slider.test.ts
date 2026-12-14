import { afterEach, expect, it } from 'vitest';
import RangeSlider from '../../src/renderer/src/components/ui/controls/RangeSlider.svelte';
import QualityDistance from '../../src/renderer/src/components/encoding/QualityDistance.svelte';
import AdvancedEncoding from '../../src/renderer/src/components/encoding/AdvancedEncoding.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { vi } from 'vitest';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('uses the full track at the maximum and no fill at the minimum', () => {
  const minimum = render(RangeSlider, { min: 1, max: 10, value: 1 }).querySelector('input')!;
  const maximum = render(RangeSlider, { min: 1, max: 10, value: 10 }).querySelector('input')!;
  expect(minimum.style.getPropertyValue('--slider-progress')).toBe('0%');
  expect(maximum.style.getPropertyValue('--slider-progress')).toBe('100%');
});

it('uses the shared track styling and quality color for the quality slider', () => {
  const root = render(QualityDistance, { distance: 0, defaultDistance: 1, onchange: vi.fn() });
  const slider = root.querySelector<HTMLInputElement>('input[type="range"]')!;
  expect(slider.className).toContain('svelte-');
  expect(slider.style.getPropertyValue('--quality-color')).toBe('hsl(15 75% 48%)');
  expect(slider.style.getPropertyValue('--slider-progress')).toBe('100%');
  const other = render(RangeSlider, { min: 1, max: 10, value: 10 }).querySelector('input')!;
  expect(slider.className).toBe(other.className);
});

it('colors alpha distance consistently with image quality', () => {
  for (const [distance, color] of [
    [0, 'hsl(120 75% 48%)'],
    [1.5, 'hsl(60 75% 48%)'],
    [25, 'hsl(0 75% 48%)']
  ] as const) {
    const root = render(AdvancedEncoding, {
      settings: { ...defaultSettings(), alphaDistance: distance },
      update: vi.fn(),
      updateNumber: vi.fn(),
      open: true,
      onlyJpegTranscode: false,
      noAlphaInputs: false,
      unsupported: () => false
    });
    const slider = root.querySelector<HTMLInputElement>(
      '[aria-label="Alpha distance (0–25) slider"]'
    )!;
    expect(slider.style.getPropertyValue('--quality-color')).toBe(color);
  }
});
