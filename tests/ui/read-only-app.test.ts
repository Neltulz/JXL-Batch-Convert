import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import App from '../../src/renderer/src/App.svelte';
import { appModel } from '../../src/renderer/src/lib/app-model';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, render } from './helpers';

vi.mock('@tauri-apps/api/app', () => ({ getVersion: vi.fn(async () => '0.2.15') }));
vi.mock('../../src/renderer/src/lib/migration-status', () => ({ backendMigrationComplete: false }));
afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
  appModel.ready = false;
  appModel.recoveryEntries = [];
  appModel.originalReviews = [];
  appModel.previousResults = [];
  appModel.error = '';
  vi.unstubAllGlobals();
});

it('keeps conversion inert while showing independently accessible recovery records', async () => {
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} });
  const startBatch = vi.fn();
  const reviewOriginal = vi.fn();
  const bootstrap = vi.fn(async () => ({ info: { title: 'JXL Batch Convert', version: '0.2.15', settingsPath: '', encoderExists: true, warning: 'Electron data needs review.' }, settings: defaultSettings(), window: { maximized: false }, recoveryEntries: [{ id: '1', path: 'C:\\pending.png', state: 'pending' as const, disposition: 'identityUnverified' as const, reviewIssue: null }] }));
  Object.defineProperty(window, 'desktop', { configurable: true, value: { bootstrap, onWindowState: () => () => {}, startBatch, reviewOriginal } });
  const root = render(App, {});
  await vi.waitFor(() => expect(appModel.ready).toBe(true));
  flushSync();
  expect(root.querySelector('main')?.hasAttribute('inert')).toBe(true);
  expect(root.querySelector('footer')?.hasAttribute('inert')).toBe(true);
  const recovery = root.querySelector<HTMLElement>('[aria-label="Read-only recovery information"]')!;
  expect(recovery).not.toBeNull();
  expect(recovery.closest('[inert]')).toBeNull();
  expect(root.textContent).toContain('Electron data needs review.');
  const trigger = recovery.querySelector<HTMLElement>('[role="button"]')!;
  flushSync(() => trigger.click());
  expect(recovery.textContent).toContain('C:\\pending.png');
  expect(startBatch).not.toHaveBeenCalled();
  expect(reviewOriginal).not.toHaveBeenCalled();
});
