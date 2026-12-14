import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import QualityDistance from '../../src/renderer/src/components/encoding/QualityDistance.svelte';
import { hideTooltip } from '../../src/renderer/src/components/ui/overlays/no-lag-tooltip';
import { cleanup, installPopoverStub, render } from './helpers';

afterEach(async () => {
  hideTooltip(undefined, true);
  await cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('shows structured no-lag help when hovering the whole shortcut', () => {
  const restorePopover = installPopoverStub();
  vi.useFakeTimers();
  const onchange = vi.fn();
  const root = render(QualityDistance, { distance: 1, defaultDistance: 1, onchange });
  expect(root.querySelector('[title]')).toBeNull();
  const high = [...root.querySelectorAll<HTMLButtonElement>('.preset-item button')].find(
    (button) => button.querySelector('.preset-label')?.textContent?.trim() === 'High'
  )!;
  expect(high.hasAttribute('title')).toBe(false);
  const event = new Event('pointerenter');
  Object.defineProperties(event, {
    pointerType: { value: 'mouse' },
    clientX: { value: 20 },
    clientY: { value: 30 }
  });
  flushSync(() => high.dispatchEvent(event));
  vi.advanceTimersByTime(120);
  const tooltip = document.querySelector('[role="tooltip"]')!;
  expect(tooltip.querySelector('.no-lag-tooltip-heading')?.textContent).toContain('recommended');
  expect(tooltip.querySelector('.no-lag-tooltip-footer')?.textContent).toContain('varies by image');
  expect(high.getAttribute('aria-describedby')).toContain('shared-no-lag-tooltip');
  high.querySelector<HTMLElement>('.recommendation-star')!.click();
  expect(onchange).toHaveBeenCalledWith(1);
  root.querySelector<HTMLElement>('.lossless-warning')!.click();
  expect(onchange).toHaveBeenCalledWith(0);
  hideTooltip(undefined, true);
  restorePopover();
});

it('dismisses a pointer-focused shortcut tooltip on pointer exit but retains keyboard-focused help', () => {
  const restorePopover = installPopoverStub();
  vi.useFakeTimers();
  const root = render(QualityDistance, { distance: 1, defaultDistance: 1, onchange: vi.fn() });
  const button = [...root.querySelectorAll<HTMLButtonElement>('.preset-item button')].find(
    (node) => node.querySelector('.preset-label')?.textContent?.trim() === 'High'
  )!;
  flushSync(() => {
    button.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    button.focus();
    button.dispatchEvent(new Event('pointerenter'));
  });
  expect(button.getAttribute('aria-describedby')).toContain('shared-no-lag-tooltip');
  flushSync(() => button.dispatchEvent(new Event('pointerleave')));
  vi.advanceTimersByTime(80);
  expect(button.hasAttribute('aria-describedby')).toBe(false);
  flushSync(() => {
    button.blur();
    button.focus();
  });
  expect(button.getAttribute('aria-describedby')).toContain('shared-no-lag-tooltip');
  flushSync(() => button.dispatchEvent(new Event('pointerleave')));
  vi.advanceTimersByTime(100);
  expect(button.getAttribute('aria-describedby')).toContain('shared-no-lag-tooltip');
  hideTooltip(undefined, true);
  restorePopover();
});
