import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import RecoveryEntries from '../../src/renderer/src/components/files/RecoveryEntries.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { defaultSettings } from '../../src/shared/settings';
import type { RecoveryEntry } from '../../src/shared/types';
import { cleanup, render } from './helpers';

afterEach(async () => { await cleanup(); Reflect.deleteProperty(window, 'desktop'); });
const entries = (count: number): RecoveryEntry[] => Array.from({ length: count }, (_, i) => ({
  id: `id-${i}`, path: `C:\\images\\image-${i}.png`, state: i ? 'active' : 'pending',
  disposition: 'identityUnverified', reviewIssue: null
}));

it('loads read-only entries from bootstrap without starting recovery', async () => {
  const recoverQueue = vi.fn();
  const startBatch = vi.fn();
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    bootstrap: vi.fn(async () => ({ info: { title: 'JXL Batch Convert', version: '0.2.15', settingsPath: '', encoderExists: true }, settings: defaultSettings(), window: { maximized: false }, recoveryEntries: entries(1) })),
    getEncoderCapabilities: vi.fn(async () => ({ encoderPath: '', supportedOptions: [] })), recoverQueue, startBatch
  } });
  const model = new AppController();
  await model.initialize();
  expect(model.recoveryEntries).toEqual(entries(1));
  expect(recoverQueue).not.toHaveBeenCalled();
  expect(startBatch).not.toHaveBeenCalled();
});

it('shows recovery details in bounded read-only pages', () => {
  const root = render(RecoveryEntries, { entries: entries(123) });
  const trigger = root.querySelector<HTMLElement>('[role="button"]')!;
  flushSync(() => trigger.click());
  expect(root.textContent).toContain('No file action has been resumed');
  expect(root.textContent).toContain('Source identity not verified');
  expect(root.querySelectorAll('li')).toHaveLength(50);
  expect(root.textContent).toContain('image-0.png');
  expect(root.textContent).not.toContain('image-50.png');
  const next = [...root.querySelectorAll('button')].find((button) => button.textContent?.trim() === 'Next')!;
  flushSync(() => next.click());
  expect(root.textContent).toContain('image-50.png');
  expect(root.textContent).not.toContain('image-0.png');
  expect(root.textContent).toContain('Page 2 of 3');
});
