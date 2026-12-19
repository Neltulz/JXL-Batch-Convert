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
  const log = [...root.querySelectorAll('.log-entry')].find((item) => item.textContent?.includes('Protected move requires review'))!;
  const button = [...log.querySelectorAll('button')].find((item) => item.textContent?.includes('Retry move'))!;
  expect(button).toBeDefined();
  flushSync(() => button.click());
  await vi.waitFor(() => expect(retryOriginal).toHaveBeenCalledWith('one'));
  expect(startBatch).not.toHaveBeenCalled();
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
