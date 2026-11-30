import { app, dialog, ipcMain, shell, type BrowserWindow, type IpcMainInvokeEvent } from 'electron';
import { access, readFile } from 'node:fs/promises';
import JSON5 from 'json5';
import { z } from 'zod';
import { channels } from '../../shared/channels';
import { settingsSchema } from '../../shared/settings-schema';
import type { Result } from '../../shared/types';
import { FileCatalog, imageExtensions } from '../files/catalog';
import type { SettingsStore } from '../settings/store';
import { importLegacySettings } from '../settings/legacy';
import type { BatchService } from '../conversion/batch';
import { toggleMaximize } from '../window/controls';
import { ThumbnailService } from '../previews/thumbnail-service';
import { renderThumbnail } from '../previews/render-thumbnail';

interface Services {
  window: BrowserWindow;
  settings: SettingsStore;
  batch: BatchService;
  setBatchPromise: (promise: Promise<void>) => void;
  thumbnailDecoder?: string;
}
export function registerIpc({
  window,
  settings,
  batch,
  setBatchPromise,
  thumbnailDecoder
}: Services): void {
  const catalog = new FileCatalog();
  const thumbnails = new ThumbnailService(
    (id) => catalog.resolve([id])[0],
    async (file, signal) => {
      if (!thumbnailDecoder) throw new Error('Thumbnail decoder unavailable.');
      return renderThumbnail(file, thumbnailDecoder, signal);
    }
  );
  window.once('closed', () => thumbnails.dispose());
  const handle = (channel: string, action: (payload: unknown) => unknown): void => {
    ipcMain.handle(
      channel,
      async (event: IpcMainInvokeEvent, payload: unknown): Promise<Result<unknown>> => {
        try {
          if (
            event.sender !== window.webContents ||
            event.senderFrame !== window.webContents.mainFrame
          )
            throw new Error('Untrusted IPC sender.');
          return { ok: true, value: await action(payload) };
        } catch (error) {
          const message =
            error instanceof z.ZodError
              ? error.issues.map((issue) => `${issue.path.join('.')}: ${issue.message}`).join('; ')
              : error instanceof Error
                ? error.message
                : 'Operation failed.';
          return { ok: false, error: message };
        }
      }
    );
  };
  const chooseFile = async (extensions: string[]): Promise<string | null> => {
    const result = await dialog.showOpenDialog(window, {
      properties: ['openFile'],
      filters: [{ name: 'Files', extensions }]
    });
    return result.canceled ? null : (result.filePaths[0] ?? null);
  };
  handle(channels.bootstrap, async () => {
    const current = settings.get();
    let encoderExists = true;
    try {
      await access(current.cjxlPath);
    } catch {
      encoderExists = false;
    }
    return {
      info: {
        title: 'JXL Batch Convert',
        version: app.getVersion(),
        settingsPath: settings.file,
        encoderExists,
        warning: settings.warning
      },
      settings: current,
      window: { maximized: window.isMaximized() }
    };
  });
  handle(channels.saveSettings, (value) => settings.save(value));
  handle(channels.resetSettings, () => settings.reset());
  handle(channels.importSettings, async () => {
    const file = await chooseFile(['json', 'json5']);
    return file
      ? settings.save(
          importLegacySettings(JSON5.parse(await readFile(file, 'utf8')), settings.get().cjxlPath)
        )
      : null;
  });
  handle(channels.openSettings, async () => {
    try {
      await access(settings.file);
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error;
      await settings.save(settings.get());
    }
    const error = await shell.openPath(settings.file);
    if (error) throw new Error(error);
  });
  handle(channels.openUserData, async () => {
    const error = await shell.openPath(app.getPath('userData'));
    if (error) throw new Error(error);
  });
  handle(channels.selectEncoder, () => chooseFile(['exe']));
  handle(channels.selectOutput, async () => {
    const result = await dialog.showOpenDialog(window, {
      properties: ['openDirectory', 'createDirectory']
    });
    return result.canceled ? null : (result.filePaths[0] ?? null);
  });
  handle(channels.selectFiles, async () => {
    const result = await dialog.showOpenDialog(window, {
      properties: ['openFile', 'multiSelections'],
      filters: [{ name: 'Images supported by cjxl', extensions: imageExtensions }]
    });
    return result.canceled ? [] : catalog.add(result.filePaths);
  });
  handle(channels.addDroppedFiles, (paths) =>
    catalog.add(z.array(z.string().min(1).max(32767)).max(10000).parse(paths))
  );
  handle(channels.thumbnail, (id) => thumbnails.get(z.string().uuid().parse(id)));
  handle(channels.startBatch, async (value) => {
    const request = z
      .object({ fileIds: z.array(z.string().uuid()).min(1).max(10000), settings: settingsSchema })
      .strict()
      .parse(value);
    await access(request.settings.cjxlPath);
    if (batch.running) throw new Error('A batch is already running.');
    const files = catalog.resolve(request.fileIds);
    const promise = batch.run(files, request.settings);
    setBatchPromise(
      promise.catch((error) => {
        // File-level failures are events. Planning failures are reported here.
        if (!window.isDestroyed())
          window.webContents.send(channels.conversion, {
            type: 'file',
            fileId: '',
            name: 'Batch',
            status: 'error',
            message: error instanceof Error ? error.message : 'Batch failed.'
          });
      })
    );
  });
  handle(channels.cancelBatch, () => batch.cancel());
  handle(channels.minimize, () => window.minimize());
  handle(channels.toggleMaximize, () => toggleMaximize(window));
  handle(channels.close, () => {
    setImmediate(() => {
      if (!window.isDestroyed()) window.close();
    });
  });
}
