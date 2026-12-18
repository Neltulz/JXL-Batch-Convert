import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import FileQueue from '../../src/renderer/src/components/FileQueue.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';
import { countAuthorizedListeners, countListeners, emit, emitAuthorizedDrop } from './native-drop';

afterEach(async () => { await cleanup(); Reflect.deleteProperty(window, 'desktop'); });

function queueFor(model: AppController) {
  const root = render(FileQueue, { model });
  const queue = root.querySelector<HTMLElement>('section[aria-label="Input file queue"]')!;
  queue.getBoundingClientRect = () => ({ left: 10, top: 20, right: 210, bottom: 220 }) as DOMRect;
  return { root, queue };
}

it('highlights the queue only while a native drag is within its bounds and clears on leave', () => {
  const model = new AppController(); model.ready = true;
  const { queue } = queueFor(model);
  expect(queue.querySelector('.drop-zone')?.textContent).toContain('Drop your images here');
  flushSync(() => emit({ type: 'enter', position: { x: 30, y: 30 } }));
  expect(queue.classList.contains('dragging')).toBe(true);
  flushSync(() => emit({ type: 'over', position: { x: 300, y: 30 } }));
  expect(queue.classList.contains('dragging')).toBe(false);
  flushSync(() => emit({ type: 'over', position: { x: 30, y: 30 } }));
  expect(queue.classList.contains('dragging')).toBe(true);
  flushSync(() => emit({ type: 'leave', position: { x: 30, y: 30 } }));
  expect(queue.classList.contains('dragging')).toBe(false);
});

it('accepts only backend-authorized drops inside the queue and cleans up its subscriptions', async () => {
  const model = new AppController(); model.ready = true;
  model.files = [{ id: 'one', name: 'one.png', path: 'E:\\one.png', directory: 'E:\\', extension: '.png', size: 1 }];
  const dropPaths = vi.spyOn(model, 'dropPaths').mockResolvedValue();
  const { root } = queueFor(model);
  const zone = root.querySelector<HTMLElement>('.drop-zone.compact')!;
  expect(zone.textContent).toContain('Drop more images here');
  expect(root.querySelector('.file-cards')!.compareDocumentPosition(zone) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  flushSync(() => emit({ type: 'drop', position: { x: 30, y: 30 }, paths: ['E:\\two.png'] }));
  flushSync(() => emitAuthorizedDrop({ position: { x: 300, y: 30 }, paths: ['E:\\two.png'] }));
  expect(dropPaths).not.toHaveBeenCalled();
  flushSync(() => emitAuthorizedDrop({ position: { x: 30, y: 30 }, paths: ['E:\\two.png'] }));
  expect(dropPaths).toHaveBeenCalledWith(['E:\\two.png']);
  await Promise.resolve();
  await cleanup();
  expect(countListeners()).toBe(0);
  expect(countAuthorizedListeners()).toBe(0);
});

it('converts physical drop coordinates for high-DPI displays and rejects drops during a batch', () => {
  const model = new AppController(); model.ready = true;
  const dropPaths = vi.spyOn(model, 'dropPaths').mockResolvedValue();
  const { queue } = queueFor(model);
  vi.stubGlobal('devicePixelRatio', 2);
  try {
    flushSync(() => emit({ type: 'enter', position: { x: 60, y: 60 } }));
    expect(queue.classList.contains('dragging')).toBe(true);
    flushSync(() => emitAuthorizedDrop({ position: { x: 60, y: 60 }, paths: ['E:\\two.png'] }));
    expect(dropPaths).toHaveBeenCalledTimes(1);
    model.running = true;
    flushSync(() => emitAuthorizedDrop({ position: { x: 60, y: 60 }, paths: ['E:\\three.png'] }));
    expect(dropPaths).toHaveBeenCalledTimes(1);
  } finally { vi.unstubAllGlobals(); }
});

it('deduplicates native paths while retaining same-name files in other folders', async () => {
  const model = new AppController();
  const first = { id: 'first', name: 'photo.png', path: 'E:\\one\\photo.png', directory: 'E:\\one', extension: '.png', size: 1 };
  const second = { ...first, id: 'second', path: 'E:\\two\\photo.png', directory: 'E:\\two' };
  model.files = [first];
  Object.defineProperty(window, 'desktop', { configurable: true, value: { addDroppedPaths: vi.fn().mockResolvedValue({ files: [first, second], errors: [], cancelled: false }) } });
  await model.dropPaths([first.path, second.path]);
  expect(model.files.map((file) => file.path)).toEqual([first.path, second.path]);
});
