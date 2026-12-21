import { expect, it, vi } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';

it('reports conversion and output publication as separate phases', () => {
  const model = new AppController();
  model.running = true;
  model.staging = true;
  model.handleConversion({ type: 'staging', completed: 2, total: 3 });
  expect(model.staged).toBe(2);
  expect(model.staging).toBe(true);
  expect(model.completed).toBe(0);
  model.handleConversion({ type: 'staging', completed: 3, total: 3 });
  expect(model.staging).toBe(false);
  model.handleConversion({ type: 'progress', completed: 1, total: 3 });
  expect(model.completed).toBe(1);
});

it('retains large-batch outcomes while updating moved and archived originals', () => {
  const model = new AppController();
  model.files = Array.from({ length: 2487 }, (_, n) => ({
    id: `f${n}`,
    path: `E:\\in\\${n}.png`,
    name: `${n}.png`,
    directory: 'E:\\in',
    extension: '.png',
    size: 3
  }));
  for (let n = 0; n < 2487; n++) {
    const id = `f${n}`;
    const sourcePath = `E:\\in\\${n}.png`;
    model.handleConversion({
      type: 'file',
      fileId: id,
      name: `${n}.png`,
      status: 'success',
      message: 'Converted',
      original: {
        id: `o${n}`,
        fileId: id,
        sourcePath,
        outputPath: `${sourcePath}.jxl`,
        destinationPath: `E:\\in\\originals\\${n}.png`,
        status: 'moved',
        reasons: [],
        message: 'Moved'
      }
    });
  }
  expect(Object.keys(model.results)).toHaveLength(2487);
  expect(Object.keys(model.statuses)).toHaveLength(2487);
  expect(model.logs.length).toBeGreaterThanOrEqual(1000);
  expect(model.logs.length).toBeLessThanOrEqual(1200);
  expect(model.files[2486].path).toBe('E:\\in\\originals\\2486.png');
  model.selectedId = 'f2486';
  model.handleConversion({
    type: 'file',
    fileId: 'f2486',
    name: '2486.png',
    status: 'success',
    message: 'Converted',
    original: {
      id: 'o2486',
      fileId: 'f2486',
      sourcePath: 'E:\\in\\originals\\2486.png',
      outputPath: 'E:\\out.jxl',
      status: 'archived',
      reasons: [],
      message: 'Archived'
    }
  });
  expect(model.files).toHaveLength(2486);
  expect(model.selectedId).toBe('');
  expect(model.results.f2486.original?.status).toBe('archived');
});


it('saves successful conversions before removing them from the queue', async () => {
  const model = new AppController();
  model.files = [
    { id: 'a', path: 'C:\\in\\a.png', name: 'a.png', directory: 'C:\\in', extension: '.png', size: 1 },
    { id: 'b', path: 'C:\\in\\b.png', name: 'b.png', directory: 'C:\\in', extension: '.png', size: 1 }
  ];
  model.statuses = { a: 'success', b: 'success' };
  expect(model.startableFiles).toHaveLength(2);
  model.statuses = { a: 'success', b: 'error' };
  expect(model.startableFiles.map((file) => file.id)).toEqual(['b']);
  model.clearSuccessful = true;
  model.restoreSessionBatch(['a', 'b'], ['a'], true);
  const saveForLater = vi.fn().mockResolvedValue({ entries: [{ id: 'saved-a', path: 'C:\\in\\a.png', name: 'a.png', size: 1 }], savedIds: ['a'], errors: [] });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { saveForLater, bootstrap: () => Promise.reject(new Error('offline')) } });
  model.handleConversion({ type: 'finished', summary: { succeeded: 1, failed: 1, skipped: 0, cancelled: false } });
  expect(model.files.map((file) => file.id)).toEqual(['a', 'b']);
  await vi.waitFor(() => expect(model.files.map((file) => file.id)).toEqual(['b']));
  expect(saveForLater).toHaveBeenCalledWith(['a']);
  Reflect.deleteProperty(window, 'desktop');
});
