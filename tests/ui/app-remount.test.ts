import { afterEach, expect, it, vi } from 'vitest';
import App from '../../src/renderer/src/App.svelte';
import { appModel, initializeAppModel, sessionCursor } from '../../src/renderer/src/lib/app-model';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
  vi.unstubAllGlobals();
});

it('shares an in-flight bootstrap and allows retry if initialization fails', async () => {
  appModel.ready = false;
  let reject!: (error: Error) => void;
  const first = new Promise<void>((_resolve, fail) => { reject = fail; });
  const initialize = vi.spyOn(appModel, 'initialize')
    .mockReturnValueOnce(first)
    .mockResolvedValueOnce(undefined);
  try {
    const one = initializeAppModel();
    const two = initializeAppModel();
    expect(two).toBe(one);
    expect(initialize).toHaveBeenCalledTimes(1);
    reject(new Error('bootstrap failed'));
    await expect(one).rejects.toThrow('bootstrap failed');
    await initializeAppModel();
    expect(initialize).toHaveBeenCalledTimes(2);
  } finally {
    initialize.mockRestore();
    appModel.ready = false;
  }
});

it('keeps queue and log when the root component is remounted', async () => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    }
  );
  const unsubscribe = vi.fn();
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      onConversion: vi.fn(() => unsubscribe),
      subscribeConversion: vi.fn(async () => unsubscribe),
      restoreRendererSession: vi.fn(async () => ({ batchId: null, batchFileIds: [], sequence: 0, running: false, paused: false, cancelling: false, interrupted: false, files: [], events: [] })),
      onWindowState: vi.fn(() => unsubscribe),
      bootstrap: vi.fn().mockResolvedValue({ window: { maximized: false } })
    }
  });
  appModel.ready = true;
  sessionCursor.restored = true;
  appModel.files = [
    {
      id: 'one',
      name: 'one.png',
      path: 'E:\\one.png',
      directory: 'E:\\',
      extension: '.png',
      size: 1
    }
  ];
  appModel.logs = [{ id: 1, level: 'info', message: 'Conversion log entry' }];
  try {
    render(App, {});
    await cleanup();
    const root = render(App, {});
    expect(root.textContent).toContain('one.png');
    expect(root.textContent).toContain('Conversion log entry');
    expect(unsubscribe).toHaveBeenCalled();
  } finally {
    appModel.files = [];
    appModel.logs = [];
    appModel.ready = false;
    sessionCursor.restored = false;
  }
});
