import { app } from 'electron';
import { join } from 'node:path';
import { channels } from '../shared/channels';
import { SettingsStore } from './settings/store';
import { BatchService } from './conversion/batch';
import { createWindow, loadWindow } from './window/create';
import { registerIpc } from './ipc/register';
import { cleanupTemporaryDirectories } from './conversion/temporary-directory';

app.setName('JXL Batch Convert');
if (!app.requestSingleInstanceLock()) app.quit();
else {
  void app
    .whenReady()
    .then(async () => {
      await cleanupTemporaryDirectories();
      const bin = app.isPackaged
        ? join(process.resourcesPath, 'bin')
        : join(app.getAppPath(), 'bin');
      const defaultEncoder = join(bin, 'cjxl.exe');
      const settings = new SettingsStore(
        join(app.getPath('userData'), 'settings.json'),
        defaultEncoder
      );
      await settings.load();
      let batchPromise = Promise.resolve();
      const batch = new BatchService(
        (event) => {
          if (!window.isDestroyed()) window.webContents.send(channels.conversion, event);
        },
        undefined,
        { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
        join(bin, 'imagemagick/magick.exe')
      );
      const window = createWindow(batch, () => batchPromise);
      registerIpc({
        window,
        settings,
        batch,
        thumbnailDecoder: join(bin, 'imagemagick/magick.exe'),
        setBatchPromise: (promise) => {
          batchPromise = promise;
        }
      });
      app.on('second-instance', () => {
        if (window.isMinimized()) window.restore();
        window.focus();
      });
      app.on('before-quit', () => batch.cancel());
      await loadWindow(window);
    })
    .catch((error) => {
      console.error('Startup failed:', error);
      app.exit(1);
    });
  app.on('window-all-closed', () => app.quit());
}
