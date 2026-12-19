import { afterEach, expect, it, vi } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import type { InputFile } from '../../src/shared/types';

afterEach(() => Reflect.deleteProperty(window, 'desktop'));

it.each([false, true])('allows a new batch despite old uncertain output history (failedOnly=%s)', async (failedOnly) => {
  const startBatch = vi.fn(async () => {});
  Object.defineProperty(window, 'desktop', { configurable: true, value: { outputPublicationBlocked: async () => true, startBatch } });
  const uncertain: InputFile = { id: 'uncertain', path: 'C:\\scene.png', name: 'scene.png', directory: 'C:\\', extension: '.png', size: 1 };
  const retryable: InputFile = { ...uncertain, id: 'retryable', path: 'C:\\other.png', name: 'other.png', extension: '.png' };
  const model = new AppController();
  model.files = [uncertain, retryable];
  model.statuses = { uncertain: 'needs-review', retryable: 'error' };
  model.results = { uncertain: { name: uncertain.name, status: 'needs-review', reviewIssue: 'output-uncertain' }, retryable: { name: retryable.name, status: 'error' } };
  await model.start(failedOnly);
  expect(model.preflight?.excluded).toBe(0);
  expect(model.preflight?.blockers).toEqual([]);
  await model.continueBatch();
  expect(startBatch).toHaveBeenCalledWith(expect.objectContaining({ fileIds: ['uncertain', 'retryable'] }));
});

it('allows retry when every candidate has an old uncertain output', async () => {
  const startBatch = vi.fn();
  Object.defineProperty(window, 'desktop', { configurable: true, value: { outputPublicationBlocked: async () => false, startBatch } });
  const model = new AppController();
  model.files = [{ id: 'uncertain', path: 'C:\\image.png', name: 'image.png', directory: 'C:\\', extension: '.png', size: 1 }];
  model.statuses = { uncertain: 'needs-review' };
  model.results = { uncertain: { name: 'image.png', status: 'needs-review', reviewIssue: 'output-uncertain' } };
  await model.start();
  await model.continueBatch();
  expect(startBatch).toHaveBeenCalledWith(expect.objectContaining({ fileIds: ['uncertain'] }));
});
