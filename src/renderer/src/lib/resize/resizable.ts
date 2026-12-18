import { draggedSize, keyboardSize, type SizeBounds } from './size';

export interface ResizeOptions {
  axis: 'x' | 'y';
  direction: 1 | -1;
  value: () => number;
  bounds: () => SizeBounds;
  onresize: (size: number) => void;
  oncommit: (size: number) => void;
  oncancel?: () => void;
}
export function resizable(
  node: HTMLElement,
  initial: ResizeOptions
): { update(options: ResizeOptions): void; destroy(): void } {
  let options = initial;
  let drag: { pointer: number; coordinate: number; size: number; current: number } | undefined;
  let frame = 0;
  let previousCursor = '';
  let previousSelection = '';
  function finish(commit: boolean): void {
    if (!drag) return;
    const previous = drag;
    drag = undefined;
    if (frame) cancelAnimationFrame(frame);
    frame = 0;
    document.documentElement.style.cursor = previousCursor;
    document.documentElement.style.userSelect = previousSelection;
    node.classList.remove('resizing');
    if (node.hasPointerCapture(previous.pointer)) node.releasePointerCapture(previous.pointer);
    if (commit) {
      options.onresize(previous.current);
      options.oncommit(previous.current);
    }
    else {
      options.onresize(previous.size);
      options.oncancel?.();
    }
  }
  function down(event: PointerEvent): void {
    if (event.button !== 0 || drag) return;
    event.preventDefault();
    node.focus();
    drag = {
      pointer: event.pointerId,
      coordinate: options.axis === 'x' ? event.clientX : event.clientY,
      size: options.value(),
      current: options.value()
    };
    previousCursor = document.documentElement.style.cursor;
    previousSelection = document.documentElement.style.userSelect;
    document.documentElement.style.cursor = options.axis === 'x' ? 'col-resize' : 'row-resize';
    document.documentElement.style.userSelect = 'none';
    node.classList.add('resizing');
    node.setPointerCapture(event.pointerId);
  }
  function move(event: PointerEvent): void {
    if (!drag || drag.pointer !== event.pointerId) return;
    drag.current = draggedSize(
      drag.size,
      (options.axis === 'x' ? event.clientX : event.clientY) - drag.coordinate,
      options.direction,
      options.bounds()
    );
    if (!frame) frame = requestAnimationFrame(() => {
      frame = 0;
      if (drag) options.onresize(drag.current);
    });
  }
  const up = (event: PointerEvent): void => {
    if (drag?.pointer === event.pointerId) finish(true);
  };
  const cancel = (): void => finish(false);
  function keydown(event: KeyboardEvent): void {
    if (event.key === 'Escape' && drag) {
      event.preventDefault();
      finish(false);
      return;
    }
    if (drag) return;
    const next = keyboardSize(
      options.value(),
      event.key,
      options.axis,
      options.direction,
      options.bounds(),
      event.shiftKey
    );
    if (next !== null) {
      event.preventDefault();
      options.onresize(next);
      options.oncommit(next);
    }
  }
  node.addEventListener('pointerdown', down);
  node.addEventListener('pointermove', move);
  node.addEventListener('pointerup', up);
  node.addEventListener('pointercancel', cancel);
  node.addEventListener('lostpointercapture', cancel);
  node.addEventListener('keydown', keydown);
  return {
    update(value) {
      options = value;
    },
    destroy() {
      if (frame) cancelAnimationFrame(frame);
      frame = 0;
      if (drag) {
        const pointer = drag.pointer;
        drag = undefined;
        document.documentElement.style.cursor = previousCursor;
        document.documentElement.style.userSelect = previousSelection;
        if (node.hasPointerCapture(pointer)) node.releasePointerCapture(pointer);
      }
      node.removeEventListener('pointerdown', down);
      node.removeEventListener('pointermove', move);
      node.removeEventListener('pointerup', up);
      node.removeEventListener('pointercancel', cancel);
      node.removeEventListener('lostpointercapture', cancel);
      node.removeEventListener('keydown', keydown);
    }
  };
}
