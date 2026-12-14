import { afterEach, expect, it, vi } from 'vitest';
import App from '../../src/renderer/src/App.svelte';
import { appModel } from '../../src/renderer/src/lib/app-model';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
  vi.unstubAllGlobals();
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
      onWindowState: vi.fn(() => unsubscribe),
      bootstrap: vi.fn().mockResolvedValue({ window: { maximized: false } })
    }
  });
  appModel.ready = true;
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
  }
});
