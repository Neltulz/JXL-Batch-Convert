import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ConversionLog from '../../src/renderer/src/components/ConversionLog.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import type { OriginalReview } from '../../src/shared/types';
import { cleanup, render } from './helpers';

afterEach(async () => { await cleanup(); Reflect.deleteProperty(window, 'desktop'); });
const review = (id: string, action: OriginalReview['retryAction'] = 'move'): OriginalReview => ({
  id, fileId: id, sourcePath: `C:\\in\\${id}.png`, outputPath: `C:\\out\\${id}.jxl`,
  destinationPath: `C:\\in\\originals\\${id}.png`, status: 'blocked', reasons: [], message: 'Move failed',
  retryAction: action, retryStorage: 'session'
});
function failedMove(model: AppController, id: string): void {
  const r = review(id);
  model.handleConversion({ type: 'file', fileId: id, name: `${id}.png`, status: 'success', message: 'converted', outputPath: r.outputPath });
  model.handleConversion({ type: 'original-action-result', fileId: id, sourcePath: r.sourcePath,
    status: 'blocked', message: 'Protected move requires review', canMove: false });
}
it('shows a retry button on the matching log entry and retries without conversion', async () => {
  const model = new AppController();
  const pending = review('one');
  const retryOriginal = vi.fn().mockResolvedValue({ ...pending, status: 'moved', retryAction: undefined });
  const startBatch = vi.fn();
  Object.defineProperty(window, 'desktop', { configurable: true, value: { retryOriginal, startBatch, listRetryOriginals: vi.fn().mockResolvedValue([pending]) } });
  model.handleConversion({ type: 'started', total: 1 });
  failedMove(model, 'one');
  await model.refreshOriginalRetries();
  const root = render(ConversionLog, { model });
  const button = [...root.querySelectorAll('.log-entry button')].find((item) => item.textContent?.includes('Retry move'))! as HTMLButtonElement;
  expect(button).toBeDefined();
  flushSync(() => button.click());
  await vi.waitFor(() => expect(retryOriginal).toHaveBeenCalledWith('one'));
  expect(startBatch).not.toHaveBeenCalled();
});
it('removes a completed background move from retry controls without reviving stale inventory', async () => {
  const model = new AppController();
  const pending = { ...review('one'), id: 'publication', retryStorage: 'saved' as const };
  let release!: (value: OriginalReview[]) => void;
  const listRetryOriginals = vi.fn().mockResolvedValueOnce([pending])
    .mockImplementationOnce(() => new Promise<OriginalReview[]>((resolve) => { release = resolve; }));
  Object.defineProperty(window, 'desktop', { configurable: true, value: { listRetryOriginals } });
  model.handleConversion({ type: 'started', total: 1 });
  failedMove(model, 'one');
  await model.refreshOriginalRetries();
  expect(model.moveRetryReviews.map((entry) => entry.id)).toEqual(['publication']);
  const stale = model.refreshOriginalRetries();
  model.handleConversion({ type: 'original-action-result', fileId: 'one', sourcePath: pending.sourcePath,
    status: 'moved', message: 'Original moved.', destinationPath: pending.destinationPath, canMove: false });
  release([pending]);
  await stale;
  expect(model.moveRetryReviews).toEqual([]);
  expect(model.checkingOriginalRetries).toBe(false);
  expect(model.results.one.original?.status).toBe('moved');
});
it('refreshes unrelated retries after a background completion invalidates an inventory request', async () => {
  const model = new AppController();
  const a = { ...review('one'), id: 'a', publicationId: 'a', retryStorage: 'saved' as const };
  const b = { ...review('two'), id: 'b', publicationId: 'b', retryStorage: 'saved' as const };
  let release!: (value: OriginalReview[]) => void;
  const listRetryOriginals = vi.fn()
    .mockImplementationOnce(() => new Promise<OriginalReview[]>((resolve) => { release = resolve; }))
    .mockResolvedValue([b]);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { listRetryOriginals } });
  model.results = { one: { name: 'one.png', status: 'success', outputPath: a.outputPath, publicationId: 'a' } };
  const stale = model.refreshOriginalRetries();
  model.handleConversion({ type: 'original-action-result', fileId: 'one', sourcePath: a.sourcePath,
    outputPath: a.outputPath, publicationId: 'a', status: 'moved', message: 'Moved.', canMove: false });
  release([a, b]);
  await stale;
  await vi.waitFor(() => expect(model.moveRetryReviews.map((entry) => entry.id)).toEqual(['b']));
  expect(listRetryOriginals).toHaveBeenCalledTimes(2);
});
it.each(['moved', 'uncertain'] as const)('binds a delayed %s result to its publication, not a later conversion', (status) => {
  const model = new AppController();
  const old = { ...review('one'), id: 'old', publicationId: 'old', retryStorage: 'saved' as const };
  const next = { ...review('one'), id: 'new', publicationId: 'new', retryStorage: 'saved' as const };
  model.results = { one: { name: 'one.png', status: 'success', outputPath: next.outputPath,
    publicationId: 'new', original: next } };
  model.sessionOriginalReviews = { old: { review: old, canMove: false }, new: { review: next, canMove: false } };
  model.handleConversion({ type: 'original-action-result', fileId: 'one', sourcePath: old.sourcePath,
    outputPath: old.outputPath, publicationId: 'old', status, message: 'Earlier action ended.', canMove: false });
  expect(model.moveRetryReviews.map((entry) => entry.id)).toEqual(['new']);
  expect(model.results.one.publicationId).toBe('new');
  expect(model.results.one.original?.id).toBe('new');
});
it('logs a single move failure against the saved publication and keeps the retry available', async () => {
  const model = new AppController();
  const pending = { ...review('one'), id: 'publication', retryStorage: 'saved' as const };
  const retryOriginal = vi.fn().mockRejectedValue('The destination is occupied.');
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    retryOriginal, listRetryOriginals: vi.fn().mockResolvedValue([pending])
  } });
  await model.refreshOriginalRetries();
  await model.retryOriginal(pending.id);
  expect(retryOriginal).toHaveBeenCalledWith('publication');
  expect(model.logs.at(-1)).toMatchObject({
    level: 'warning', moveRetryId: 'publication',
    message: `${pending.sourcePath}: Move retry: The destination is occupied.`
  });
  expect(model.moveRetryReviews.map((item) => item.id)).toEqual(['publication']);
});

it.each(['before', 'after'])('keeps the moved file when its notification arrives %s the retry response', async (order) => {
  const model = new AppController();
  const pending = { ...review('one'), id: 'publication' };
  model.files = [{ id: 'one', path: pending.sourcePath, directory: 'C:\\in', name: 'one.png',
    extension: '.png', size: 1, relativeDirectory: 'in' }];
  model.selectedId = 'one';
  const notify = () => model.handleConversion({ type: 'original-moved', fileId: pending.fileId,
    oldPath: pending.sourcePath, newPath: pending.destinationPath! });
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    retryOriginal: async () => {
      if (order === 'before') notify();
      return { ...pending, status: 'moved', retryAction: undefined, retryStorage: undefined };
    }
  } });
  await model.retryOriginal(pending.id);
  if (order === 'after') notify();
  expect(model.files).toHaveLength(1);
  expect(model.files[0]).toMatchObject({ path: pending.destinationPath, relativeDirectory: '' });
  expect(model.selectedId).toBe('one');
});

it('retries all eligible saved moves once, excludes other actions, and reports individual failures', async () => {
  const model = new AppController();
  const a = review('one'), b = review('two'), deletion = review('three', 'delete');
  const retryOriginalMoves = vi.fn().mockResolvedValue([
    { id: a.id, review: { ...a, status: 'moved', retryAction: undefined }, error: null },
    { id: b.id, review: null, error: 'File is locked' }
  ]);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { retryOriginalMoves, listRetryOriginals: vi.fn().mockResolvedValue([b, deletion]) } });
  for (const item of [a, b, deletion]) model.sessionOriginalReviews[item.id] = { review: item, canMove: false };
  const root = render(ConversionLog, { model });
  const button = [...root.querySelectorAll('button')].find((item) => item.textContent?.includes('Retry move all'))!;
  expect(button.textContent).toContain('(2)');
  flushSync(() => button.click());
  await vi.waitFor(() => expect(retryOriginalMoves).toHaveBeenCalledWith(['one', 'two']));
  await vi.waitFor(() => expect(model.logs.some((log) => log.message.includes('File is locked') && log.moveRetryId === 'two')).toBe(true));
});
it('does not attach a move action to ambiguous or stale log entries', async () => {
  const model = new AppController();
  const first = review('one');
  Object.defineProperty(window, 'desktop', { configurable: true, value: { listRetryOriginals: vi.fn().mockResolvedValue([first, { ...first, id: 'other' }]) } });
  model.handleConversion({ type: 'started', total: 1 });
  failedMove(model, 'one');
  await model.refreshOriginalRetries();
  expect(model.logs.find((log) => log.moveCandidate)?.moveRetryId).toBeUndefined();
});
