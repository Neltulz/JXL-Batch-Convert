import { afterEach, expect, it, vi } from 'vitest';
import { createConversionEventBatcher } from '../../src/renderer/src/lib/conversion-event-batcher';
import type { ConversionEvent } from '../../src/shared/types';

afterEach(() => vi.useRealTimers());
it('delivers a large stream in bounded turns without losing or reordering events', () => {
  vi.useFakeTimers();
  const received: ConversionEvent[] = [];
  const batcher = createConversionEventBatcher((event) => received.push(event));
  const events: ConversionEvent[] = Array.from({ length: 3200 }, (_, i) => ({
    type: 'progress',
    completed: i,
    total: 3200
  }));
  for (const event of events) batcher.push(event);
  expect(received).toHaveLength(0);
  vi.advanceTimersByTime(32);
  expect(received).toHaveLength(128);
  vi.runAllTimers();
  expect(received).toEqual(events);
  batcher.dispose();
});
it('flushes pending events on disposal without delivering any twice', () => {
  vi.useFakeTimers();
  const delivered = vi.fn();
  const batcher = createConversionEventBatcher(delivered);
  batcher.push({ type: 'progress', completed: 1, total: 1 });
  batcher.dispose();
  vi.runAllTimers();
  expect(delivered).toHaveBeenCalledTimes(1);
});
