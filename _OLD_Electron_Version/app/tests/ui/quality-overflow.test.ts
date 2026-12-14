import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import QualityDistance from '../../src/renderer/src/components/encoding/QualityDistance.svelte';
import {
  distanceAtIndicator,
  shortcutIndicator
} from '../../src/renderer/src/components/encoding/shortcut-indicator';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it('interpolates the arrow between presets and clamps at the ends', () => {
  const anchors = [
    { distance: 5, x: 20 },
    { distance: 2, x: 80 },
    { distance: 0, x: 160 }
  ];
  expect(shortcutIndicator(9, anchors)).toBe(20);
  expect(shortcutIndicator(3.5, anchors)).toBe(50);
  expect(shortcutIndicator(1, anchors)).toBe(120);
  expect(shortcutIndicator(0, anchors)).toBe(160);
  expect(shortcutIndicator(1, [])).toBeNull();
  expect(distanceAtIndicator(50, anchors)).toBe(3.5);
  expect(distanceAtIndicator(120, anchors)).toBe(1);
  expect(distanceAtIndicator(200, anchors)).toBe(0);
});

it('drags the indicator between shortcuts and commits the new distance', () => {
  let frame: FrameRequestCallback = () => {};
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
    frame = callback;
    return 1;
  });
  vi.stubGlobal('cancelAnimationFrame', () => {});
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(1000);
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement
  ) {
    const index = Number(this.dataset.shortcutIndex ?? 0);
    const width = this.classList.contains('measure-overflow') ? 40 : 100;
    const left = this.dataset.shortcutIndex === undefined ? 0 : index * 100;
    return {
      x: left,
      y: 0,
      left,
      right: left + width,
      top: 0,
      bottom: 30,
      width,
      height: 30,
      toJSON: () => ({})
    };
  });
  Object.defineProperty(HTMLElement.prototype, 'setPointerCapture', {
    configurable: true,
    value: () => {}
  });
  const change = vi.fn();
  const root = render(QualityDistance, { distance: 1, defaultDistance: 1, onchange: change });
  flushSync(() => frame(0));
  const arrow = root.querySelector<HTMLElement>(
    '[aria-label="Adjust quality using preset indicator"]'
  )!;
  expect(arrow).not.toBeNull();
  const pointer = (type: string, x: number): void => {
    const event = new Event(type, { bubbles: true, cancelable: true });
    Object.defineProperties(event, {
      pointerId: { value: 1 },
      button: { value: 0 },
      clientX: { value: x }
    });
    flushSync(() => arrow.dispatchEvent(event));
  };
  pointer('pointerdown', 450);
  pointer('pointermove', 150);
  expect(change).not.toHaveBeenCalled();
  pointer('pointerup', 150);
  expect(change).toHaveBeenCalledWith(3);
});

it('keeps shortcuts in the group without an overflow menu', () => {
  let resize: () => void = () => {};
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(callback: () => void) {
        resize = callback;
      }
      observe() {}
      disconnect() {}
    }
  );
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(200);
  const change = vi.fn();
  const root = render(QualityDistance, { distance: 1, defaultDistance: 1, onchange: change });
  expect(root.querySelectorAll('.preset-item button')).toHaveLength(8);
  expect(root.querySelector('[aria-label="More quality shortcuts"]')).toBeNull();
  const lossless = [...root.querySelectorAll<HTMLButtonElement>('.preset-item button')].find(
    (button) => button.textContent?.includes('Lossless')
  )!;
  flushSync(() => lossless.click());
  expect(change).toHaveBeenCalledWith(0);
  flushSync(() => resize());
  expect(root.querySelectorAll('.preset-item button')).toHaveLength(8);
});
