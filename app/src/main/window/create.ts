import { app, BrowserWindow, dialog, screen, session } from 'electron';
import { join } from 'node:path';
import { channels } from '../../shared/channels';
import type { BatchService } from '../conversion/batch';
import { minimumWindowSize, restoreWindowState } from './state';
import { WindowStateStore } from './state-store';
import { persistWindowState } from './persistence';

export function createWindow(
  batch: BatchService,
  waitForBatch: () => Promise<void>
): BrowserWindow {
  const store = new WindowStateStore(join(app.getPath('userData'), 'window-state.json'));
  const workAreas = screen.getAllDisplays().map((display) => display.workArea);
  const primary = screen.getPrimaryDisplay().workArea;
  const restored = restoreWindowState(store.read(), workAreas, primary);
  const window = new BrowserWindow({
    title: 'JXL Batch Convert',
    ...restored.bounds,
    minWidth: Math.min(minimumWindowSize.width, restored.bounds.width),
    minHeight: Math.min(minimumWindowSize.height, restored.bounds.height),
    frame: false,
    show: false,
    backgroundColor: '#0d1117',
    autoHideMenuBar: true,
    icon: join(app.getAppPath(), 'icon.ico'),
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true
    }
  });
  window.setMenu(null);
  persistWindowState(window, store);
  window.once('ready-to-show', () => {
    if (restored.maximized) window.maximize();
    window.show();
  });
  const reportWindowState = (): void => {
    window.webContents.send(channels.windowState, { maximized: window.isMaximized() });
  };
  window.on('maximize', reportWindowState);
  window.on('unmaximize', reportWindowState);
  window.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
  window.webContents.on('will-navigate', (event) => event.preventDefault());
  session.defaultSession.setPermissionRequestHandler((_contents, _permission, callback) =>
    callback(false)
  );
  session.defaultSession.setPermissionCheckHandler(() => false);
  let confirming = false;
  window.on('close', (event) => {
    if (!batch.running) return;
    event.preventDefault();
    if (confirming) return;
    confirming = true;
    void dialog
      .showMessageBox(window, {
        type: 'question',
        title: 'Conversion running',
        message: 'Stop conversion and close?',
        buttons: ['Keep converting', 'Stop and close'],
        defaultId: 0,
        cancelId: 0
      })
      .then(async (result) => {
        if (result.response === 1) {
          batch.cancel();
          await waitForBatch();
          if (!window.isDestroyed()) window.close();
        }
      })
      .finally(() => {
        confirming = false;
      });
  });
  return window;
}

export async function loadWindow(window: BrowserWindow): Promise<void> {
  if (!app.isPackaged && process.env.ELECTRON_RENDERER_URL)
    await window.loadURL(process.env.ELECTRON_RENDERER_URL);
  else await window.loadFile(join(__dirname, '../renderer/index.html'));
}
