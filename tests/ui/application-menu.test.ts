import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ApplicationMenu from '../../src/renderer/src/components/ApplicationMenu.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('groups advanced file actions in an icon-labelled submenu and invokes them', () => {
  const model = new AppController();
  const reset = vi.spyOn(model, 'resetSettings').mockResolvedValue(undefined);
  const root = render(ApplicationMenu, { model });
  const button = (label: string) => [...root.querySelectorAll<HTMLButtonElement>('button')].find((entry) => entry.textContent?.trim() === label)!;
  flushSync(() => button('File').click());
  expect(button('Settings…')).toBeTruthy();
  expect(button('Reset settings')).toBeUndefined();
  expect(button('Advanced').querySelector('svg')).toBeTruthy();
  flushSync(() => button('Advanced').click());
  expect(button('Select cjxl.exe…').querySelector('svg')).toBeTruthy();
  expect(button('Open user data folder')).toBeTruthy();
  flushSync(() => button('Reset settings').click());
  expect(reset).not.toHaveBeenCalled();
  expect(root.querySelector('dialog')?.textContent).toContain('current settings will be lost');
  flushSync(() => root.querySelector<HTMLButtonElement>('dialog .variant-danger')!.click());
  expect(reset).toHaveBeenCalledOnce();
  expect(root.querySelector('[role="menu"]')).toBeNull();
});

it('confirms before importing settings and allows cancellation', () => {
  const model = new AppController();
  const imported = vi.spyOn(model, 'importSettings').mockResolvedValue(undefined);
  const root = render(ApplicationMenu, { model });
  const button = (label: string) => [...root.querySelectorAll<HTMLButtonElement>('button')].find((entry) => entry.textContent?.trim() === label)!;
  const openImport = () => {
    flushSync(() => button('File').click());
    flushSync(() => button('Advanced').click());
    flushSync(() => button('Import settings…').click());
  };
  openImport();
  expect(root.querySelector('dialog')?.textContent).toContain('replace your current settings');
  flushSync(() => button('Cancel').click());
  expect(imported).not.toHaveBeenCalled();
  openImport();
  flushSync(() => button('Choose settings file').click());
  expect(imported).toHaveBeenCalledOnce();
});

it('shows the current zoom in View and resets it to actual size', () => {
  const model = new AppController();
  model.settings = { ...model.settings, zoomPercent: 125 };
  const setZoom = vi.spyOn(model, 'setZoom');
  const root = render(ApplicationMenu, { model });
  const view = [...root.querySelectorAll('button')].find((button) => button.textContent?.trim() === 'View')!;
  const zoomReset = () => [...root.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')]
    .find((button) => button.textContent?.includes('Reset zoom'))!;

  flushSync(() => view.click());
  expect(zoomReset().textContent).toContain('Reset zoom to 100% (current 125%)');
  expect(zoomReset().querySelector('kbd')?.textContent).toBe('Ctrl + 0');
  flushSync(() => zoomReset().click());
  expect(setZoom).toHaveBeenCalledWith(100);
  flushSync(() => view.click());
  expect(zoomReset().textContent).toContain('current 100%');
});
