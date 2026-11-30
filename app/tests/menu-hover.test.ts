import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { createHoverDelay } from '../src/renderer/src/components/menu/hover-delay';
beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());
it('waits 500ms and does not restart the timer on repeated movement within the same item', () => {
  const hover = createHoverDelay();
  const open = vi.fn();
  hover.schedule('theme', open);
  vi.advanceTimersByTime(300);
  hover.schedule('theme', open);
  vi.advanceTimersByTime(199);
  expect(open).not.toHaveBeenCalled();
  vi.advanceTimersByTime(1);
  expect(open).toHaveBeenCalledOnce();
});
it('cancels opening when the pointer leaves and restarts the delay for a different item', () => {
  const hover = createHoverDelay();
  const first = vi.fn();
  const second = vi.fn();
  hover.schedule('view', first);
  vi.advanceTimersByTime(400);
  hover.schedule('help', second);
  vi.advanceTimersByTime(499);
  expect(first).not.toHaveBeenCalled();
  expect(second).not.toHaveBeenCalled();
  hover.cancel();
  vi.advanceTimersByTime(1000);
  expect(second).not.toHaveBeenCalled();
});
