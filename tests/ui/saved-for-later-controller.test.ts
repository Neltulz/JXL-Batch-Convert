import { afterEach, expect, it, vi } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';

afterEach(() => { Reflect.deleteProperty(window, 'desktop'); });
const file = (id: string) => ({ id, path: `C:\\${id}.png`, name: `${id}.png`, directory: 'C:\\', extension: '.png', size: 10 });
const summary = { succeeded: 2, failed: 0, skipped: 0, cancelled: false, inputBytes: 20, outputBytes: 10, elapsedMs: 10 };

it('selects ranges, toggles, selects all and inverts without changing the queue', () => {
  const model = new AppController();
  model.files = [file('a'), file('b'), file('c'), file('d')];
  const keys = (ctrlKey = false, shiftKey = false) => ({ ctrlKey, shiftKey, metaKey: false });
  model.selectFile('b');
  model.selectFile('d', keys(false, true));
  expect(model.selectedFileIds).toEqual(['b', 'c', 'd']);
  model.selectFile('c', keys(true));
  expect(model.selectedFileIds).toEqual(['b', 'd']);
  model.invertFileSelection();
  expect(model.selectedFileIds).toEqual(['a', 'c']);
  model.selectAllFiles();
  expect(model.selectedFileIds).toEqual(['a', 'b', 'c', 'd']);
  model.deselectFiles();
  expect(model.selectedFileIds).toEqual([]);
  expect(model.files).toHaveLength(4);
});

it('moves only successfully saved selected queue entries into the saved list', async () => {
  const model = new AppController();
  model.files = [file('a'), file('b'), file('c')];
  model.selectAllFiles();
  const saveQueuedForLater = vi.fn().mockResolvedValue({ entries: [{ id: 'saved-a', path: 'C:\\a.png', name: 'a.png', size: 10 }], savedIds: ['a'], errors: [{ fileId: 'b', path: 'C:\\b.png', message: 'Unavailable' }] });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { saveQueuedForLater } });
  await model.saveSelectedForLater();
  expect(saveQueuedForLater).toHaveBeenCalledWith({ fileIds: ['a', 'b', 'c'] });
  expect(model.files.map((entry) => entry.id)).toEqual(['b', 'c']);
  expect(model.selectedFileIds).toEqual(['b', 'c']);
  expect(model.savedForLater).toHaveLength(1);
  expect(model.savedForLaterErrors[0].message).toBe('Unavailable');
});

it('uses the native durable save result without issuing a second save', async () => {
  const model = new AppController();
  model.files = [file('a')]; model.statuses = { a: 'success' };
  model.restoreSessionBatch(['a', 'removed'], ['a', 'removed'], true);
  const saveForLater = vi.fn();
  const listSavedForLater = vi.fn().mockResolvedValue([{ id: 'saved-a', path: 'C:\\a.png', name: 'a.png', size: 10 }]);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { saveForLater, listSavedForLater, bootstrap: vi.fn().mockRejectedValue('offline') } });
  model.handleConversion({ type: 'finished', summary, savedForLaterIds: ['a', 'removed'] });
  expect(model.files).toHaveLength(0);
  expect(saveForLater).not.toHaveBeenCalled();
  await vi.waitFor(() => expect(model.savedForLater).toHaveLength(1));
});

it('retains files and offers retry when native saving fails', () => {
  const model = new AppController();
  model.files = [file('a')]; model.statuses = { a: 'success' };
  model.restoreSessionBatch(['a'], ['a'], true);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { bootstrap: vi.fn().mockRejectedValue('offline') } });
  model.handleConversion({ type: 'finished', summary, savedForLaterError: 'Storage unavailable' });
  expect(model.files).toHaveLength(1);
  expect(model.pendingSavedForLaterIds).toEqual(['a']);
  expect(model.error).toContain('Storage unavailable');
});

it('prevents a new batch from replacing pending retry data until it is dismissed', async () => {
  const model = new AppController();
  model.files = [file('a')];
  model.pendingSavedForLaterIds = ['a'];
  await model.start();
  expect(model.preflight).toBeNull();
  expect(model.error).toContain('retry or dismiss');
  model.dismissPendingSavedForLater();
  expect(model.pendingSavedForLaterIds).toEqual([]);
  expect(model.files).toHaveLength(1);
  expect(model.error).toBe('');
});

it('saves every successful batch id, including an original already removed from the active queue', async () => {
  const model = new AppController();
  model.files = [file('a')];
  model.statuses = { a: 'success', b: 'success' };
  model.restoreSessionBatch(['a', 'b'], ['a', 'b'], true);
  model.clearSuccessful = true;
  let finish!: (value: unknown) => void;
  const saveForLater = vi.fn(() => new Promise((resolve) => { finish = resolve; }));
  Object.defineProperty(window, 'desktop', { configurable: true, value: { saveForLater, bootstrap: vi.fn().mockRejectedValue('offline') } });
  model.handleConversion({ type: 'finished', summary });
  expect(model.savedForLaterBusy).toBe(true);
  expect(saveForLater).toHaveBeenCalledWith(['a', 'b']);
  expect(model.files).toHaveLength(1);
  finish({ entries: [{ id: 'saved', path: 'C:\\a.png', name: 'a.png', size: 10 }], savedIds: ['a', 'b'], errors: [] });
  await vi.waitFor(() => expect(model.savedForLaterBusy).toBe(false));
  expect(model.files).toHaveLength(0);
  expect(model.savedForLater).toHaveLength(1);
});

it('keeps unsuccessful saves in the queue and surfaces the error', async () => {
  const model = new AppController();
  model.files = [file('a')]; model.statuses = { a: 'success' }; model.restoreSessionBatch(['a'], ['a'], true); model.clearSuccessful = true;
  const saveForLater = vi.fn().mockRejectedValueOnce(new Error('Storage unavailable'))
    .mockResolvedValueOnce({ entries: [], savedIds: ['a'], errors: [] });
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    saveForLater,
    bootstrap: vi.fn().mockRejectedValue('offline')
  }});
  model.handleConversion({ type: 'finished', summary });
  await vi.waitFor(() => expect(model.savedForLaterBusy).toBe(false));
  expect(model.files).toHaveLength(1);
  expect(model.error).toContain('Storage unavailable');
  expect(model.pendingSavedForLaterIds).toEqual(['a']);
  await model.retrySaveSucceededForLater();
  expect(model.pendingSavedForLaterIds).toEqual([]);
  expect(model.files).toHaveLength(0);
});

it('restores only backend-authorized entries and keeps reported failures', async () => {
  const model = new AppController();
  model.files = [file('active')];
  model.statuses = { restored: 'success' };
  model.results = { restored: { name: 'restored.png', status: 'success' } };
  model.restoredReviewIds = ['restored'];
  const errors = [{ path: 'C:\\missing.png', message: 'File unavailable', fileId: 'missing' }];
  const restoreSavedForLater = vi.fn().mockResolvedValue({ entries: [{ id: 'missing', path: 'C:\\missing.png', name: 'missing.png', size: 10 }], intake: { files: [file('restored')], errors, cancelled: false } });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { restoreSavedForLater } });
  await model.restoreSavedForLater(['saved', 'missing']);
  expect(restoreSavedForLater).toHaveBeenCalledWith(['saved', 'missing'], ['active']);
  expect(model.files.map((entry) => entry.id)).toEqual(['active', 'restored']);
  expect(model.statuses.restored).toBeUndefined();
  expect(model.results.restored).toBeUndefined();
  expect(model.restoredReviewIds).not.toContain('restored');
  expect(model.savedForLaterErrors).toEqual(errors);
  expect(model.savedForLater[0].id).toBe('missing');
});
