import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import NumberInput from '../../src/renderer/src/components/ui/controls/NumberInput.svelte';
import type { NumberFlyoutPlacement } from '../../src/renderer/src/components/ui/controls/number-flyout-placement';
import { cleanup, installPopoverStub, render } from './helpers';

let restorePopover: () => void;
beforeEach(() => {
  restorePopover = installPopoverStub();
  vi.useFakeTimers();
});
afterEach(async () => {
  await cleanup();
  restorePopover();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function fixture(left = 452, top = 100, flyoutPlacement: NumberFlyoutPlacement = 'auto') {
  const change = vi.fn();
  const root = render(NumberInput, {
    quiet: true,
    flyoutPlacement,
    value: 10,
    resetValue: 7,
    min: 1,
    max: 11,
    onvaluechange: change
  });
  root.style.overflow = 'hidden';
  const input = root.querySelector('input')!;
  const frame = input.parentElement!;
  const flyout = frame.querySelector<HTMLElement>('.number-actions')!;
  let rect = DOMRect.fromRect({ x: left, y: top, width: 48, height: 36 });
  vi.spyOn(frame, 'getBoundingClientRect').mockImplementation(() => rect);
  vi.spyOn(flyout, 'getBoundingClientRect').mockImplementation(() =>
    DOMRect.fromRect({ width: 90, height: 36 })
  );
  return { root, input, frame, flyout, change, move: (next: DOMRect) => (rect = next) };
}

it('opens quiet actions in the top layer to the right without changing the numeric field', () => {
  const { input, frame, flyout } = fixture();
  expect(flyout.getAttribute('popover')).toBe('manual');
  expect(flyout.dataset.testOpen).toBeUndefined();
  frame.dispatchEvent(new Event('pointerenter'));
  expect(flyout.dataset.testOpen).toBe('true');
  expect(flyout.style.left).toBe('506px');
  expect(flyout.style.top).toBe('100px');
  expect(flyout.style.height).toBe('36px');
  expect(input.value).toBe('10');
  expect(frame.style.transform).toBe('');
});

it('keeps the flyout usable across the hover gap and hides it after leaving both surfaces', () => {
  const { frame, flyout } = fixture();
  frame.dispatchEvent(new Event('pointerenter'));
  frame.dispatchEvent(new Event('pointerleave'));
  vi.advanceTimersByTime(50);
  expect(flyout.dataset.testOpen).toBe('true');
  flyout.dispatchEvent(new Event('pointerenter'));
  vi.advanceTimersByTime(100);
  expect(flyout.dataset.testOpen).toBe('true');
  flyout.dispatchEvent(new Event('pointerleave'));
  vi.advanceTimersByTime(499);
  expect(flyout.dataset.closing).toBeUndefined();
  vi.advanceTimersByTime(1);
  expect(flyout.dataset.closing).toBe('true');
  expect(flyout.dataset.testOpen).toBe('true');
  flyout.dispatchEvent(new Event('pointerenter'));
  expect(flyout.dataset.closing).toBeUndefined();
  vi.advanceTimersByTime(150);
  expect(flyout.dataset.testOpen).toBe('true');
  flyout.dispatchEvent(new Event('pointerleave'));
  vi.advanceTimersByTime(650);
  expect(flyout.dataset.testOpen).toBeUndefined();
});

it('opens for keyboard focus, preserves focus between its controls, and keeps actions working', () => {
  const { input, flyout, change } = fixture();
  flushSync(() => input.focus());
  expect(flyout.dataset.testOpen).toBe('true');
  const increase = flyout.querySelector<HTMLButtonElement>('[aria-label="Increase value"]')!;
  flushSync(() => increase.focus());
  vi.advanceTimersByTime(150);
  expect(flyout.dataset.testOpen).toBe('true');
  flushSync(() => increase.click());
  expect(input.value).toBe('11');
  expect(change).toHaveBeenLastCalledWith(11);
  increase.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
  expect(flyout.dataset.testOpen).toBeUndefined();
  expect(document.activeElement).toBe(input);
});

it('closes immediately on an outside pointer press', () => {
  const { input, frame, flyout } = fixture();
  flushSync(() => input.focus());
  expect(flyout.dataset.testOpen).toBe('true');
  document.body.dispatchEvent(new Event('pointerdown', { bubbles: true }));
  expect(flyout.dataset.testOpen).toBeUndefined();
  expect(frame.dataset.instantDismiss).toBe('true');
  expect(document.activeElement).not.toBe(input);
});

it('keeps both corners inside a narrow window and follows scrolling', () => {
  const { frame, flyout, move } = fixture(window.innerWidth - 56);
  frame.dispatchEvent(new Event('pointerenter'));
  expect(Number.parseFloat(flyout.style.left) + 90).toBeLessThanOrEqual(window.innerWidth - 8);
  expect(flyout.style.top).toBe('100px');
  expect(frame.dataset.numberFlyoutSide).toBe('left');
  move(DOMRect.fromRect({ x: 452, y: 60, width: 48, height: 36 }));
  document.dispatchEvent(new Event('scroll'));
  expect(flyout.style.left).toBe('506px');
  expect(flyout.style.top).toBe('60px');
  expect(frame.dataset.numberFlyoutSide).toBe('right');
});

it('falls back above a bottom-preferred field near the bottom window edge', () => {
  const { frame, flyout } = fixture(window.innerWidth - 56, window.innerHeight - 44, 'bottom');
  frame.dispatchEvent(new Event('pointerenter'));
  expect(flyout.style.top).toBe(`${window.innerHeight - 86}px`);
  expect(frame.dataset.numberFlyoutSide).toBe('top');
});

it.each([
  ['right', '506px', '100px'],
  ['left', '356px', '100px'],
  ['top', '431px', '58px'],
  ['bottom', '431px', '142px']
] as const)('honors %s placement and supplies arrow coordinates', (placement, left, top) => {
  const { frame, flyout } = fixture(452, 100, placement);
  frame.dispatchEvent(new Event('pointerenter'));
  expect(frame.dataset.numberFlyoutSide).toBe(placement);
  expect(flyout.style.left).toBe(left);
  expect(flyout.style.top).toBe(top);
  if (placement === 'right' || placement === 'left') {
    expect(flyout.style.getPropertyValue('--flyout-arrow-y')).toBe('18px');
  } else {
    expect(flyout.style.getPropertyValue('--flyout-arrow-x')).toBe('45px');
  }
});

it('leaves ordinary number actions in the field without a popover', () => {
  const root = render(NumberInput, { value: 10 });
  const frame = root.querySelector('input')!.parentElement!;
  const actions = frame.querySelector<HTMLElement>('.number-actions')!;
  frame.dispatchEvent(new Event('pointerenter'));
  expect(actions.hasAttribute('popover')).toBe(false);
  expect(actions.dataset.testOpen).toBeUndefined();
});
