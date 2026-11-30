import { beforeEach, expect, it, vi } from 'vitest';
import type { BrowserWindow } from 'electron';
import { channels } from '../src/shared/channels';
import { defaultSettings } from '../src/shared/settings';
import { SettingsStore } from '../src/main/settings/store';
import { BatchService } from '../src/main/conversion/batch';
import { registerIpc } from '../src/main/ipc/register';

const handlers = vi.hoisted(
  () =>
    new Map<
      string,
      (event: { sender: unknown; senderFrame: unknown }, payload?: unknown) => Promise<unknown>
    >()
);
vi.mock('electron', () => ({
  app: { getVersion: () => '9.8.7', getPath: () => 'user-data' },
  ipcMain: {
    handle: (
      channel: string,
      action: (
        event: { sender: unknown; senderFrame: unknown },
        payload?: unknown
      ) => Promise<unknown>
    ) => handlers.set(channel, action)
  },
  dialog: {},
  shell: {}
}));
const frame = {};
const contents = { mainFrame: frame };
const window = {
  webContents: contents,
  isMaximized: () => false,
  once: vi.fn()
} as unknown as BrowserWindow;
beforeEach(() => {
  handlers.clear();
  registerIpc({
    window,
    settings: new SettingsStore('unused-settings.json', 'encoder.exe'),
    batch: new BatchService(() => {}),
    setBatchPromise: () => {}
  });
});
it('rejects requests from unrelated contents and subframes', async () => {
  for (const event of [
    { sender: {}, senderFrame: frame },
    { sender: contents, senderFrame: {} }
  ]) {
    expect(await handlers.get(channels.bootstrap)!(event)).toEqual({
      ok: false,
      error: 'Untrusted IPC sender.'
    });
  }
});
it('gets the titlebar version from Electron package metadata', async () => {
  expect(
    await handlers.get(channels.bootstrap)!({ sender: contents, senderFrame: frame })
  ).toMatchObject({ ok: true, value: { info: { version: '9.8.7' } } });
});
it('validates IPC settings before writing or starting an encoder', async () => {
  expect(
    await handlers.get(channels.saveSettings)!(
      { sender: contents, senderFrame: frame },
      { ...defaultSettings(), maxJobs: -1 }
    )
  ).toMatchObject({ ok: false });
  expect(
    await handlers.get(channels.startBatch)!(
      { sender: contents, senderFrame: frame },
      { fileIds: ['arbitrary-path'], settings: defaultSettings() }
    )
  ).toMatchObject({ ok: false });
});
it('rejects thumbnail paths, unknown IDs and untrusted senders', async () => {
  const event = { sender: contents, senderFrame: frame };
  expect(await handlers.get(channels.thumbnail)!(event, 'E:\\private.png')).toMatchObject({
    ok: false
  });
  expect(
    await handlers.get(channels.thumbnail)!(event, 'e93db88f-16b4-42a0-b4d7-3adfe30ec6e7')
  ).toMatchObject({ ok: false });
  expect(
    await handlers.get(channels.thumbnail)!(
      { sender: {}, senderFrame: frame },
      'e93db88f-16b4-42a0-b4d7-3adfe30ec6e7'
    )
  ).toMatchObject({ ok: false, error: 'Untrusted IPC sender.' });
});
