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

it.each([true, false])('batch completion removes successful queue entries only when enabled (%s), without saving', (clear) => {
  const model = new AppController();
  model.files = [file('a'), file('b'), file('outside')];
  model.statuses = { a: 'success', b: 'error', outside: 'success' };
  model.savedForLater = [{ id: 'manual', path: 'C:\\manual.png', name: 'manual.png', size: 10 }];
  model.selectAllFiles();
  model.restoreSessionBatch(['a', 'b'], ['a'], clear);
  const saveForLater = vi.fn();
  const saveQueuedForLater = vi.fn();
  Object.defineProperty(window, 'desktop', { configurable: true, value: { saveForLater, saveQueuedForLater, bootstrap: vi.fn().mockRejectedValue('offline') } });
  model.handleConversion({ type: 'finished', summary });
  expect(model.files.map((entry) => entry.id)).toEqual(clear ? ['b', 'outside'] : ['a', 'b', 'outside']);
  expect(model.selectedFileIds).toEqual(clear ? ['b', 'outside'] : ['a', 'b', 'outside']);
  expect(model.savedForLater.map((entry) => entry.id)).toEqual(['manual']);
  expect(saveForLater).not.toHaveBeenCalled();
  expect(saveQueuedForLater).not.toHaveBeenCalled();
});

it('does not save converted files when replaying a legacy completion event', () => {
  const model = new AppController();
  model.files = [file('a')]; model.statuses = { a: 'success' };
  model.restoreSessionBatch(['a'], ['a'], true);
  const saveForLater = vi.fn();
  Object.defineProperty(window, 'desktop', { configurable: true, value: { saveForLater, bootstrap: vi.fn().mockRejectedValue('offline') } });
  model.handleConversion({ type: 'finished', summary, savedForLaterError: 'old save failure' });
  expect(model.files).toHaveLength(0);
  expect(saveForLater).not.toHaveBeenCalled();
  expect(model.error).not.toContain('old save failure');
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
