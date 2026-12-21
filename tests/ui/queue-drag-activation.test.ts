import { ActivationController } from '@dnd-kit/abstract';
import { afterEach, expect, it, vi } from 'vitest';
import { QueueDragActivation } from '../../src/renderer/src/components/files/queue-drag-activation';

afterEach(() => vi.useRealTimers());

it('requires movement, allowing either a larger immediate drag or a small movement after a hold', () => {
  vi.useFakeTimers();
  const start = new PointerEvent('pointerdown', { clientX: 10, clientY: 10 });
  const move = (x: number) => new PointerEvent('pointermove', { clientX: x, clientY: 10 });
  const activated = vi.fn();
  const held = new ActivationController([new QueueDragActivation()], activated);
  held.onEvent(start);
  vi.advanceTimersByTime(200);
  expect(activated).not.toHaveBeenCalled();
  held.onEvent(move(13));
  expect(activated).toHaveBeenCalledTimes(1);

  const immediate = new ActivationController([new QueueDragActivation()], activated);
  immediate.onEvent(start);
  immediate.onEvent(move(18));
  expect(activated).toHaveBeenCalledTimes(2);
});
