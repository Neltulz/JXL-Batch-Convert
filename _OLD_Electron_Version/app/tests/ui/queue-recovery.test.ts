import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import FileQueue from '../../src/renderer/src/components/FileQueue.svelte';
import { cleanup, render } from './helpers';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { defaultSettings } from '../../src/shared/settings';
import type { InputFile } from '../../src/shared/types';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
});

it('restores unresolved review files and their log actions without starting conversion', async () => {
  const recovered: InputFile = {
    id: 'review',
    path: 'C:\\scene.exr',
    name: 'scene.exr',
    directory: 'C:\\',
    extension: '.exr',
    size: 1
  };
  const startBatch = vi.fn();
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      recoverQueue: vi.fn(async () => ({
        intake: { files: [recovered], errors: [], cancelled: false },
        settings: defaultSettings(),
        needsReview: [
          { fileId: 'review', reviewIssue: 'exr-missing-color', message: 'Choose a source color.' }
        ]
      })),
      saveSettings: vi.fn(async () => {}),
      startBatch
    }
  });
  const model = new AppController();
  await model.recoverQueue();
  expect(model.statuses.review).toBe('needs-review');
  expect(model.results.review).toMatchObject({
    reviewIssue: 'exr-missing-color',
    status: 'needs-review'
  });
  expect(startBatch).not.toHaveBeenCalled();
});

it('merges recovered files without losing current files or completed results', async () => {
  const current: InputFile = {
    id: 'current',
    path: 'C:\\current.png',
    name: 'current.png',
    directory: 'C:\\',
    extension: '.png',
    size: 1
  };
  const recovered: InputFile = {
    ...current,
    id: 'recovered',
    path: 'C:\\recovered.png',
    name: 'recovered.png'
  };
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      recoverQueue: vi.fn(async () => ({
        intake: {
          files: [recovered],
          errors: [{ path: 'missing.png', message: 'changed' }],
          cancelled: false
        },
        settings: defaultSettings()
      })),
      saveSettings: vi.fn(async () => {}),
      startBatch: vi.fn(async () => {})
    }
  });
  const model = new AppController();
  model.files = [current];
  model.statuses = { current: 'success' };
  model.results = { current: { name: current.name, status: 'success' } };
  await model.recoverQueue();
  expect(model.files.map((file) => file.id)).toEqual(['current', 'recovered']);
  expect(model.statuses.current).toBe('success');
  expect(model.results.current.status).toBe('success');
  expect(model.error).toContain('could not be safely recovered');
  await model.start();
  expect(window.desktop.startBatch).toHaveBeenCalledWith({
    fileIds: ['recovered'],
    settings: defaultSettings()
  });
  expect(model.statuses.current).toBe('success');
  expect(model.results.current.status).toBe('success');
});

it('keeps failed-only retries independent from pending, cancelled, and completed files', async () => {
  const model = new AppController();
  const startBatch = vi.fn(async () => {});
  Object.defineProperty(window, 'desktop', { configurable: true, value: { startBatch } });
  model.files = ['success', 'skipped', 'error', 'cancelled', 'pending'].map((id) => ({
    id,
    path: `C:\\${id}.png`,
    name: `${id}.png`,
    directory: 'C:\\',
    extension: '.png',
    size: 1
  }));
  model.statuses = {
    success: 'success',
    skipped: 'skipped',
    error: 'error',
    cancelled: 'cancelled'
  };
  model.results = {
    success: {
      name: 'success.png',
      status: 'success',
      original: {
        id: 'completed-action',
        fileId: 'success',
        sourcePath: 'C:\\success.png',
        outputPath: 'C:\\success.jxl',
        status: 'moved',
        reasons: [],
        message: 'Moved.'
      }
    },
    error: { name: 'error.png', status: 'error', message: 'Encoder failed.' }
  };
  await model.start(true);
  expect(startBatch).toHaveBeenLastCalledWith({ fileIds: ['error'], settings: defaultSettings() });
  expect(model.results.success.original?.status).toBe('moved');
  expect(model.statuses.success).toBe('success');
  model.running = false;
  await model.start();
  expect(startBatch).toHaveBeenLastCalledWith({
    fileIds: ['error', 'cancelled', 'pending'],
    settings: defaultSettings()
  });
  expect(model.results.success.original?.id).toBe('completed-action');
});

it('does not start another conversion when every queued file is already completed', async () => {
  const model = new AppController();
  const startBatch = vi.fn(async () => {});
  Object.defineProperty(window, 'desktop', { configurable: true, value: { startBatch } });
  model.files = [
    {
      id: 'done',
      path: 'C:\\done.png',
      name: 'done.png',
      directory: 'C:\\',
      extension: '.png',
      size: 1
    }
  ];
  model.statuses = { done: 'success' };
  await model.start();
  expect(startBatch).not.toHaveBeenCalled();
  expect(model.running).toBe(false);
});

it('offers explicit interrupted recovery without starting a conversion', () => {
  const model = new AppController();
  model.ready = true;
  model.recoverableQueue = { pending: 318, uncertain: 6, finished: 1005 };
  const recover = vi.spyOn(model, 'recoverQueue').mockResolvedValue();
  const root = render(FileQueue, { model });
  const button = [...root.querySelectorAll<HTMLButtonElement>('button')].find((entry) =>
    entry.textContent?.includes('Recover interrupted and not-started files')
  )!;
  expect(button).toBeDefined();
  expect(root.textContent).toContain('rename-new and keeps originals');
  flushSync(() => button.click());
  expect(recover).toHaveBeenCalledWith(true);
  expect(model.running).toBe(false);
});
