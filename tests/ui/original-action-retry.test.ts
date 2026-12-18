import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import OriginalReview from '../../src/renderer/src/components/OriginalReview.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import type { OriginalReview as Review } from '../../src/shared/types';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
});
const review = (action: Review['retryAction'] = 'move'): Review => ({
  id: 'source-id', fileId: 'source-id', sourcePath: 'C:\\in\\photo.png', outputPath: 'C:\\out\\photo.jxl',
  destinationPath: action === 'move' ? 'C:\\in\\Originals\\photo.png' : undefined,
  status: 'blocked', reasons: [], message: 'Original action failed.', retryAction: action
});
const api = (value: Record<string, unknown>) => Object.defineProperty(window, 'desktop', { configurable: true, value });

it.each(['move', 'delete', 'recycle'] as const)('shows the exact original %s retry, guards double clicks, and never starts conversion', async (action) => {
  const model = new AppController();
  let finish!: (value: Review) => void;
  const retryOriginal = vi.fn(() => new Promise<Review>((resolve) => { finish = resolve; }));
  const startBatch = vi.fn();
  api({ retryOriginal, startBatch });
  model.sessionOriginalReviews['source-id'] = { review: review(action), canMove: false };
  model.results['source-id'] = { name: 'photo.png', status: 'success', outputPath: review().outputPath };
  const root = render(OriginalReview, { model });
  const button = [...root.querySelectorAll('button')].find((entry) => entry.textContent?.includes(`Retry original ${action}`))!;
  expect(root.textContent).toContain('without reconverting');
  flushSync(() => button.click());
  expect(model.originalReviewBusy).toBe(true);
  await model.retryOriginal('source-id');
  expect(retryOriginal).toHaveBeenCalledTimes(1);
  finish({ ...review(action), status: action === 'move' ? 'moved' : action === 'delete' ? 'deleted' : 'recycled', retryAction: undefined });
  await vi.waitFor(() => {
    flushSync();
    expect(model.originalReviewBusy).toBe(false);
  });
  expect(root.textContent).not.toContain(`Retry original ${action}`);
  expect(startBatch).not.toHaveBeenCalled();
  expect(model.results['source-id'].status).toBe('success');
  expect(model.results['source-id'].original?.retryAction).toBeUndefined();
});

it('keeps retry intent and original result after an error and exposes the backend reason', async () => {
  const model = new AppController();
  model.sessionOriginalReviews['source-id'] = { review: review('delete'), canMove: false };
  model.results['source-id'] = { name: 'photo.png', status: 'success', outputPath: review().outputPath };
  api({ retryOriginal: vi.fn().mockRejectedValue('Published JXL changed; original retained.') });
  await model.retryOriginal('source-id');
  expect(model.error).toContain('Published JXL changed');
  expect(model.sessionOriginalReviews['source-id'].review.retryAction).toBe('delete');
  expect(model.originalReviewBusy).toBe(false);
  expect(model.results['source-id'].status).toBe('success');
});

it('loads retry capabilities from the backend while historical records stay review-only', async () => {
  const model = new AppController();
  const entry = review('recycle');
  api({ listRetryOriginals: vi.fn().mockResolvedValue([entry]) });
  model.originalReviews = [{ ...review(), id: 'old-history' }];
  await model.refreshOriginalRetries();
  const root = render(OriginalReview, { model });
  expect(model.sessionOriginalReviews['source-id'].review.retryAction).toBe('recycle');
  expect([...root.querySelectorAll('button')].filter((button) => button.textContent?.includes('Retry original'))).toHaveLength(1);
  expect(root.textContent).toContain('Restarted or uncertain actions require recovery review');
});

it('ignores stale retry listings after a new session or during conversion', async () => {
  const model = new AppController();
  let finish!: (value: Review[]) => void;
  api({ listRetryOriginals: vi.fn(() => new Promise<Review[]>((resolve) => { finish = resolve; })) });
  const refresh = model.refreshOriginalRetries();
  model.sessionOriginalReviews = {};
  finish([review()]);
  await refresh;
  expect(Object.keys(model.sessionOriginalReviews)).toHaveLength(0);
  model.running = true;
  const retry = vi.fn();
  api({ retryOriginal: retry });
  await model.retryOriginal('source-id');
  expect(retry).not.toHaveBeenCalled();
});

it.each(['move', 'delete', 'recycle'] as const)('does not resurrect a consumed %s retry from a delayed listing', async (action) => {
  const model = new AppController();
  const pending = review(action);
  const completed: Review = { ...pending, status: action === 'move' ? 'moved' : action === 'delete' ? 'deleted' : 'recycled', retryAction: undefined };
  let finish!: (value: Review[]) => void;
  api({
    listRetryOriginals: vi.fn(() => new Promise<Review[]>((resolve) => { finish = resolve; })),
    retryOriginal: vi.fn().mockResolvedValue(completed)
  });
  model.sessionOriginalReviews[pending.id] = { review: pending, canMove: false };
  model.results[pending.fileId] = { name: 'photo.png', status: 'success', original: pending };
  const refresh = model.refreshOriginalRetries();
  await model.retryOriginal(pending.id);
  finish([pending]);
  await refresh;
  expect(model.sessionOriginalReviews[pending.id].review.status).toBe(completed.status);
  expect(model.sessionOriginalReviews[pending.id].review.retryAction).toBeUndefined();
  expect(model.results[pending.fileId].original?.status).toBe(completed.status);
  expect(model.results[pending.fileId].original?.retryAction).toBeUndefined();
});

it('keeps the newest retry listing when responses arrive out of order', async () => {
  const model = new AppController();
  let finish!: (value: Review[]) => void;
  api({ listRetryOriginals: vi.fn()
    .mockImplementationOnce(() => new Promise<Review[]>((resolve) => { finish = resolve; }))
    .mockResolvedValueOnce([review('delete')]) });
  const older = model.refreshOriginalRetries();
  await model.refreshOriginalRetries();
  finish([review('move')]);
  await older;
  expect(model.sessionOriginalReviews['source-id'].review.retryAction).toBe('delete');
});
