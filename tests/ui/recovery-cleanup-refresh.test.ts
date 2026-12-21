import { afterEach, expect, it, vi } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import type { OriginalReview } from '../../src/shared/types';

afterEach(() => { Reflect.deleteProperty(window, 'desktop'); });
const review: OriginalReview = {
  id: 'old', fileId: 'old', sourcePath: 'old.png', outputPath: 'old.jxl',
  status: 'blocked', reasons: [], message: 'Review required', retryStorage: 'restored'
};

it('rejects an old retry response after successful cleanup', async () => {
  const model = new AppController();
  let finish!: (entries: OriginalReview[]) => void;
  const listRetryOriginals = vi.fn()
    .mockImplementationOnce(() => new Promise<OriginalReview[]>((resolve) => { finish = resolve; }))
    .mockResolvedValue([]);
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    listRetryOriginals,
    bootstrap: async () => ({ info: model.info, originalReviews: [], archivedQueues: [], previousResults: [], recoveryEntries: [], recycleReviews: [] })
  }});
  model.sessionOriginalReviews.old = { review, canMove: false };
  model.previousResults = [{ name: 'old', status: 'error' }];
  model.logs = [{ id: 1, level: 'warning', message: 'old', moveRetryId: 'old' }];
  const stale = model.refreshOriginalRetries();
  await model.refreshAfterRecoveryCleanup(true);
  finish([review]);
  await stale;
  expect(model.sessionOriginalReviews).toEqual({});
  expect(model.previousResults).toEqual([]);
  expect(model.logs[0].moveRetryId).toBeUndefined();
});

it('reconciles remaining records after a partial cleanup', async () => {
  const model = new AppController();
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    listRetryOriginals: vi.fn().mockResolvedValue([review]),
    bootstrap: async () => ({ info: model.info, originalReviews: [review], recoveryEntries: [{ id: 'remaining' }] })
  }});
  await model.refreshAfterRecoveryCleanup(false);
  expect(model.originalReviews).toEqual([review]);
  expect(model.sessionOriginalReviews.old.review).toEqual(review);
  expect(model.recoveryEntries).toEqual([{ id: 'remaining' }]);
});

it('keeps session reviews that arrive while the post-cleanup refresh is loading', async () => {
  const model = new AppController();
  let finish!: (value: unknown) => void;
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    listRetryOriginals: vi.fn().mockResolvedValue([]),
    bootstrap: () => new Promise((resolve) => { finish = resolve; })
  }});
  const expected = JSON.stringify(model.sessionOriginalReviews);
  const refresh = model.refreshAfterRecoveryCleanup(true, () => JSON.stringify(model.sessionOriginalReviews) === expected);
  model.sessionOriginalReviews.new = { review: { ...review, id: 'new', retryStorage: undefined }, canMove: false };
  finish({ info: model.info });
  expect(await refresh).toBe(false);
  expect(model.sessionOriginalReviews.new).toBeDefined();
});
