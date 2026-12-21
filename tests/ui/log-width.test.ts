import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import ResizableLogPanel from '../../src/renderer/src/components/ResizableLogPanel.svelte';
import {
  cacheLogPanelWidth,
  readLogPanelWidth
} from '../../src/renderer/src/lib/preferences/log-panel';
import { defaultSettings } from '../../src/shared/settings';
import { settingsSchema } from '../../src/shared/settings-schema';
import { cleanup, keyboard, render } from './helpers';
afterEach(async () => {
  await cleanup();
  localStorage.clear();
  vi.restoreAllMocks();
  Reflect.deleteProperty(window, 'desktop');
});
it('restores cached width during remount/bootstrap while preserving the existing IPC save', async () => {
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(1600);
  const saveSettings = vi.fn().mockImplementation(async (settings) => settings);
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      saveSettings,
      bootstrap: async () => ({
        settings: defaultSettings(),
        info: { title: 'JXL', version: '1', settingsPath: '', encoderExists: true }
      })
    }
  });
  const model = new AppController();
  model.ready = true;
  const root = render(ResizableLogPanel, { model });
  keyboard(root.querySelector('[role="separator"]') as HTMLElement, 'ArrowLeft', {
    shiftKey: true
  });
  expect(model.settings.logPanelWidth).toBe(432);
  expect(readLogPanelWidth(400)).toBe(432);
  const restarted = new AppController();
  expect(restarted.settings.logPanelWidth).toBe(432);
  await restarted.initialize();
  expect(restarted.settings.logPanelWidth).toBe(432);
  await vi.waitFor(() =>
    expect(saveSettings).toHaveBeenCalledWith(expect.objectContaining({ logPanelWidth: 432 }))
  );
  await cleanup();
  const remount = render(ResizableLogPanel, { model: restarted });
  expect((remount.querySelector('aside') as HTMLElement).style.width).toBe('432px');
});
it('validates cache values and falls back when storage is unavailable', () => {
  cacheLogPanelWidth(620);
  cacheLogPanelWidth(NaN);
  expect(readLogPanelWidth(400)).toBe(620);
  localStorage.setItem('jxl-batch-convert.log-panel-width', 'bad');
  expect(readLogPanelWidth(400)).toBe(400);
  vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
    throw new Error('Unavailable');
  });
  expect(readLogPanelWidth(500)).toBe(500);
});
it('allows and persists a 100px log sidebar', async () => {
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(1600);
  const saveSettings = vi.fn().mockImplementation(async (settings) => settings);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { saveSettings } });
  const model = new AppController();
  model.ready = true;
  const root = render(ResizableLogPanel, { model });
  const divider = root.querySelector<HTMLElement>('[role="separator"]')!;
  expect(divider.getAttribute('aria-valuemin')).toBe('100');
  keyboard(divider, 'Home');
  expect(model.settings.logPanelWidth).toBe(100);
  expect(root.querySelector<HTMLElement>('aside')?.style.width).toBe('100px');
  expect(readLogPanelWidth(400)).toBe(100);
  expect(new AppController().settings.logPanelWidth).toBe(100);
  expect(settingsSchema.parse({ ...defaultSettings(), logPanelWidth: 100 }).logPanelWidth).toBe(100);
  await vi.waitFor(() => expect(saveSettings).toHaveBeenCalledWith(expect.objectContaining({ logPanelWidth: 100 })));
});
it('updates the cache when settings are explicitly reset or imported', async () => {
  cacheLogPanelWidth(700);
  const defaults = defaultSettings();
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      resetSettings: async () => defaults,
      importSettings: async () => ({ ...defaults, logPanelWidth: 550 }),
      bootstrap: async () => ({
        info: { title: 'JXL', version: '1', settingsPath: '', encoderExists: true }
      })
    }
  });
  Object.defineProperty(window, 'confirm', { configurable: true, value: () => true });
  const model = new AppController();
  await model.resetSettings();
  expect(readLogPanelWidth(0)).toBe(400);
  await model.importSettings();
  expect(readLogPanelWidth(0)).toBe(550);
  Reflect.deleteProperty(window, 'confirm');
});
