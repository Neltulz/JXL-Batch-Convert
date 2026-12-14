import type { ConversionEvent } from '../../../shared/types';

/** Bound renderer work per turn while retaining all events in their original order. */
export function createConversionEventBatcher(deliver: (event: ConversionEvent) => void) {
  const pending: ConversionEvent[] = [];
  let timer: ReturnType<typeof setTimeout> | undefined;
  let closed = false;
  function drain(): void {
    timer = undefined;
    const events = pending.splice(0, 128);
    for (const event of events) deliver(event);
    if (pending.length && !closed) timer = setTimeout(drain, 32);
  }
  return {
    push(event: ConversionEvent): void {
      if (closed) return;
      pending.push(event);
      if (timer === undefined) timer = setTimeout(drain, 32);
    },
    dispose(): void {
      closed = true;
      if (timer !== undefined) clearTimeout(timer);
      timer = undefined;
      for (const event of pending.splice(0)) deliver(event);
    }
  };
}
