import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ReadOnlyRecovery from '../../src/renderer/src/components/files/ReadOnlyRecovery.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, render } from './helpers';

afterEach(async () => { await cleanup(); Reflect.deleteProperty(window, 'desktop'); });

it('loads read-only bootstrap data without starting capability or file actions', async () => {
  const bootstrap = vi.fn(async () => ({ info: { title: 'JXL Batch Convert', version: '0.2.15', settingsPath: '', encoderExists: false, warning: 'Electron data needs review.' }, settings: defaultSettings(), window: { maximized: false }, recoveryEntries: [{ id: '1', path: 'C:\\image.png', state: 'pending' as const, disposition: 'identityUnverified' as const, reviewIssue: null }] }));
  const startBatch = vi.fn();
  const getEncoderCapabilities = vi.fn();
  const reviewOriginal = vi.fn();
  Object.defineProperty(window, 'desktop', { configurable: true, value: { bootstrap, startBatch, getEncoderCapabilities, reviewOriginal } });
  const model = new AppController();
  await model.initializeReadOnly();
  expect(model.ready).toBe(true);
  expect(model.info.warning).toBe('Electron data needs review.');
  expect(model.recoveryEntries).toHaveLength(1);
  expect(startBatch).not.toHaveBeenCalled();
  expect(getEncoderCapabilities).not.toHaveBeenCalled();
  expect(reviewOriginal).not.toHaveBeenCalled();
});

it('surfaces a bootstrap error without assuming recovery is empty', async () => {
  Object.defineProperty(window, 'desktop', { configurable: true, value: { bootstrap: vi.fn(async () => { throw 'Recovery data is unreadable.'; }) } });
  const model = new AppController();
  await model.initializeReadOnly();
  expect(model.ready).toBe(false);
  expect(model.error).toBe('Recovery data is unreadable.');
});

it('shows read-only original records and results without mutation controls', () => {
  const root = render(ReadOnlyRecovery, { entries: [], originals: [{ id: 'a', fileId: 'a', sourcePath: 'C:\\source.psd', outputPath: 'C:\\out.jxl', destinationPath: 'C:\\moved.psd', status: 'blocked', reasons: ['Layers require review'], message: 'No original action was resumed.' }], results: [{ name: 'image.png', status: 'success', outputPath: 'C:\\image.jxl' }] });
  const triggers = [...root.querySelectorAll<HTMLElement>('[role="button"]')];
  for (const trigger of triggers) flushSync(() => trigger.click());
  expect(root.textContent).toContain('C:\\source.psd');
  expect(root.textContent).toContain('Layers require review');
  expect(root.textContent).toContain('image.png');
  expect(root.textContent).toContain('C:\\image.jxl');
  expect(root.querySelectorAll('button')).toHaveLength(0);
  expect(root.textContent).not.toContain('Delete original');
  expect(root.textContent).not.toContain('Recover not-started');
});
