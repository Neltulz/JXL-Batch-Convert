import { ActivationConstraint } from '@dnd-kit/abstract';

/** Holding alone is a click; a deliberate movement starts the drag. */
export class QueueDragActivation extends ActivationConstraint<PointerEvent> {
  private start: { x: number; y: number; time: number } | undefined;

  constructor() { super({}); }

  onEvent(event: PointerEvent): void {
    if (event.type === 'pointerdown') {
      this.start = { x: event.clientX, y: event.clientY, time: Date.now() };
    } else if (event.type === 'pointermove' && this.start) {
      const distance = Math.hypot(event.clientX - this.start.x, event.clientY - this.start.y);
      if (distance >= 8 || (Date.now() - this.start.time >= 150 && distance >= 3)) {
        this.activate(event);
      }
    } else if (event.type === 'pointerup' || event.type === 'pointercancel') {
      this.abort();
    }
  }

  abort(): void { this.start = undefined; }
}
