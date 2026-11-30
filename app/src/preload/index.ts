import { contextBridge, ipcRenderer, webUtils, type IpcRendererEvent } from 'electron';
import { channels } from '../shared/channels';
import type { ConversionEvent, DesktopApi, Result, WindowState } from '../shared/types';

async function invoke<T>(channel: string, payload?: unknown): Promise<T> {
  const result = (await ipcRenderer.invoke(channel, payload)) as Result<T>;
  if (!result.ok) throw new Error(result.error);
  return result.value;
}
function subscribe<T>(channel: string, listener: (value: T) => void): () => void {
  const handler = (_event: IpcRendererEvent, value: T): void => listener(value);
  ipcRenderer.on(channel, handler);
  return () => {
    ipcRenderer.removeListener(channel, handler);
  };
}
const api: DesktopApi = {
  bootstrap: () => invoke(channels.bootstrap),
  saveSettings: (settings) => invoke(channels.saveSettings, settings),
  resetSettings: () => invoke(channels.resetSettings),
  importSettings: () => invoke(channels.importSettings),
  openSettings: () => invoke(channels.openSettings),
  openUserData: () => invoke(channels.openUserData),
  selectEncoder: () => invoke(channels.selectEncoder),
  selectOutputDirectory: () => invoke(channels.selectOutput),
  selectFiles: () => invoke(channels.selectFiles),
  getThumbnail: (fileId) => invoke(channels.thumbnail, fileId),
  addDroppedFiles: (files) =>
    invoke(
      channels.addDroppedFiles,
      files.map((file) => webUtils.getPathForFile(file)).filter(Boolean)
    ),
  startBatch: (request) => invoke(channels.startBatch, request),
  cancelBatch: () => invoke(channels.cancelBatch),
  minimize: () => invoke(channels.minimize),
  toggleMaximize: () => invoke(channels.toggleMaximize),
  close: () => invoke(channels.close),
  onWindowState: (listener) => subscribe<WindowState>(channels.windowState, listener),
  onConversion: (listener) => subscribe<ConversionEvent>(channels.conversion, listener)
};
contextBridge.exposeInMainWorld('desktop', api);
