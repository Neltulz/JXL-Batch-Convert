import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import { cleanup, render } from './helpers';
import { countAuthorizedListeners, emitAuthorizedDrop } from './native-drop';

import App from '../../src/renderer/src/App.svelte';
import { appModel } from '../../src/renderer/src/lib/app-model';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  appModel.ready = false;
  appModel.error = '';
});

it('keeps a startup error visible and accepts an authorized drop once ready', async () => {
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} });
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    onConversion: () => () => {}, onWindowState: () => () => {},
    bootstrap: async () => { throw 'Startup failed: recovery inventory'; }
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
  expect(drop).toHaveBeenCalledOnce();
  expect(drop).toHaveBeenCalledWith(['C:\\photo.jpg']);
});
