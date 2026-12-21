import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import RecoveryCleanup from '../../src/renderer/src/components/files/RecoveryCleanup.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, clickDialogButton, render } from './helpers';

afterEach(async () => { await cleanup(); vi.restoreAllMocks(); Reflect.deleteProperty(window, 'desktop'); });

function setup() {
  const model = new AppController();
  model.ready = true;
  const plan = { token: 'plan-token', retained: [], items: [{ path: 'C:\\app\\batch-queue.json', category: 'Queue checkpoint', bytes: 123, directory: false, warning: 'Unverified record',
    entries: Array.from({ length: 55 }, (_, index) => ({ path: `C:\\photos\\${index}.png`, state: 'pending' })) }] };
  const previewRecoveryCleanup = vi.fn().mockResolvedValue(plan);
  const commitRecoveryCleanup = vi.fn().mockResolvedValue({ deleted: 1, failures: [] });
  const refresh = vi.spyOn(model, 'refreshAfterRecoveryCleanup').mockResolvedValue(true);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { previewRecoveryCleanup, commitRecoveryCleanup } });
  const root = render(RecoveryCleanup, { model });
  const start = [...root.querySelectorAll<HTMLButtonElement>('button')].find((button) => button.textContent?.includes('Permanently clear recovery history'))!;
  return { model, root, start, previewRecoveryCleanup, commitRecoveryCleanup, refresh };
}

it('reviews app-data paths and source records before a single explicit deletion', async () => {
  const { root, start, commitRecoveryCleanup, refresh } = setup();
  flushSync(() => start.click());
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('56 total review rows'));
  expect(commitRecoveryCleanup).not.toHaveBeenCalled();
  expect(root.querySelector('dialog')?.textContent).toContain('Source images and published output files outside app data are not deleted');
  expect(root.querySelector('dialog')?.textContent).toContain('Referenced path — context');
  expect(root.querySelector('dialog')?.textContent).toContain('Unverified record');
  expect(root.querySelector('dialog')?.textContent).toContain('0.png');
  expect(root.querySelector('dialog')?.textContent).not.toContain('54.png');
  clickDialogButton(root, 'Next');
  expect(root.querySelector('dialog')?.textContent).toContain('54.png');
  clickDialogButton(root, 'Delete permanently');
  await vi.waitFor(() => expect(refresh).toHaveBeenCalledWith(true, expect.any(Function)));
  expect(commitRecoveryCleanup).toHaveBeenCalledExactlyOnceWith('plan-token');
  expect(root.querySelector('dialog')?.textContent).toContain('1 app-data items deleted');
});

it('never deletes on cancel and disables review while a batch runs', async () => {
  const { model, root, start, commitRecoveryCleanup } = setup();
  flushSync(() => { model.running = true; });
  expect(start.disabled).toBe(true);
  flushSync(() => { model.running = false; });
  flushSync(() => { model.savedForLaterBusy = true; });
  expect(start.disabled).toBe(true);
  flushSync(() => { model.savedForLaterBusy = false; });
  flushSync(() => start.click());
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('56 total review rows'));
  clickDialogButton(root, 'Cancel');
  expect(commitRecoveryCleanup).not.toHaveBeenCalled();
});

it('reports partial cleanup and refreshes without treating it as complete', async () => {
  const { root, start, commitRecoveryCleanup, refresh } = setup();
  commitRecoveryCleanup.mockResolvedValue({ deleted: 1, failures: [{ path: 'C:\\app\\stuck.tmp', error: 'In use' }] });
  flushSync(() => start.click());
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('56 total review rows'));
  clickDialogButton(root, 'Delete permanently');
  await vi.waitFor(() => expect(refresh).toHaveBeenCalledWith(false, expect.any(Function)));
  expect(root.querySelector('dialog')?.textContent).toContain('1 could not be deleted');
  expect(root.querySelector('dialog')?.textContent).toContain('stuck.tmp');
  expect(root.querySelector('dialog')?.textContent).toContain('In use');
});

it('refreshes after a rejected commit and does not claim success', async () => {
  const { root, start, commitRecoveryCleanup, refresh } = setup();
  commitRecoveryCleanup.mockRejectedValue('Cleanup plan changed.');
  flushSync(() => start.click());
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('56 total review rows'));
  clickDialogButton(root, 'Delete permanently');
  await vi.waitFor(() => expect(refresh).toHaveBeenCalledWith(false, expect.any(Function)));
  expect(root.querySelector('dialog')?.textContent).toContain('Cleanup plan changed.');
  expect(root.querySelector('dialog')?.textContent).not.toContain('items deleted');
});

it('blocks confirmation if a batch or another original action starts after review', async () => {
  const { model, root, start, commitRecoveryCleanup } = setup();
  flushSync(() => start.click());
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('56 total review rows'));
  const confirm = [...root.querySelectorAll<HTMLButtonElement>('dialog button')].find((button) => button.textContent?.trim() === 'Delete permanently')!;
  flushSync(() => { model.running = true; });
  expect(confirm.disabled).toBe(true);
  flushSync(() => confirm.click());
  flushSync(() => { model.running = false; model.originalReviewBusy = true; });
  expect(confirm.disabled).toBe(true);
  flushSync(() => confirm.click());
  expect(commitRecoveryCleanup).not.toHaveBeenCalled();
});

it('discards a preview that arrives after the review is closed', async () => {
  const { root, start, previewRecoveryCleanup, commitRecoveryCleanup } = setup();
  let finish!: (value: unknown) => void;
  previewRecoveryCleanup.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
  flushSync(() => start.click());
  expect(root.querySelector('dialog')?.textContent).toContain('Preparing the itemized review');
  clickDialogButton(root, 'Cancel');
  finish({ token: 'old-token', items: [{ path: 'old', category: 'Old', bytes: 0, directory: false, entries: [], warning: null }] });
  await Promise.resolve();
  flushSync();
  expect(root.querySelector('dialog')).toBeNull();
  flushSync(() => start.click());
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('56 total review rows'));
  expect(root.querySelector('dialog')?.textContent).not.toContain('old-token');
  expect(commitRecoveryCleanup).not.toHaveBeenCalled();
});

it('reports a refresh failure without hiding a completed deletion', async () => {
  const { root, start, refresh } = setup();
  refresh.mockRejectedValueOnce(new Error('bootstrap unavailable'));
  flushSync(() => start.click());
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('56 total review rows'));
  clickDialogButton(root, 'Delete permanently');
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('Recovery data could not be refreshed'));
  expect(root.querySelector('dialog')?.textContent).toContain('1 app-data items deleted');
});

it('itemizes unrecognized entries as preserved rather than deleting them', async () => {
  const { root, start, previewRecoveryCleanup } = setup();
  previewRecoveryCleanup.mockResolvedValue({ token: 'plan', retained: ['C:\\app\\unknown.bin'], items: [] });
  flushSync(() => start.click());
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('unknown.bin'));
  expect(root.querySelector('dialog')?.textContent).toContain('Preserved — not deleted');
  expect(root.querySelector('dialog')?.textContent).toContain('No recovery data is available to delete');
  const confirm = [...root.querySelectorAll<HTMLButtonElement>('dialog button')].find((button) => button.textContent?.trim() === 'Delete permanently')!;
  expect(confirm.disabled).toBe(true);
});

it('reports preserved unrecognized entries after a cleanup succeeds', async () => {
  const { root, start, previewRecoveryCleanup } = setup();
  previewRecoveryCleanup.mockResolvedValue({ token: 'plan', retained: ['C:\\app\\unknown.bin'],
    items: [{ path: 'C:\\app\\history.json', category: 'Queue checkpoint', bytes: 1, directory: false, entries: [], warning: null }] });
  flushSync(() => start.click());
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('unknown.bin'));
  clickDialogButton(root, 'Delete permanently');
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('1 unrecognized app-data entries were left untouched'));
  expect(root.querySelector('[aria-label="Entries left untouched"]')?.textContent).toContain('unknown.bin');
});

function sessionReview(id: string) {
  return { review: { id, fileId: id, sourcePath: `C:\\photos\\${id}.png`, outputPath: `C:\\output\\${id}.jxl`,
    status: 'blocked' as const, reasons: [], message: 'Original action failed', retryStorage: 'session' as const }, canMove: false };
}

it('reviews and clears session-only entries when the filesystem plan is empty', async () => {
  const { model, root, start, previewRecoveryCleanup, commitRecoveryCleanup, refresh } = setup();
  model.sessionOriginalReviews = { old: sessionReview('old') };
  previewRecoveryCleanup.mockResolvedValue({ token: 'empty-plan', retained: [], items: [] });
  flushSync(() => start.click());
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('1 in-memory reviews to clear'));
  expect(root.querySelector('dialog')?.textContent).toContain('C:\\photos\\old.png');
  expect(root.querySelector('dialog')?.textContent).toContain('C:\\output\\old.jxl');
  clickDialogButton(root, 'Delete permanently');
  await vi.waitFor(() => expect(refresh).toHaveBeenCalledWith(true, expect.any(Function)));
  expect(commitRecoveryCleanup).toHaveBeenCalledWith('empty-plan');
});

it('requires a new review if session entries change before confirmation', async () => {
  const { model, root, start, commitRecoveryCleanup, refresh } = setup();
  model.sessionOriginalReviews = { old: sessionReview('old') };
  flushSync(() => start.click());
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('1 in-memory reviews to clear'));
  flushSync(() => { model.sessionOriginalReviews.new = sessionReview('new'); });
  clickDialogButton(root, 'Delete permanently');
  expect(commitRecoveryCleanup).not.toHaveBeenCalled();
  expect(refresh).not.toHaveBeenCalled();
  expect(root.querySelector('dialog')?.textContent).toContain('In-memory reviews changed');
});

it('keeps newer session entries and reports them if they arrive during deletion', async () => {
  const { model, root, start, commitRecoveryCleanup, refresh } = setup();
  model.sessionOriginalReviews = { old: sessionReview('old') };
  let finish!: (result: { deleted: number; failures: { path: string; error: string }[] }) => void;
  commitRecoveryCleanup.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
  flushSync(() => start.click());
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('1 in-memory reviews to clear'));
  clickDialogButton(root, 'Delete permanently');
  flushSync(() => { model.sessionOriginalReviews.new = sessionReview('new'); });
  finish({ deleted: 1, failures: [] });
  await vi.waitFor(() => expect(refresh).toHaveBeenCalledWith(false, expect.any(Function)));
  expect(root.querySelector('dialog')?.textContent).toContain('New or changed in-memory reviews were retained');
  expect(root.querySelector('dialog')?.textContent).not.toContain('in-memory reviews cleared');
  expect(model.sessionOriginalReviews.new).toBeDefined();
});

it('reports retained session entries if they arrive while the recovery refresh is pending', async () => {
  const { model, root, start, refresh } = setup();
  model.sessionOriginalReviews = { old: sessionReview('old') };
  let finish!: () => void;
  refresh.mockImplementationOnce(async (_complete, canClear) => {
    await new Promise<void>((resolve) => { finish = resolve; });
    return canClear?.() ?? true;
  });
  flushSync(() => start.click());
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('1 in-memory reviews to clear'));
  clickDialogButton(root, 'Delete permanently');
  await vi.waitFor(() => expect(refresh).toHaveBeenCalled());
  flushSync(() => { model.sessionOriginalReviews.new = sessionReview('new'); });
  finish();
  await vi.waitFor(() => expect(root.querySelector('dialog')?.textContent).toContain('New or changed in-memory reviews were retained'));
  expect(root.querySelector('dialog')?.textContent).not.toContain('in-memory reviews cleared');
});
