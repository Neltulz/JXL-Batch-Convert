import { afterEach, expect, it, vi } from 'vitest';
import { draggedSize, keyboardSize } from '../src/renderer/src/lib/resize/size';
import { resizable } from '../src/renderer/src/lib/resize/resizable';
const bounds = { min: 260, max: 800 };
afterEach(() => vi.unstubAllGlobals());
it('resizes left-edge panels in pixels with bounds and keyboard controls', () => {
  expect(draggedSize(400, -100, -1, bounds)).toBe(500);
  expect(draggedSize(400, 900, -1, bounds)).toBe(260);
  expect(keyboardSize(400, 'ArrowLeft', 'x', -1, bounds)).toBe(408);
  expect(keyboardSize(400, 'ArrowRight', 'x', -1, bounds, true)).toBe(368);
  expect(keyboardSize(400, 'End', 'x', -1, bounds)).toBe(800);
  expect(keyboardSize(400, 'ArrowDown', 'y', 1, bounds)).toBe(408);
});
it('captures only its handle pointer, commits once, and removes listeners on destroy', () => {
  // In-memory event target; this test never sends OS input or touches a real window.
  const listeners = new Map<string, (event: never) => void>();
  let captured = false;
  let value = 400;
  const commit = vi.fn();
  const style = { cursor: 'auto', userSelect: 'text' };
  vi.stubGlobal('document', { documentElement: { style } });
  const handle = {
    addEventListener: (name: string, listener: (event: never) => void) =>
      listeners.set(name, listener),
    removeEventListener: (name: string) => listeners.delete(name),
    focus() {},
    classList: { add() {}, remove() {} },
    setPointerCapture() {
      captured = true;
    },
    hasPointerCapture() {
      return captured;
    },
    releasePointerCapture() {
      captured = false;
    }
  };
  const action = resizable(handle as unknown as HTMLElement, {
    axis: 'x',
    direction: -1,
    value: () => value,
    bounds: () => bounds,
    onresize: (next) => {
      value = next;
    },
    oncommit: commit
  });
  const dispatch = (name: string, event: object): void => listeners.get(name)!(event as never);
  dispatch('pointerdown', { button: 0, pointerId: 1, clientX: 700, preventDefault() {} });
  dispatch('pointermove', { pointerId: 2, clientX: 600 });
  expect(value).toBe(400);
  dispatch('pointermove', { pointerId: 1, clientX: 600 });
  expect(value).toBe(500);
  dispatch('pointerup', { pointerId: 1 });
  expect(commit).toHaveBeenCalledExactlyOnceWith(500);
  expect(captured).toBe(false);
  expect(style).toEqual({ cursor: 'auto', userSelect: 'text' });
  action.destroy();
  expect(listeners.size).toBe(0);
});
