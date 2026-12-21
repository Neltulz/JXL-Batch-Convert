import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import RecoveryPanel from '../../src/renderer/src/components/files/RecoveryPanel.svelte';
import { cleanup, render } from './helpers';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { defaultSettings } from '../../src/shared/settings';
import type { InputFile } from '../../src/shared/types';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
});

it('leaves preparation when batch admission fails', async () => {
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      saveQueue: vi.fn(async () => {}),
      outputPublicationBlocked: async () => false,
      startBatch: vi.fn(async () => { throw new Error('Batch admission unavailable'); }),
      listOriginalRetries: vi.fn(async () => [])
    }
  });
  const model = new AppController();
  model.files = [{ id: 'file', path: 'C:\\in\\file.png', name: 'file.png', directory: 'C:\\in', extension: '.png', size: 1 }];
  await model.start();
  await model.continueBatch();
  expect(model.running).toBe(false);
  expect(model.staging).toBe(false);
  expect(model.error).toContain('Batch admission unavailable');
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
  model.settings = { ...defaultSettings(), effort: 9 };
  await model.recoverQueue();
  expect(model.settings.effort).toBe(9);
  expect(window.desktop.saveSettings).not.toHaveBeenCalled();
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
          files: [recovered, { ...current, encodingOverrides: { effort: 1 } }],
          errors: [{ path: 'missing.png', message: 'changed' }],
          cancelled: false
        },
        settings: defaultSettings()
      })),
      saveSettings: vi.fn(async () => {}),
      outputPublicationBlocked: async () => false,
      startBatch: vi.fn(async () => {})
    }
  });
  const model = new AppController();
  current.encodingOverrides = { effort: 9 };
  model.files = [current];
  model.statuses = { current: 'success' };
  model.results = { current: { name: current.name, status: 'success' } };
  await model.recoverQueue();
  expect(model.files.map((file) => file.id)).toEqual(['current', 'recovered']);
  expect(model.files[0].encodingOverrides?.effort).toBe(9);
  expect(model.statuses.current).toBe('success');
  expect(model.results.current.status).toBe('success');
  expect(model.error).toContain('could not be safely recovered');
  await model.start();
  await model.continueBatch();
  expect(window.desktop.startBatch).toHaveBeenCalledWith({
    fileIds: ['recovered'],
    reviewedSourcePaths: { recovered: 'C:\\recovered.png' },
    saveSuccessfulForLater: true,
    settings: defaultSettings()
  });
  expect(model.statuses.current).toBe('success');
  expect(model.results.current.status).toBe('success');
});

it('keeps failed-only retries independent from pending, cancelled, and completed files', async () => {
  const model = new AppController();
  const startBatch = vi.fn(async () => {});
  Object.defineProperty(window, 'desktop', { configurable: true, value: { outputPublicationBlocked: async () => false, startBatch } });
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
  await model.continueBatch();
  expect(startBatch).toHaveBeenLastCalledWith({ fileIds: ['error'], reviewedSourcePaths: { error: 'C:\\error.png' }, saveSuccessfulForLater: true, settings: defaultSettings() });
  expect(model.results.success.original?.status).toBe('moved');
  expect(model.statuses.success).toBe('success');
  model.running = false;
  await model.start();
  await model.continueBatch();
  expect(startBatch).toHaveBeenLastCalledWith({
    fileIds: ['error', 'cancelled', 'pending'],
    reviewedSourcePaths: { error: 'C:\\error.png', cancelled: 'C:\\cancelled.png', pending: 'C:\\pending.png' },
    saveSuccessfulForLater: true,
    settings: defaultSettings()
  });
  expect(model.results.success.original?.id).toBe('completed-action');
});

it('allows an explicit new conversion when every queued file is already completed', async () => {
  const model = new AppController();
  const startBatch = vi.fn(async () => {});
  Object.defineProperty(window, 'desktop', { configurable: true, value: { outputPublicationBlocked: async () => false, startBatch } });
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
  await model.continueBatch();
  expect(startBatch).toHaveBeenCalledWith({ fileIds: ['done'], reviewedSourcePaths: { done: 'C:\\done.png' }, saveSuccessfulForLater: true, settings: defaultSettings() });
  expect(model.running).toBe(true);
});

it('offers explicit interrupted recovery without starting a conversion', () => {
  const model = new AppController();
  model.ready = true;
  model.info = { ...model.info, recoveryAvailable: true };
  model.recoverableQueue = { pending: 318, uncertain: 6, finished: 1005 };
  const recover = vi.spyOn(model, 'recoverQueue').mockResolvedValue();
  const root = render(RecoveryPanel, { model });
  const button = [...root.querySelectorAll<HTMLButtonElement>('button')].find((entry) =>
    entry.textContent?.includes('Recover interrupted and not-started files')
  )!;
  expect(button).toBeDefined();
  expect(root.textContent).toContain('current settings stay unchanged');
  flushSync(() => button.click());
  expect(recover).toHaveBeenCalledWith(true);
  expect(model.running).toBe(false);
});

it('shows retained recovery without unavailable actions in default builds', () => {
  const model = new AppController();
  model.recoverableQueue = { pending: 1, uncertain: 0, finished: 0 };
  const root = render(RecoveryPanel, { model });
  expect(root.textContent).toContain('Recovery actions are unavailable in this build');
  expect([...root.querySelectorAll('button')].some((button) => button.textContent?.includes('Archive previous batch'))).toBe(false);
});

it('makes forward progress past failed files without excluding budget-deferred files', async () => {
  const recover = vi.fn()
    .mockResolvedValueOnce({ intake: { files: [], errors: [
      { fileId: 'failed', path: 'bad.png', message: 'changed', deferred: false },
      { fileId: 'later', path: 'later.png', message: 'deferred', deferred: true }
    ], cancelled: false } })
    .mockResolvedValueOnce({ intake: { files: [], errors: [], cancelled: false } });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { recoverQueue: recover } });
  const model = new AppController();
  await model.recoverQueue();
  await model.recoverQueue();
  expect(recover).toHaveBeenNthCalledWith(2, false, ['failed']);
  expect(model.recoverySkippedIds).toEqual(['failed']);
  await model.retryRecoveryFailures();
  expect(model.recoverySkippedIds).toEqual([]);
});

it('shows archived interrupted and pending file paths for review', () => {
  const model = new AppController();
  model.archivedQueues = [
    {
      path: 'archive.json',
      files: [
        { path: 'interrupted.png', state: 'active' },
        { path: 'pending.png', state: 'pending' }
      ]
    }
  ];
  const root = render(RecoveryPanel, { model });
  expect(root.textContent).toContain('Archived batch records (1)');
  flushSync(() => root.querySelector<HTMLButtonElement>('#recovery-history-archives-tab')!.click());
  flushSync(() =>
    [...root.querySelectorAll<HTMLElement>('[role="button"]')]
      .find((entry) => entry.textContent?.includes('archive.json'))!
      .click()
  );
  expect(root.textContent).toContain('Interrupted; review before retrying: interrupted.png');
  expect(root.textContent).toContain('Not started: pending.png');
});
