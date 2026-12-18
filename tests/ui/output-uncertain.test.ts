import { afterEach, expect, it, vi } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import type { InputFile } from '../../src/shared/types';

afterEach(() => Reflect.deleteProperty(window, 'desktop'));

it.each([false, true])('blocks the entire mixed batch for uncertain publication (failedOnly=%s)', async (failedOnly) => {
  const startBatch = vi.fn(async () => {});
  Object.defineProperty(window, 'desktop', { configurable: true, value: { outputPublicationBlocked: async () => true, startBatch } });
  const uncertain: InputFile = { id: 'uncertain', path: 'C:\\scene.exr', name: 'scene.exr', directory: 'C:\\', extension: '.exr', size: 1 };
  const retryable: InputFile = { ...uncertain, id: 'retryable', path: 'C:\\other.png', name: 'other.png', extension: '.png' };
  const model = new AppController();
  model.files = [uncertain, retryable];
  model.statuses = { uncertain: 'needs-review', retryable: 'error' };
  model.results = { uncertain: { name: uncertain.name, status: 'needs-review', reviewIssue: 'output-uncertain' }, retryable: { name: retryable.name, status: 'error' } };
  model.openSourceReview('uncertain');
  expect(model.sourceReviewId).toBe('');
  await model.start(failedOnly);
  expect(model.preflight).toMatchObject({ excluded: 1, review: 2, ready: 0 });
  expect(model.preflight?.issues[0].reason).toContain('This file will be skipped. Check its output in Recovery');
  await model.continueBatch();
  expect(model.preflight?.blockers.join(' ')).toContain('before starting or retrying any batch');
  expect(startBatch).not.toHaveBeenCalled();
  model.cancelPreflight();
  window.desktop.outputPublicationBlocked = async () => false;
  await model.start(failedOnly);
  await model.continueBatch();
  expect(startBatch).toHaveBeenCalledWith(expect.objectContaining({ fileIds: ['retryable'] }));
});

it('does not start when every candidate has an uncertain output', async () => {
  const startBatch = vi.fn();
  Object.defineProperty(window, 'desktop', { configurable: true, value: { outputPublicationBlocked: async () => false, startBatch } });
  const model = new AppController();
  model.files = [{ id: 'uncertain', path: 'C:\\image.iff', name: 'image.iff', directory: 'C:\\', extension: '.iff', size: 1 }];
  model.statuses = { uncertain: 'needs-review' };
  model.results = { uncertain: { name: 'image.iff', status: 'needs-review', reviewIssue: 'output-uncertain' } };
  model.openSourceReview('uncertain');
  expect(model.sourceReviewId).toBe('');
  await model.start();
  await model.continueBatch();
  expect(startBatch).not.toHaveBeenCalled();
  expect(model.preflight?.blockers.join(' ')).toContain('outputs in Recovery before retrying');
});
