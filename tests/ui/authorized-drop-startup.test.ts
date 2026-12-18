import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import { cleanup, render } from './helpers';
import { countAuthorizedListeners, emitAuthorizedDrop } from './native-drop';

import App from '../../src/renderer/src/App.svelte';
import { appModel } from '../../src/renderer/src/lib/app-model';
import { defaultSettings } from '../../src/shared/settings';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  appModel.ready = false;
  appModel.error = '';
  appModel.sessionRestoring = false;
});

it('keeps a startup error visible and accepts an authorized drop once ready', async () => {
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} });
  let failStartup = true;
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    onConversion: () => () => {}, onWindowState: () => () => {},
    subscribeConversion: async () => () => {},
    restoreRendererSession: async () => ({ batchId: null, batchFileIds: [], sequence: 0, running: false, paused: false, cancelling: false, interrupted: false, files: [], events: [] }),
    getEncoderCapabilities: async () => ({ encoderPath: defaultSettings().cjxlPath, supportedOptions: [] }),
    bootstrap: async () => {
      if (failStartup) throw 'Startup failed: recovery inventory';
      return { window: { maximized: false }, settings: defaultSettings(), info: { title: 'JXL', version: '', settingsPath: '', encoderExists: true } };
    }
  } });
  appModel.ready = false;
  appModel.error = '';
  const drop = vi.spyOn(appModel, 'dropPaths').mockResolvedValue();
  const root = render(App, {});
  const queue = root.querySelector<HTMLElement>('[aria-label="Input file queue"]')!;
  queue.getBoundingClientRect = () => ({ left: 0, top: 0, right: 100, bottom: 100 }) as DOMRect;
  const event = { paths: ['C:\\photo.jpg'], position: { x: 10, y: 10 } };
  await vi.waitFor(() => expect(appModel.error).toContain('recovery inventory'));
  expect(countAuthorizedListeners()).toBe(1);
  flushSync(() => emitAuthorizedDrop(event));
  expect(appModel.error).toContain('recovery inventory');
  expect(drop).not.toHaveBeenCalled();
  flushSync(() => { appModel.ready = true; });
  flushSync(() => emitAuthorizedDrop(event));
  expect(drop).not.toHaveBeenCalled();
  appModel.ready = false;
  failStartup = false;
  flushSync(() => [...root.querySelectorAll('button')].find((button) => button.textContent?.includes('Retry session restoration'))!.click());
  await vi.waitFor(() => expect(appModel.sessionRestoring).toBe(false));
  flushSync(() => emitAuthorizedDrop(event));
  expect(drop).toHaveBeenCalledOnce();
  expect(drop).toHaveBeenCalledWith(['C:\\photo.jpg']);
});
