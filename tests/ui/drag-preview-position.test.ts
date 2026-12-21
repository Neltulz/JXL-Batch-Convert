import { expect, it } from 'vitest';
import { dragPreviewOffset } from '../../src/renderer/src/components/files/drag-preview-position';

it('places the preview next to the pointer regardless of where the row was grabbed', () => {
  const rect = { left: 100, top: 200 };
  const pointer = { x: 420, y: 245 };
  const transform = { x: 8, y: 5 };
  const offset = dragPreviewOffset(rect, pointer, transform);
  expect(rect.left + transform.x + offset.x).toBe(pointer.x + 12);
  expect(rect.top + transform.y + offset.y).toBe(pointer.y + 12);
});

it('leaves keyboard drags anchored to the source row', () => {
  expect(dragPreviewOffset({ left: 100, top: 200 }, null, { x: 0, y: 0 })).toEqual({ x: 0, y: 0 });
});
