import { afterEach, expect, it, vi } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { defaultSettings } from '../../src/shared/settings';

afterEach(() => Reflect.deleteProperty(window, 'desktop'));

it('reviews explicitly and recovers only after safety is available, without starting conversion or changing settings', async () => {
  const reviewArchivedQueue = vi.fn(async () => ({ token: 'token', entries: [] }));
  const recoverArchivedQueue = vi.fn(async () => ({ intake: { files: [{ id: 'recovered', path: 'C:\\image.png', name: 'image.png', directory: 'C:\\', extension: '.png', size: 1 }], errors: [], cancelled: false }, needsReview: [] }));
  const startBatch = vi.fn();
  Object.defineProperty(window, 'desktop', { configurable: true, value: { reviewArchivedQueue, recoverArchivedQueue, startBatch } });
  const model = new AppController();
  model.settings = { ...defaultSettings(), effort: 9 };
  await model.reviewArchivedQueue('archive-id');
  await model.recoverArchivedQueue();
  expect(recoverArchivedQueue).not.toHaveBeenCalled();
  model.info = { ...model.info, recoveryAvailable: true };
  await model.recoverArchivedQueue(true);
  expect(recoverArchivedQueue).toHaveBeenCalledWith('token', true, []);
  expect(model.files.map((file) => file.id)).toEqual(['recovered']);
  expect(model.settings.effort).toBe(9);
  expect(startBatch).not.toHaveBeenCalled();
  await model.recoverArchivedQueue();
  expect(recoverArchivedQueue).toHaveBeenCalledOnce();
});
