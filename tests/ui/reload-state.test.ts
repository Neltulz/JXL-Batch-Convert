import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ApplicationMenu from '../../src/renderer/src/components/ApplicationMenu.svelte';
import ConversionLog from '../../src/renderer/src/components/ConversionLog.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { readOpenDialog } from '../../src/renderer/src/lib/preferences/open-dialog';
import { readLogView } from '../../src/renderer/src/lib/preferences/log-view';
import { readSessionQueue, saveSessionQueue } from '../../src/renderer/src/lib/preferences/session-queue';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  sessionStorage.clear();
  vi.restoreAllMocks();
});

it('stores only bounded, opaque file IDs for backend revalidation', () => {
  const id = '01234567-89ab-4cde-8fab-0123456789ab';
  saveSessionQueue([id, 'C:\\private\\image.png', id], id);
  expect(readSessionQueue()).toEqual({ fileIds: [id], selectedId: id });
  expect(sessionStorage.getItem('jxl-batch-convert.session-queue')).not.toContain('private');
  sessionStorage.setItem('jxl-batch-convert.session-queue', JSON.stringify({ fileIds: [id, '../bad'] }));
  expect(readSessionQueue()).toEqual({ fileIds: [], selectedId: null });
});

it('restores the settings dialog on remount, and does not reopen it after closing', async () => {
  const model = new AppController();
  let root = render(ApplicationMenu, { model });
  const fileMenu = [...root.querySelectorAll('button')].find((button) => button.textContent?.trim() === 'File')!;
  flushSync(() => fileMenu.click());
  const settings = [...root.querySelectorAll('button')].find((button) => button.textContent?.includes('Settings…'))!;
  flushSync(() => settings.click());
  expect(readOpenDialog()).toBe('settings');
  expect(root.querySelector('dialog[open]')?.textContent).toContain('Appearance');
  await cleanup();
  root = render(ApplicationMenu, { model });
  const dialog = root.querySelector<HTMLDialogElement>('dialog[open]')!;
  expect(dialog).toBeTruthy();
  flushSync(() => dialog.close());
  expect(readOpenDialog()).toBeNull();
  await cleanup();
  root = render(ApplicationMenu, { model });
  expect(root.querySelector('dialog[open]')).toBeNull();
});

it('ignores invalid dialog state and restores only safe log view preferences', async () => {
  sessionStorage.setItem('jxl-batch-convert.open-dialog', 'confirm-delete');
  expect(readOpenDialog()).toBeNull();
  const model = new AppController();
  let root = render(ConversionLog, { model });
  const filter = [...root.querySelectorAll('button')].find((node) => node.textContent?.includes('Show failures'))!;
  flushSync(() => filter.click());
  const copyFilter = root.querySelector<HTMLInputElement>('.copy-filter input')!;
  flushSync(() => copyFilter.click());
  expect(readLogView()).toEqual({ failedOnly: true, copyIssuesOnly: false });
  await cleanup();
  root = render(ConversionLog, { model });
  expect([...root.querySelectorAll('button')].some((node) => node.textContent?.includes('Show all'))).toBe(true);
  expect(root.querySelector<HTMLInputElement>('.copy-filter input')?.checked).toBe(false);
  sessionStorage.setItem('jxl-batch-convert.log-view', '{bad');
  expect(readLogView()).toEqual({ failedOnly: false, copyIssuesOnly: true });
});
