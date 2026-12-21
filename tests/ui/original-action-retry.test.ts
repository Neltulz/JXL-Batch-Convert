import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import OriginalReview from '../../src/renderer/src/components/OriginalReview.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import type { OriginalReview as Review } from '../../src/shared/types';
import { cleanup, keyboard, render } from './helpers';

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

it('provides expandable, readable full paths and reasons outside the tooltip', () => {
  const model = new AppController();
  const longPath = 'C:\\' + 'long-folder-'.repeat(35) + '\\photo.png';
  model.sessionOriginalReviews['source-id'] = { review: { ...review(), sourcePath: longPath, reasons: ['Detailed reason'] }, canMove: false };
  const root = render(OriginalReview, { model });
  const details = root.querySelector<HTMLDetailsElement>('details')!;
  expect(details.querySelector('summary')?.textContent).toBe('Details');
  expect(details.textContent).toContain(longPath);
  expect(details.textContent).toContain('Detailed reason');
});

it.each(['move', 'delete', 'recycle'] as const)('shows the exact original %s retry, guards double clicks, and never starts conversion', async (action) => {
  const model = new AppController();
  let finish!: (value: Review) => void;
  const retryOriginal = vi.fn(() => new Promise<Review>((resolve) => { finish = resolve; }));
  const startBatch = vi.fn();
  api({ retryOriginal, startBatch });
  model.sessionOriginalReviews['source-id'] = { review: review(action), canMove: false };
  model.results['source-id'] = { name: 'photo.png', status: 'success', outputPath: review().outputPath };
  const root = render(OriginalReview, { model });
  const button = [...root.querySelectorAll('button')].find((entry) => entry.textContent?.includes(`Retry ${action}`))!;
  flushSync(() => button.click());
  expect(model.originalReviewBusy).toBe(true);
  await model.retryOriginal('source-id');
  expect(retryOriginal).toHaveBeenCalledTimes(1);
  finish({ ...review(action), status: action === 'move' ? 'moved' : action === 'delete' ? 'deleted' : 'recycled', retryAction: undefined });
  await vi.waitFor(() => {
    flushSync();
    expect(model.originalReviewBusy).toBe(false);
  });
  expect(root.textContent).not.toContain(`Retry ${action}`);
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
  expect([...root.querySelectorAll('button')].filter((button) => button.textContent?.includes('Retry recycle'))).toHaveLength(1);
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

it('loads saved retries on startup in Recovery without changing files or starting conversion', async () => {
  const model = new AppController();
  const saved: Review = { ...review(), id: 'commit-id', retryStorage: 'restored', keepIfNotSmaller: true };
  const retryOriginal = vi.fn();
  const startBatch = vi.fn();
  const listRetryOriginals = vi.fn().mockResolvedValue([saved]);
  api({
    bootstrap: vi.fn().mockResolvedValue({ settings: model.settings, info: model.info, originalReviews: [{ ...saved, id: 'old-review' }] }),
    listRetryOriginals, retryOriginal, startBatch
  });
  await model.initialize();
  await vi.waitFor(() => expect(model.sessionOriginalReviews[saved.id]).toBeDefined());
  const { default: RecoveryPanel } = await import('../../src/renderer/src/components/files/RecoveryPanel.svelte');
  const root = render(RecoveryPanel, { model });
  const toolbar = root.querySelector('.recovery-toolbar')!;
  expect(toolbar.textContent).toContain('Refresh original actions');
  expect(toolbar.textContent).toContain('Original file review');
  expect(toolbar.textContent).toContain('Dismiss all');
  expect(toolbar.querySelector('article')).toBeNull();
  expect(toolbar.closest('.recovery-scroll')).toBeNull();
  expect(root.querySelector('.recovery-scroll .original-review article')).not.toBeNull();
  const history = root.querySelector<HTMLElement>('[aria-label="Recovery history"]')!;
  const divider = root.querySelector<HTMLElement>('[aria-label="Resize recovery history"]')!;
  expect(history.closest('.recovery-scroll')).toBeNull();
  expect(divider.getAttribute('aria-orientation')).toBe('horizontal');
  const initialHeight = parseInt(history.style.height, 10);
  keyboard(divider, 'ArrowUp');
  expect(parseInt(history.style.height, 10)).toBe(initialHeight + 8);
  expect(root.textContent).toContain('Saved from an earlier batch or session');
  expect(root.textContent).not.toContain('Keep the original unless the JXL is smaller');
  expect(root.textContent).toContain(saved.destinationPath);
  expect(root.querySelectorAll('.original-review article')).toHaveLength(1);
  expect(listRetryOriginals).toHaveBeenCalledTimes(1);
  expect(retryOriginal).not.toHaveBeenCalled();
  expect(startBatch).not.toHaveBeenCalled();
});

it('merges a saved action with the current failure, then removes retry after an uncertain attempt', async () => {
  const model = new AppController();
  const failure: Review = { ...review(), retryAction: undefined, message: 'Destination occupied.' };
  const saved: Review = { ...review(), id: 'commit-id', retryStorage: 'saved' };
  const interrupted: Review = { ...saved, retryStorage: 'interrupted', retryAction: undefined, message: 'Check both paths.' };
  const dismissOriginalReviews = vi.fn().mockResolvedValue(undefined);
  const retryOriginal = vi.fn().mockRejectedValue('May have completed');
  api({ listRetryOriginals: vi.fn().mockResolvedValueOnce([saved]).mockResolvedValue([interrupted]), retryOriginal, dismissOriginalReviews });
  model.sessionOriginalReviews[failure.id] = { review: failure, canMove: false };
  await model.refreshOriginalRetries();
  const root = render(OriginalReview, { model, recovery: true });
  expect(root.querySelectorAll('article')).toHaveLength(1);
  expect(root.textContent).toContain('Current batch · Saved for later');
  expect(root.textContent).toContain('Destination occupied.');
  await model.retryOriginal(saved.id);
  flushSync();
  expect(retryOriginal).toHaveBeenCalledWith('commit-id');
  expect(root.textContent).toContain('Interrupted · Review only');
  expect(root.textContent).not.toContain('Retry original move');
  expect(root.textContent).toContain('Check both paths.');
  await model.dismissOriginalReviews([saved.id]);
  expect(dismissOriginalReviews).toHaveBeenCalledWith([saved.id]);
  expect(model.sessionOriginalReviews[saved.id]).toBeUndefined();
});

it.each(['restored', 'saved'] as const)('does not replace a later publication with a %s retry reusing the catalog ID and output path', async (retryStorage) => {
  const model = new AppController();
  const saved: Review = { ...review('delete'), id: 'old-commit-id', retryStorage };
  api({
    listRetryOriginals: vi.fn().mockResolvedValueOnce([saved]).mockResolvedValue([]),
    retryOriginal: vi.fn().mockResolvedValue({ ...saved, status: 'deleted', retryStorage: undefined, retryAction: undefined })
  });
  const later = { name: 'photo.png', status: 'success' as const, publicationId: 'later-commit', outputPath: saved.outputPath,
    original: { ...saved, retryAction: undefined, message: 'Later publication review.' } };
  model.results[saved.fileId] = later;
  model.previousResults = [
    { name: 'photo.png', status: 'success', publicationId: saved.id, outputPath: saved.outputPath },
    { name: 'photo.png', status: 'success', publicationId: 'another-commit', outputPath: saved.outputPath }
  ];
  model.archivedQueues = [{ id: 'archive', path: 'archive.json', files: [], results: [...model.previousResults] }];
  await model.refreshOriginalRetries();
  expect(model.results[saved.fileId]).toEqual(later);
  expect(model.sessionOriginalReviews[saved.id].review.retryAction).toBe('delete');
  await model.retryOriginal(saved.id);
  expect(model.results[saved.fileId]).toEqual(later);
  expect(model.sessionOriginalReviews[saved.id].review.status).toBe('deleted');
  expect(model.previousResults[0].original?.status).toBe('deleted');
  expect(model.previousResults[1].original).toBeUndefined();
  expect(model.archivedQueues[0].results?.[0].original?.status).toBe('deleted');
  expect(model.archivedQueues[0].results?.[1].original).toBeUndefined();
});

it('updates a current result only for the completed publication', async () => {
  const model = new AppController();
  const saved: Review = { ...review(), id: 'commit-id', retryStorage: 'restored' };
  api({ listRetryOriginals: vi.fn().mockResolvedValue([]), retryOriginal: vi.fn().mockResolvedValue({ ...saved, status: 'moved', retryAction: undefined }) });
  model.sessionOriginalReviews[saved.id] = { review: saved, canMove: false };
  model.results[saved.fileId] = { name: 'photo.png', status: 'success', publicationId: saved.id, outputPath: saved.outputPath };
  await model.retryOriginal(saved.id);
  expect(model.results[saved.fileId].original?.status).toBe('moved');
});

it.each([true, false])('uses backend publication identity for a session retry (matching publication: %s)', async (samePublication) => {
  const model = new AppController();
  const pending: Review = { ...review(), publicationId: 'original-commit', retryStorage: 'session' };
  const completed: Review = { ...pending, status: 'moved', retryAction: undefined };
  api({ listRetryOriginals: vi.fn().mockResolvedValueOnce([pending]).mockResolvedValue([]), retryOriginal: vi.fn().mockResolvedValue(completed) });
  const current = { name: 'photo.png', status: 'success' as const, publicationId: samePublication ? pending.publicationId : 'later-commit',
    outputPath: pending.outputPath, original: { ...pending, message: 'Current review.' } };
  model.results[pending.fileId] = current;
  await model.refreshOriginalRetries();
  if (!samePublication) expect(model.results[pending.fileId]).toEqual(current);
  await model.retryOriginal(pending.id);
  if (samePublication) expect(model.results[pending.fileId].original?.status).toBe('moved');
  else expect(model.results[pending.fileId]).toEqual(current);
});
