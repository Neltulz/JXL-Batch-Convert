import { expect, it, vi } from 'vitest';
import { bindZoomShortcuts } from '../../src/renderer/src/lib/zoom-shortcuts';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { defaultSettings } from '../../src/shared/settings';

it('zooms with Ctrl keys and wheel, resets, and leaves normal scrolling alone', () => {
  const step = vi.fn();
  const reset = vi.fn();
  const cleanup = bindZoomShortcuts(window, step, reset);
  try {
    const normal = new WheelEvent('wheel', { deltaY: -1, cancelable: true });
    window.dispatchEvent(normal);
    expect(normal.defaultPrevented).toBe(false);
    const zoom = new WheelEvent('wheel', { deltaY: -1, ctrlKey: true, cancelable: true });
    Object.defineProperty(zoom, 'ctrlKey', { value: true });
    window.dispatchEvent(zoom);
    expect(zoom.defaultPrevented).toBe(true);
    window.dispatchEvent(new KeyboardEvent('keydown', { key: '-', ctrlKey: true }));
    window.dispatchEvent(new KeyboardEvent('keydown', { code: 'NumpadAdd', ctrlKey: true }));
    window.dispatchEvent(new KeyboardEvent('keydown', { key: '0', ctrlKey: true }));
    expect(step.mock.calls).toEqual([[1], [-1], [1]]);
    expect(reset).toHaveBeenCalledOnce();
  } finally {
    cleanup();
  }
  window.dispatchEvent(new KeyboardEvent('keydown', { key: '+', ctrlKey: true }));
  expect(step).toHaveBeenCalledTimes(3);
});

it('clamps zoom and restores the saved setting on bootstrap', async () => {
  let stored = defaultSettings();
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      saveSettings: async (settings: typeof stored) => (stored = settings),
      bootstrap: async () => ({
        settings: stored,
        info: { title: 'JXL', version: '1', settingsPath: '', encoderExists: true }
      })
    }
  });
  try {
    const model = new AppController();
    model.setZoom(300);
    expect(model.settings.zoomPercent).toBe(200);
    model.stepZoom(1);
    expect(model.settings.zoomPercent).toBe(200);
    model.setZoom(50);
    model.stepZoom(-1);
    expect(model.settings.zoomPercent).toBe(50);
    model.setZoom(125);
    await vi.waitFor(() => expect(stored.zoomPercent).toBe(125));
    const restored = new AppController();
    await restored.initialize();
    expect(restored.settings.zoomPercent).toBe(125);
    restored.setZoom(100);
    expect(restored.settings.zoomPercent).toBe(100);
    await vi.waitFor(() => expect(stored.zoomPercent).toBe(100));
  } finally {
    Reflect.deleteProperty(window, 'desktop');
  }
});
