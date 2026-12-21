import { afterEach, expect, it, vi } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';

const file = (id: string) => ({ id, name: `${id}.png`, path: `C:\\${id}.png`, directory: 'C:\\', extension: '.png', size: 1 });
afterEach(() => { Reflect.deleteProperty(window, 'desktop'); vi.restoreAllMocks(); });

it('waits for pending background moves to stop before clearing the queue', async () => {
  let release!: () => void;
  const cancelBackgroundMoves = vi.fn(() => new Promise<void>((resolve) => { release = resolve; }));
  Object.defineProperty(window, 'desktop', { configurable: true, value: { cancelBackgroundMoves } });
  const model = new AppController();
  model.files = [file('one'), file('two')];
  const clearing = model.clearFiles();
  expect(cancelBackgroundMoves).toHaveBeenCalledWith(null);
  expect(model.files).toHaveLength(2);
  expect(model.originalReviewBusy).toBe(true);
  release();
  await clearing;
  expect(model.files).toEqual([]);
  expect(model.originalReviewBusy).toBe(false);
});

it('stops only the removed file and keeps the queue unchanged on cancellation failure', async () => {
  const cancelBackgroundMoves = vi.fn().mockRejectedValueOnce(new Error('worker unavailable')).mockResolvedValueOnce(undefined);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { cancelBackgroundMoves } });
  const model = new AppController();
  model.files = [file('one'), file('two')];
  await model.removeFile('one');
  expect(cancelBackgroundMoves).toHaveBeenCalledWith(['one']);
  expect(model.files).toHaveLength(2);
  expect(model.error).toContain('worker unavailable');
  await model.removeFile('one');
  expect(model.files.map((entry) => entry.id)).toEqual(['two']);
});
