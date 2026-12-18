import { afterEach, expect, it, vi } from 'vitest';
import {
  hideTooltip,
  moveTooltip,
  showTooltip
} from '../../src/renderer/src/components/ui/overlays/no-lag-tooltip';

afterEach(() => {
  hideTooltip(undefined, true);
  vi.useRealTimers();
  vi.restoreAllMocks();
  delete document.documentElement.dataset.reduceMotion;
});

it('delays first hover, cancels abandoned hovers, and switches immediately between visible tips', () => {
  vi.useFakeTimers();
  let open = false;
  const matches = HTMLElement.prototype.matches;
  vi.spyOn(HTMLElement.prototype, 'matches').mockImplementation(function (
    this: HTMLElement,
    selector
  ) {
    return selector === ':popover-open' ? open : matches.call(this, selector);
  });
  Object.defineProperty(HTMLElement.prototype, 'showPopover', {
    configurable: true,
    value: () => {
      open = true;
    }
  });
  Object.defineProperty(HTMLElement.prototype, 'hidePopover', {
    configurable: true,
    value: () => {
      open = false;
    }
  });
  const first = document.createElement('span');
  const second = document.createElement('span');
  document.body.append(first, second);
  first.setAttribute('aria-describedby', 'existing-help');
  showTooltip(first, 'First explanation', { x: 10, y: 10 });
  vi.advanceTimersByTime(100);
  expect(first.getAttribute('aria-describedby')).toBe('existing-help');
  hideTooltip(first);
  vi.advanceTimersByTime(200);
  expect(first.getAttribute('aria-describedby')).toBe('existing-help');

  showTooltip(first, 'First explanation', { x: 10, y: 10 });
  moveTooltip(first, { x: 20, y: 20 });
  vi.advanceTimersByTime(120);
  expect(first.getAttribute('aria-describedby')).toBe('existing-help shared-no-lag-tooltip');
  const surface = document.getElementById('shared-no-lag-tooltip')!;
  const beforeLeave = surface.style.transform;
  hideTooltip(first);
  const moveDuringDelay = new Event('pointermove');
  Object.defineProperties(moveDuringDelay, { clientX: { value: 80 }, clientY: { value: 80 } });
  document.dispatchEvent(moveDuringDelay);
  vi.advanceTimersByTime(20);
  expect(surface.style.transform).not.toBe(beforeLeave);
  expect(surface.dataset.visible).toBe('true');
  showTooltip(second, 'Second explanation', { x: 30, y: 30 });
  expect(first.getAttribute('aria-describedby')).toBe('existing-help');
  expect(second.getAttribute('aria-describedby')).toBe('shared-no-lag-tooltip');
  expect(document.getElementById('shared-no-lag-tooltip')?.textContent).toBe('Second explanation');
  vi.advanceTimersByTime(20);
  expect(surface.dataset.visible).toBe('true');
  hideTooltip(second, true);
  expect(surface.dataset.visible).toBe('false');
  expect(open).toBe(true);
  showTooltip(first, 'First explanation', { x: 50, y: 50 });
  expect(surface.dataset.visible).toBe('true');
  vi.advanceTimersByTime(120);
  expect(open).toBe(true);
  hideTooltip(first, true);
  const beforeMove = surface.style.transform;
  const move = new Event('pointermove');
  Object.defineProperties(move, { clientX: { value: 150 }, clientY: { value: 150 } });
  document.dispatchEvent(move);
  vi.advanceTimersByTime(20);
  expect(surface.style.transform).not.toBe(beforeMove);
  vi.advanceTimersByTime(120);
  expect(open).toBe(false);
  const afterFade = surface.style.transform;
  document.dispatchEvent(move);
  vi.advanceTimersByTime(20);
  expect(surface.style.transform).toBe(afterFade);
  showTooltip(first, 'Keyboard explanation');
  const keyboardPosition = surface.style.transform;
  hideTooltip(first, true);
  document.dispatchEvent(move);
  vi.advanceTimersByTime(20);
  expect(surface.style.transform).toBe(keyboardPosition);
  vi.advanceTimersByTime(120);
  first.remove();
  second.remove();
});


it('closes without a fade when reduced motion is selected in the app', () => {
  vi.useFakeTimers();
  document.documentElement.dataset.reduceMotion = 'true';
  let open = false;
  const matches = HTMLElement.prototype.matches;
  vi.spyOn(HTMLElement.prototype, 'matches').mockImplementation(function (this: HTMLElement, selector) {
    return selector === ':popover-open' ? open : matches.call(this, selector);
  });
  Object.defineProperty(HTMLElement.prototype, 'showPopover', { configurable: true, value: () => { open = true; } });
  Object.defineProperty(HTMLElement.prototype, 'hidePopover', { configurable: true, value: () => { open = false; } });
  const trigger = document.createElement('span'); document.body.append(trigger);
  showTooltip(trigger, 'Help');
  vi.advanceTimersByTime(120);
  expect(open).toBe(true);
  hideTooltip(trigger, true);
  expect(open).toBe(false);
  trigger.remove();
});
