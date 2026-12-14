import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import EncodingSettings from '../../src/renderer/src/components/EncodingSettings.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { encoderArguments } from '../../src/main/conversion/arguments';
import { distanceFromQuality, qualityFromDistance } from '../../src/shared/quality';
import {
  MIN_SLIDER_QUALITY,
  positionFromQuality,
  qualityFromPosition,
  snapDistance
} from '../../src/renderer/src/components/encoding/quality-slider';
import type { Settings } from '../../src/shared/types';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, render } from './helpers';

afterEach(cleanup);

function inputFor(root: HTMLElement, label: string): HTMLInputElement | null {
  const named = [...root.querySelectorAll<HTMLInputElement>('input[aria-label]')].find(
    (input) => input.getAttribute('aria-label') === label
  );
  if (named) return named;
  const field = [...root.querySelectorAll('label')].find((node) => node.textContent === label);
  return field ? root.querySelector(`[id="${field.htmlFor}"]`) : null;
}

function change(input: HTMLInputElement, value: number): void {
  flushSync(() => {
    // Happy DOM uses floating-point remainder for decimal step validation and
    // incorrectly rejects valid values such as 75 at step 0.1. Keep its range
    // checks while exercising the actual input/change handlers.
    input.step = 'any';
    input.value = String(value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new Event('change', { bubbles: true }));
  });
}

it('resets an emptied quality or distance value to the default on blur', () => {
  const settings = { ...defaultSettings(), distance: 2 };
  const onChange = vi.fn();
  const root = render(EncodingSettings, { settings, disabled: false, onchange: onChange });
  for (const label of ['Quality (approximate)', 'Distance']) {
    const input = inputFor(root, label)!;
    flushSync(() => {
      input.value = '';
      input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    flushSync(() => input.dispatchEvent(new FocusEvent('blur', { bubbles: true })));
    expect(input.value).not.toBe('');
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ distance: defaultSettings().distance })
    );
  }
});

it('shows both values without rounding or replacing the canonical distance', () => {
  const settings = new AppController().settings;
  settings.distance = 0.01;
  const root = render(EncodingSettings, {
    settings,
    disabled: false,
    onchange: (next: Settings) => Object.assign(settings, next)
  });
  expect(
    [...root.querySelectorAll('h3')]
      .find((heading) => heading.textContent?.trim() === 'Quality')
      ?.textContent?.trim()
  ).toBe('Quality');
  expect(Number(inputFor(root, 'Quality (approximate)')!.value)).toBeLessThan(100);
  expect(Number(inputFor(root, 'Distance')!.value)).toBe(0.01);
  expect(settings.distance).toBe(0.01);
  expect(settings.preset).toBe('default');
});

it('rounds displayed distance without changing it or hiding a tiny lossy value', () => {
  const settings = new AppController().settings;
  settings.distance = 7.2916666667;
  const root = render(EncodingSettings, {
    settings,
    disabled: false,
    onchange: (next: Settings) => Object.assign(settings, next)
  });
  expect(inputFor(root, 'Distance')!.value).toBe('7.29');
  expect(settings.distance).toBe(7.2916666667);
  flushSync(() => {
    settings.distance = 0.001;
  });
  expect(inputFor(root, 'Distance')!.value).toBe('0.001');
});

it('uses distance 1.5 as the yellow threshold and moves toward red above it', () => {
  const settings = new AppController().settings;
  const root = render(EncodingSettings, {
    settings,
    disabled: false,
    onchange: (next: Settings) => Object.assign(settings, next)
  });
  const slider = root.querySelector<HTMLInputElement>('[aria-label="Quality / distance"]')!;
  change(inputFor(root, 'Distance')!, 1.5);
  expect(slider.style.getPropertyValue('--quality-color')).toBe('hsl(60 75% 48%)');
  change(inputFor(root, 'Distance')!, 2);
  expect(slider.style.getPropertyValue('--quality-color')).toBe('hsl(51.4 75% 48%)');
});

it('synchronizes both editable values and sends one encoder target', () => {
  const settings = new AppController().settings;
  const root = render(EncodingSettings, {
    settings,
    disabled: false,
    onchange: (next: Settings) => Object.assign(settings, next)
  });
  change(inputFor(root, 'Quality (approximate)')!, 75);
  expect(settings.distance).toBe(distanceFromQuality(75));
  expect(Number(inputFor(root, 'Distance')!.value)).toBeCloseTo(settings.distance);
  expect(settings.preset).toBe('custom');
  change(inputFor(root, 'Distance')!, 1.5);
  expect(Number(inputFor(root, 'Quality (approximate)')!.value)).toBe(qualityFromDistance(1.5));
  change(inputFor(root, 'Quality (approximate)')!, 100);
  expect(settings.distance).toBe(0);
  const args = encoderArguments('source.png', 'output.jxl', settings, 1);
  expect(args.filter((arg) => arg.startsWith('--distance='))).toEqual(['--distance=0']);
  expect(args.some((arg) => /^--quality|^-q(?:=|$)/.test(arg))).toBe(false);
});

it('previews slider movement without writing until committed', () => {
  const settings = new AppController().settings;
  const root = render(EncodingSettings, {
    settings,
    disabled: false,
    onchange: (next: Settings) => Object.assign(settings, next)
  });
  const slider = root.querySelector<HTMLInputElement>('[aria-label="Quality / distance"]')!;
  const before = settings.distance;
  flushSync(() => {
    slider.value = '0';
    slider.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(slider.style.getPropertyValue('--quality-color')).toBe('hsl(0 75% 48%)');
  flushSync(() => {
    slider.value = '50';
    slider.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(slider.style.getPropertyValue('--quality-color')).toBe('hsl(99.9 75% 48%)');
  flushSync(() => {
    slider.value = '75';
    slider.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(settings.distance).toBe(before);
  expect(slider.style.getPropertyValue('--slider-progress')).toBe('75%');
  expect(slider.style.getPropertyValue('--quality-color')).toBe('hsl(60.7 75% 48%)');
  expect(Number(inputFor(root, 'Distance')!.value)).toBeCloseTo(
    distanceFromQuality(qualityFromPosition(75))
  );
  flushSync(() => slider.dispatchEvent(new Event('change', { bubbles: true })));
  expect(settings.distance).toBe(distanceFromQuality(qualityFromPosition(75)));
});

it('gives higher quality more slider travel while preserving endpoints and reversibility', () => {
  expect(qualityFromPosition(0)).toBe(MIN_SLIDER_QUALITY);
  expect(qualityFromPosition(50)).toBeCloseTo(93.1944444);
  expect(qualityFromPosition(100)).toBe(100);
  for (const quality of [MIN_SLIDER_QUALITY, 50, 90, 99.9, 100]) {
    expect(qualityFromPosition(positionFromQuality(quality))).toBeCloseTo(quality, 8);
  }
});

it('snaps a nearby drag to the exact preset and keeps the numeric input precise', () => {
  const settings = new AppController().settings;
  const root = render(EncodingSettings, {
    settings,
    disabled: false,
    onchange: (next: Settings) => Object.assign(settings, next)
  });
  const slider = root.querySelector<HTMLInputElement>('[aria-label="Quality / distance"]')!;
  const nearPosition = positionFromQuality(qualityFromDistance(0.1));
  expect(snapDistance(nearPosition + 0.5, [{ distance: 0.1 }, { distance: 0 }])).toBe(0.1);
  expect(
    snapDistance(nearPosition + 2.5, [{ distance: 0.1, snapRadius: 3 }, { distance: 0 }])
  ).toBe(0.1);
  expect(snapDistance(nearPosition + 2.5, [{ distance: 0.1 }])).toBeNull();
  expect(snapDistance(50, [{ distance: 0.1 }, { distance: 0 }])).toBeNull();
  flushSync(() => {
    slider.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    slider.value = (nearPosition + 2.5).toFixed(1);
    slider.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(Number(inputFor(root, 'Distance')!.value)).toBe(0.1);
  expect(settings.distance).toBe(1);
  flushSync(() => slider.dispatchEvent(new Event('change', { bubbles: true })));
  expect(settings.distance).toBe(0.1);
  flushSync(() => {
    slider.dispatchEvent(new Event('pointerup', { bubbles: true }));
    slider.value = (nearPosition + 2.5).toFixed(1);
    slider.dispatchEvent(new Event('input', { bubbles: true }));
  });
  change(inputFor(root, 'Distance')!, 0.13);
  expect(settings.distance).toBe(0.13);
});

it('stops the slider at distance 5 while retaining larger typed distances', () => {
  const settings = new AppController().settings;
  const root = render(EncodingSettings, {
    settings,
    disabled: false,
    onchange: (next: Settings) => Object.assign(settings, next)
  });
  const slider = root.querySelector<HTMLInputElement>('[aria-label="Quality / distance"]')!;
  flushSync(() => {
    slider.value = '0';
    slider.dispatchEvent(new Event('input', { bubbles: true }));
    slider.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(settings.distance).toBe(5);
  change(inputFor(root, 'Distance')!, 10);
  expect(settings.distance).toBe(10);
  expect(Number(slider.value)).toBe(0);
  expect(Number(inputFor(root, 'Distance')!.value)).toBe(10);
  change(inputFor(root, 'Quality (approximate)')!, 25);
  expect(settings.distance).toBeGreaterThan(5);
  expect(Number(slider.value)).toBe(0);
});

it('selects near lossless after dragging the slider all the way to pixel lossless', () => {
  const settings = new AppController().settings;
  const root = render(EncodingSettings, {
    settings,
    disabled: false,
    onchange: (next: Settings) => Object.assign(settings, next)
  });
  const slider = root.querySelector<HTMLInputElement>('[aria-label="Quality / distance"]')!;
  flushSync(() => {
    slider.value = '100';
    slider.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(inputFor(root, 'Distance')!.value).toBe('0');
  expect(slider.style.getPropertyValue('--slider-progress')).toBe('100%');
  expect(slider.style.getPropertyValue('--quality-color')).toBe('hsl(15 75% 48%)');
  const near = [...root.querySelectorAll<HTMLButtonElement>('.preset-item button')].find(
    (button) => button.getAttribute('aria-label') === 'Near lossless'
  )!;
  flushSync(() => near.click());
  expect(settings.distance).toBe(0.1);
  expect(inputFor(root, 'Distance')!.value).toBe('0.1');
  expect(near.getAttribute('aria-pressed')).toBe('true');
  flushSync(() => {
    slider.value = '100';
    slider.dispatchEvent(new Event('input', { bubbles: true }));
    slider.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(settings.distance).toBe(0);
  flushSync(() => near.click());
  expect(settings.distance).toBe(0.1);
  expect(inputFor(root, 'Distance')!.value).toBe('0.1');
});

it('applies quality shortcuts without changing other encoding settings and marks custom values', () => {
  const settings = new AppController().settings;
  const originalEffort = settings.effort;
  const originalMode = settings.mathMode;
  const root = render(EncodingSettings, {
    settings,
    disabled: false,
    onchange: (next: Settings) => Object.assign(settings, next)
  });
  const group = root.querySelector('[aria-label="Quality shortcuts"]')!;
  const button = (label: string): HTMLButtonElement =>
    [...group.querySelectorAll('button')].find(
      (node) => node.querySelector('.preset-label')?.textContent?.trim() === label
    )!;
  expect(group.querySelectorAll('button')).toHaveLength(8);
  expect(group.querySelector('.recommendation-star')?.textContent?.trim()).toBe('★');
  expect(group.querySelector('.lossless-warning')?.textContent?.trim()).toBe('⚠');
  expect(button('High').getAttribute('aria-pressed')).toBe('true');
  flushSync(() => button('Near lossless').click());
  expect(settings.distance).toBe(0.1);
  expect(settings.effort).toBe(originalEffort);
  expect(settings.mathMode).toBe(originalMode);
  expect(button('Near lossless').getAttribute('aria-pressed')).toBe('true');
  change(inputFor(root, 'Distance')!, 0.37);
  expect(
    [...group.querySelectorAll('button')].every(
      (node) => node.getAttribute('aria-pressed') === 'false'
    )
  ).toBe(true);
});
