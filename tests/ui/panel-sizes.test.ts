import { afterEach, expect, it, vi } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { cachePanelSizes, readPanelSizes } from '../../src/renderer/src/lib/preferences/panel-sizes';

afterEach(() => { localStorage.clear(); vi.restoreAllMocks(); Reflect.deleteProperty(window, 'desktop'); });

it('restores every saved panel size on remount, bootstrap and restart', async () => {
  const initial = defaultSettings();
  const sizes = { logPanelWidth: 470, fileQueueWidth: 150, fileQueueHeight: 300, recoveryHistoryHeight: 245 };
  let persisted = initial;
  const saveSettings = vi.fn(async (settings) => { persisted = settings; return settings; });
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    saveSettings,
    bootstrap: async () => ({ settings: persisted, info: { title: 'JXL', version: '1', settingsPath: '', encoderExists: true } }),
    getEncoderCapabilities: async () => ({ encoderPath: '', supportedOptions: [] }),
    listRetryOriginals: async () => []
  }});
  const current = new AppController();
  current.updateSettings({ ...current.settings, ...sizes });
  const remount = new AppController();
  expect(remount.settings).toEqual(expect.objectContaining(sizes));
  await remount.initialize();
  expect(remount.settings).toEqual(expect.objectContaining(sizes));
  await current.waitForSettingsSave();
  localStorage.clear();
  const restarted = new AppController();
  await restarted.initialize();
  expect(restarted.settings).toEqual(expect.objectContaining(sizes));
});

it('rejects invalid cached panel sizes and updates caches on reset and import', async () => {
  const defaults = defaultSettings();
  cachePanelSizes({ ...defaults, fileQueueWidth: 500, fileQueueHeight: 350, recoveryHistoryHeight: 250 });
  localStorage.setItem('jxl-batch-convert.file-queue-width', '99');
  expect(readPanelSizes(defaults).fileQueueWidth).toBe(defaults.fileQueueWidth);
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    resetSettings: async () => defaults,
    importSettings: async () => ({ ...defaults, fileQueueWidth: 170, fileQueueHeight: 280, recoveryHistoryHeight: 210 }),
    bootstrap: async () => ({ info: { title: 'JXL', version: '1', settingsPath: '', encoderExists: true } }),
    getEncoderCapabilities: async () => ({ encoderPath: '', supportedOptions: [] })
  }});
  const model = new AppController();
  await model.resetSettings();
  expect(readPanelSizes(defaults)).toEqual(expect.objectContaining({ fileQueueWidth: 360, fileQueueHeight: 220, recoveryHistoryHeight: 200 }));
  await model.importSettings();
  expect(readPanelSizes(defaults)).toEqual(expect.objectContaining({ fileQueueWidth: 170, fileQueueHeight: 280, recoveryHistoryHeight: 210 }));
});
