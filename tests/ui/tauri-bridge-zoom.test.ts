import { expect, it, vi, afterEach } from 'vitest';
import { defaultSettings } from '../../src/shared/settings';

const { invoke, zoom } = vi.hoisted(() => ({ invoke: vi.fn(), zoom: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({}) }));
vi.mock('@tauri-apps/api/webview', () => ({ getCurrentWebview: () => ({ setZoom: zoom }) }));
import { installTauriBridge } from '../../src/renderer/src/lib/tauri-bridge';

afterEach(() => { vi.clearAllMocks(); Reflect.deleteProperty(window, 'desktop'); });

it('applies persisted zoom after bootstrap, save, and reset', async () => {
  const saved = { ...defaultSettings(), zoomPercent: 125 };
  invoke.mockImplementation(async (name: string) => name === 'bootstrap' ? { settings: saved } : saved);
  zoom.mockResolvedValue(undefined);
  installTauriBridge();
  await window.desktop.bootstrap();
  await window.desktop.saveSettings(saved);
  await window.desktop.resetSettings();
  expect(zoom).toHaveBeenCalledTimes(3);
  expect(zoom).toHaveBeenCalledWith(1.25);
});

it('does not apply zoom when settings persistence fails', async () => {
  invoke.mockRejectedValue(new Error('save failed'));
  installTauriBridge();
  await expect(window.desktop.saveSettings(defaultSettings())).rejects.toThrow('save failed');
  expect(zoom).not.toHaveBeenCalled();
});
